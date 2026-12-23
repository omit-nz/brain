//! The windows that ask for the recovery kit: a team recovered on a new computer, and what an owner
//! changes with it. A kit is shown or typed in a window and is in no file, request or reply. What
//! these return reaches the AI, so it names no person or computer a teammate named.

use anyhow::{Context, Result, ensure};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_sync::adds::{self, Added};
use brain_sync::keys::TICKET_ITEM;
use brain_sync::kit::{Change, Kit, change};
use brain_sync::recovery::{self, OwnerComputer, Release};
use brain_sync::remove::Removal;
use brain_sync::{Keys, State, SyncError, Transport, team};
use brain_wire::{Id, RecoveryState, Ticket};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use zeroize::Zeroizing;

use crate::sync::{self, Net};
use crate::sync_asks::{
    NOT_NOW, NewDb, confirm, passing, printable, show, three, ticket_text, typed,
};
use crate::sync_http::Socket;

/// Shows a new kit and asks three of its groups back, until they are right. False when a window was
/// closed, and then nothing may depend on the kit.
pub(crate) fn proved(kit: &str) -> Result<bool> {
    // Groups of four apart by dashes, shown eight to a line.
    let groups: Vec<&str> = kit
        .split(['-', ' ', '\n'])
        .filter(|g| !g.is_empty())
        .collect();
    let lines: Vec<_> = groups.chunks(8).map(|row| row.join(" ")).collect();
    let lines = Zeroizing::new(lines.join("\n"));
    loop {
        let text = Zeroizing::new(format!(
            "Write down this recovery kit and keep it somewhere safe, away from this computer. \
             With it a lost team can be recovered; without it, it cannot.\n\n{}\n\nbrain shows \
             it once and keeps no copy. A password manager that opens with this computer's login \
             gives whoever takes this computer the kit too; paper does not.",
            *lines
        ));
        if !show("Your recovery kit", &text)? {
            return Ok(false);
        }
        let wanted = three(groups.len());
        let asked = format!(
            "To check you have it, type groups {}, {} and {} of the recovery kit, with a space \
             between each.",
            wanted[0] + 1,
            wanted[1] + 1,
            wanted[2] + 1
        );
        let Some(back) = typed("Your recovery kit", &asked)? else {
            return Ok(false);
        };
        let back: Vec<&str> = back.split_whitespace().collect();
        let mut pairs = wanted.iter().zip(&back);
        if back.len() == 3 && pairs.all(|(&n, typed)| groups[n].eq_ignore_ascii_case(typed)) {
            return Ok(true);
        }
    }
}

/// A kit a person types, or none where they close the window.
fn asked_kit(text: &str) -> Result<Option<Kit>> {
    let Some(kit) = typed("The recovery kit", text)? else {
        return Ok(None);
    };
    let kit = Kit::parse(&kit).map_err(|_| anyhow::anyhow!("that is not a recovery kit"))?;
    Ok(Some(kit))
}

/// How many lines of a list one window shows, so that none is past a screen's edge.
const A_WINDOW: usize = 25;

/// Shows `lines` and gives the places in it that a person types, by number: `marked` for each of
/// those marked, 0 for none. None where they close a window.
fn picked(
    title: &str,
    about: &str,
    ask: &str,
    lines: &[(String, bool)],
) -> Result<Option<Vec<usize>>> {
    let mut all = Vec::new();
    for (page, shown) in lines.chunks(A_WINDOW).enumerate() {
        let from = page * A_WINDOW;
        let text: Vec<&str> = shown.iter().map(|(line, _)| line.as_str()).collect();
        let part = match lines.len() > A_WINDOW {
            true => format!(
                " ({} to {} of {})",
                from + 1,
                from + shown.len(),
                lines.len()
            ),
            false => String::new(),
        };
        let text = format!("{about}{part}:\n\n{}\n\n{ask}", text.join("\n"));
        let Some(said) = typed(title, &text)? else {
            return Ok(None);
        };
        let marked: Vec<bool> = shown.iter().map(|(_, marked)| *marked).collect();
        all.extend(places(&said, from, &marked)?);
    }
    all.sort_unstable();
    all.dedup();
    Ok(Some(all))
}

/// The places `said` names in a window whose lines start after `from`, each marked or not.
fn places(said: &str, from: usize, marked: &[bool]) -> Result<Vec<usize>> {
    let mut places = Vec::new();
    for word in said.split([' ', ',']).filter(|w| !w.is_empty()) {
        if word.eq_ignore_ascii_case("marked") {
            places.extend((0..marked.len()).filter(|n| marked[*n]).map(|n| from + n));
            continue;
        }
        let n: usize = word.parse().context("type numbers from the list")?;
        ensure!(
            n == 0 || (from + 1..=from + marked.len()).contains(&n),
            "type numbers from the list"
        );
        places.extend(n.checked_sub(1));
    }
    Ok(places)
}

/// `of` as a numbered list, each with its person.
fn numbered(of: &[&OwnerComputer]) -> Vec<(String, bool)> {
    let line = |(n, c): (usize, &&OwnerComputer)| {
        let (name, person) = (printable(&c.name), printable(&c.person_name));
        let now = match (c.gone, c.owner) {
            (true, _) => ", taken out already",
            (false, true) => "",
            (false, false) => ", a member now",
        };
        (format!("{}. {name:?}, {person:?}{now}", n + 1), false)
    };
    of.iter().enumerate().map(line).collect()
}

/// What is taken out: computers of the team, and partners of one folder each.
#[derive(Default)]
struct Out {
    remove: Vec<Id>,
    revoke: Vec<(Id, Id)>,
    /// The computers said to be gone, and what the person was shown that those added.
    from: Vec<Id>,
    shown: Vec<Added>,
}

impl Out {
    /// `said`, and that a computer picked added more than the person was shown, as one still in a
    /// thief's hands does while they pick, or one that let a partner into a folder that the kit
    /// alone does not read.
    fn with_later(&self, p: &team::Party<'_>, said: String) -> String {
        let of = |a: &Added| (a.folder.as_ref().map(|(log, _)| *log), a.device);
        let shown: Vec<_> = self.shown.iter().map(of).collect();
        let later = |a: &Added| !a.gone && !a.here && !shown.contains(&of(a));
        let added = match self.from.is_empty() {
            true => Ok(Vec::new()),
            false => adds::added_by(p, &self.from),
        };
        match added.is_ok_and(|added| added.iter().any(later)) {
            true => format!(
                "{said}. A computer you picked added more than the list showed: ask brain to \
                 recover again, with the new kit, and pick it once more"
            ),
            false => said,
        }
    }
}

/// The computers of `of` a person says are gone, and what they pick of all that those added. None
/// where they close a window.
fn taken_out(
    title: &str,
    about: &str,
    ask: &str,
    of: &[&OwnerComputer],
    added_by: impl FnOnce(&[Id]) -> Result<Vec<Added>, SyncError>,
) -> Result<Option<Out>> {
    let Some(gone) = picked(title, about, ask, &numbered(of))? else {
        return Ok(None);
    };
    let gone: Vec<&OwnerComputer> = gone.into_iter().map(|n| of[n]).collect();
    let from: Vec<Id> = gone.iter().map(|c| c.id).collect();
    let mut out = Out {
        remove: gone.iter().filter(|c| !c.gone).map(|c| c.id).collect(),
        from: from.clone(),
        ..Out::default()
    };
    let added = match from.is_empty() {
        true => Vec::new(),
        false => added_by(&from)?,
    };
    out.shown = added.clone();
    if added.iter().all(|a| a.gone || a.here) {
        return Ok(Some(out));
    }
    let text = "When was it last in safe hands? What was added after that is marked for you in \
                the next window.\n\nType a date and a time, like 2026-03-14 09:30, or 0 if you do \
                not know.";
    let Some(said) = typed("When was it stolen?", text)? else {
        return Ok(None);
    };
    let since = safe_until(&said)?;
    let lines: Vec<_> = added
        .iter()
        .enumerate()
        .map(|(n, a)| (added_line(n + 1, a, since), is_marked(a, since)))
        .collect();
    let picks = picked(
        "Take these out too?",
        "These are what the computers you picked added, and under each what it added in turn",
        "Type the numbers of those to take out too, marked for the marked ones, or 0 for none. \
         The rest stay.",
        &lines,
    )?;
    for a in picks.iter().flatten().map(|n| &added[*n]) {
        ensure!(!a.here, "this computer is not taken out from itself");
        match &a.folder {
            _ if a.gone => {}
            Some((log, _)) => out.revoke.push((*log, a.device)),
            None if out.remove.contains(&a.device) => {}
            None => out.remove.push(a.device),
        }
    }
    Ok(picks.map(|_| out))
}

/// The time a person typed, by this computer's own time zone, in milliseconds. None for 0.
fn safe_until(said: &str) -> Result<Option<u64>> {
    let said = said.trim();
    if said == "0" {
        return Ok(None);
    }
    let time: DateTime = said
        .parse()
        .map_err(|_| anyhow::anyhow!("type the time like 2026-03-14 09:30"))?;
    let at = time.to_zoned(TimeZone::system())?.timestamp();
    Ok(Some(u64::try_from(at.as_millisecond())?))
}

fn is_marked(a: &Added, since: Option<u64>) -> bool {
    let after = |at| since.is_some_and(|since| at > since);
    !a.gone && !a.here && a.at_ms.is_some_and(after)
}

/// One line of the tree: under whoever added it, with when.
fn added_line(n: usize, a: &Added, since: Option<u64>) -> String {
    let what = match &a.folder {
        Some((_, name)) => format!("only in the folder {:?}", printable(name)),
        None => {
            let owner = if a.owner { ", an owner's" } else { "" };
            format!("{:?}{owner}", printable(&a.person))
        }
    };
    let when = match a
        .at_ms
        .map(|at| (at, i64::try_from(at).map(Timestamp::from_millisecond)))
    {
        Some((0, _)) => "before the relay kept times".into(),
        Some((_, Ok(Ok(at)))) => {
            let at = at.to_zoned(TimeZone::system());
            at.strftime("%Y-%m-%d %H:%M").to_string()
        }
        _ => "at a time the relay does not say".into(),
    };
    let state = match (a.here, a.gone, is_marked(a, since)) {
        (true, ..) => ", this computer",
        (_, true, _) => ", taken out already",
        (.., true) => " [marked]",
        _ => "",
    };
    // Past this a line is no longer read as under another.
    let under = "    ".repeat(a.depth.min(8));
    format!(
        "{under}{n}. {:?}, {what}, added {when}{state}",
        printable(&a.name)
    )
}

/// `said`, and that the relay kept an owner's computer as a reader where the last read back found
/// one.
pub(crate) fn with_kept(state: &State, said: String) -> Result<String> {
    Ok(match state.kept_owners()? {
        0 => said,
        kept => format!("{said}. {}", relay_kept(kept)),
    })
}

/// What a person is told of owners' computers the relay lists as readers.
pub(crate) fn relay_kept(kept: u64) -> String {
    format!(
        "The relay kept {kept} owner's computer(s) as a reader, since an owner once took that right \
         from it: the recover action, with the recovery kit, makes it an owner's again"
    )
}

/// Makes a member an owner, whose computers then read every folder.
pub(crate) fn second_owner(dirs: &Dirs, net: &Net) -> Result<String> {
    let keys = net.keys()?.context("this computer is in no team")?;
    let text = "Who becomes an owner? Type their name as the team shows it.\n\nAn owner reads \
                every shared folder, adds and removes people, and can win the team back at once \
                if your computer is lost. Taking an owner's role away needs the recovery kit.";
    let Some(name) = typed("Add an owner", text)? else {
        return Ok(NOT_NOW.into());
    };
    let name = name.trim();
    let (transport, access) = (net.transport(&keys.relay)?, net.access(&keys)?);
    let state = State::open(&sync::db(dirs))?;
    let p = team::Party {
        transport: transport.as_ref(),
        state: &state,
        access: &access,
        keys: &keys,
    };
    let person = team::person_named(&p, name)?.context(
        "one person of that name has to be in the team: invite and approve their computer first",
    )?;
    let text = format!(
        "Make {:?} an owner?\n\nEvery computer of theirs gets every shared folder.",
        printable(name)
    );
    if !confirm("Make them an owner?", &text, "Make owner")? {
        return Ok(NOT_NOW.into());
    }
    team::set_owner(&p, person)?;
    recovery::note(&p)?;
    with_kept(&state, "the team has another owner".into())
}

/// With the kit: on a computer in no team it recovers one; on an owner's it replaces the kit, takes
/// owners' computers out, and finishes what an earlier change left.
pub(crate) fn recover(dirs: &Dirs, net: &Net) -> Result<String> {
    let db = sync::db(dirs);
    let unfinished = db.try_exists()? && State::open(&db)?.recovering()?;
    match net.keys()? {
        Some(keys) if !unfinished => with_kit(dirs, net, &keys),
        keys => alone(dirs, net, keys.filter(|_| unfinished)),
    }
}

/// `ask` made again with a new ticket where the relay says that the kit's has run out. None where
/// no new one was given.
fn past_the_ticket<T>(
    kit: &mut Kit,
    mut ask: impl FnMut(&Kit) -> Result<T, SyncError>,
) -> Result<Option<T>> {
    loop {
        match ask(kit) {
            Err(SyncError::TicketExpired) => {
                let text = "The ticket in the recovery kit has run out. Paste a new one.";
                let Some(new) = typed("A new ticket", text)? else {
                    return Ok(None);
                };
                let org = Ticket::org_unverified(new.trim()).ok();
                ensure!(org == Some(kit.org()), "that is not a ticket of this team");
                kit.use_ticket(new.trim());
            }
            done => return Ok(Some(done?)),
        }
    }
}

/// How long until `state`'s recovery may be taken, in whole hours, by this computer's clock.
fn hours_left(release_ms: u64) -> u64 {
    let now = u64::try_from(SystemClock.now().as_millisecond()).unwrap_or_default();
    release_ms.saturating_sub(now).div_ceil(3_600_000)
}

/// `status`'s words for a recovery released at `release_ms`.
pub(crate) fn waits(release_ms: u64) -> String {
    match hours_left(release_ms) {
        0 => "can be finished now".into(),
        hours => format!("can be finished in about {hours} hours"),
    }
}

/// Recovers a team with its kit alone, on a computer in no team. `keys` are of a recovery this
/// computer began and did not finish.
fn alone(dirs: &Dirs, net: &Net, keys: Option<Keys>) -> Result<String> {
    let text = "Type the team's recovery kit.\n\nThis is for a team none of whose owners has a \
                computer left. If one does, add this computer from there instead.";
    let Some(mut kit) = asked_kit(text)? else {
        return Ok(NOT_NOW.into());
    };
    if let Some(keys) = &keys {
        ensure!(keys.org == kit.org(), "that is the kit of another team");
    }
    let origin = crate::sync_http::origin(kit.relay())?;
    let shown = printable(origin.as_str());
    let transport = net.transport(kit.relay())?;
    let ask = format!("Ask the relay at {shown} whether this team is being recovered?");
    if keys.is_none() && !confirm("Recover a team?", &ask, "Ask")? {
        return Ok(NOT_NOW.into());
    }
    let relay = transport.as_ref();
    if keys.is_none() {
        let asked = past_the_ticket(&mut kit, |kit| recovery::status_of_kit(relay, kit))?;
        match asked {
            None => return Ok(NOT_NOW.into()),
            Some(RecoveryState {
                release_ms: None, ..
            }) => {
                let text = "Start recovering this team?\n\nEvery computer of the team is told. \
                            After 72 hours, ask brain to recover it here again and type the kit \
                            once more. An owner who still has a computer can end it until then.";
                if !confirm("Start recovering?", text, "Start")? {
                    return Ok(NOT_NOW.into());
                }
                let started = recovery::start(relay, &kit)?;
                let when = started.release_ms.map(waits).unwrap_or_default();
                return Ok(format!("the recovery is started and {when}"));
            }
            Some(RecoveryState {
                release_ms: Some(at),
                ..
            }) if hours_left(at) > 0 => {
                return Ok(format!("the recovery waits and {}", waits(at)));
            }
            Some(_) => {}
        }
    }
    release(dirs, net, relay, kit, keys)
}

/// Takes the recovery whose delay has passed.
fn release(
    dirs: &Dirs,
    net: &Net,
    relay: &dyn Transport,
    mut kit: Kit,
    held: Option<Keys>,
) -> Result<String> {
    let next = match &held {
        None => None,
        Some(_) => {
            let text = "Type the new recovery kit too, the one this computer showed you when the \
                        recovery was begun here.";
            let Some(next) = asked_kit(text)? else {
                return Ok(NOT_NOW.into());
            };
            ensure!(next.org() == kit.org(), "that is the kit of another team");
            Some(next)
        }
    };
    let begun = held.is_some();
    let old_ticket = Zeroizing::new(kit.ticket().to_string());
    let new = NewDb::of(dirs)?;
    let state = State::open(&sync::db(dirs))?;
    let read = past_the_ticket(&mut kit, |kit| {
        recovery::owner_computers(relay, &state, kit)
    });
    // Once the new kit is in place the old one reads nothing, and only the folders are left.
    let read = match (read, &next) {
        (Err(_), Some(next)) => Some(recovery::owner_computers(relay, &state, next)?),
        (read, _) => read?,
    };
    let Some(computers) = read else {
        return Ok(NOT_NOW.into());
    };
    let mine = held.as_ref().map(Keys::access_key);
    let others: Vec<_> = computers
        .iter()
        .filter(|c| Some(c.access) != mine)
        .collect();
    let added_by = |from: &[Id]| match (adds::added_by_kit(relay, &state, &kit, from), &next) {
        (Err(_), Some(next)) => adds::added_by_kit(relay, &state, next, from),
        (added, _) => added,
    };
    let lost = taken_out(
        "Which computers are gone?",
        "These are the computers of the team's owners",
        "Type the numbers of those that are lost or stolen, or 0 for none. They are taken out of \
         the team, and the rest stay.",
        &others,
        added_by,
    )?;
    let Some(out) = lost else {
        return Ok(NOT_NOW.into());
    };
    let mut people: Vec<(Id, &str)> = Vec::new();
    for c in computers.iter().filter(|c| c.owner) {
        if !people.iter().any(|(id, _)| *id == c.person) {
            people.push((c.person, &c.person_name));
        }
    }
    let person = match people[..] {
        [] => anyhow::bail!("the team has no owner's computer the kit can read"),
        [(only, _)] => only,
        _ => {
            let text = "Several people own this team. Type your name as the team shows it.";
            let Some(name) = typed("Whose computer is this?", text)? else {
                return Ok(NOT_NOW.into());
            };
            let found = people.iter().find(|(_, n)| *n == name.trim());
            found.context("no owner of the team has that name")?.0
        }
    };
    let next = match next {
        Some(next) => next,
        None => {
            let next = Kit::new(&recovery::new_keys(&kit), kit.ticket());
            if !proved(next.text())? {
                return Ok(UNCHANGED.into());
            }
            next
        }
    };
    let text = "Finish recovering the team?\n\nThis computer becomes an owner's, the lost \
                computers are taken out, and the new recovery kit takes the place of the old. \
                Keep both kits until brain says it is done.";
    if !confirm("Finish recovering?", text, "Recover")? {
        return Ok(UNCHANGED.into());
    }

    let socket = Socket::connect(kit.relay(), kit.org(), kit.access())
        .and_then(|socket| recovery::logs(&socket, &kit).map_err(|_| brain_sync::Offline));
    let logs = match socket {
        Ok(logs) => logs,
        Err(_) => {
            let socket = Socket::connect(next.relay(), next.org(), next.access())?;
            recovery::logs(&socket, &next)?
        }
    };
    let _passing = passing(dirs)?;
    // Saved before anything is sent, so the relay never lists a computer whose seed is nowhere.
    // No pass runs until it is done.
    state.set_recovering(true)?;
    new.keep();
    let keys = match held {
        Some(keys) => keys,
        None => {
            let mut keys = recovery::new_keys(&kit);
            keys.machine = net.machine();
            net.secrets().store(TICKET_ITEM, kit.ticket().as_bytes())?;
            net.save_keys(&keys)?;
            keys
        }
    };
    if begun && kit.ticket() != old_ticket.as_str() {
        // A new one was given above.
        net.secrets().store(TICKET_ITEM, kit.ticket().as_bytes())?;
    }
    let access = net.access(&keys)?;
    let p = team::Party {
        transport: relay,
        state: &state,
        access: &access,
        keys: &keys,
    };
    let release = Release {
        kit: &kit,
        next: &next,
        person,
        computer: &sync::computer_name(),
        lost: &out.remove,
        logs: &logs,
    };
    let done = recovery::release(&p, &release)?;
    if !done.waiting.is_empty() {
        return Ok(format!(
            "{} of the team's logs did not answer: keep both kits and ask brain to recover again",
            done.waiting.len()
        ));
    }
    state.set_recovering(false)?;
    recovery::note(&p)?;
    let said = "the team is recovered: ask brain to accept its folders here, and throw the old kit \
                away";
    with_kept(&state, out.with_later(&p, said.into()))
}

/// On an owner's computer: a new kit in place of the old, with the owners' computers picked taken
/// out. Where an earlier change was cut short, that one is finished.
fn with_kit(dirs: &Dirs, net: &Net, keys: &Keys) -> Result<String> {
    let state = State::open(&sync::db(dirs))?;
    let behind = !state.waiting_for_kit()?.is_empty();
    let text = match behind {
        true => {
            "A change to the team is unfinished. Type the recovery kit the team had before it to \
             finish it."
        }
        false => {
            "Type the team's recovery kit.\n\nWith it you put a new kit in its place, which ends \
             a recovery you did not start, and take lost computers of an owner out of the team."
        }
    };
    let Some(kit) = asked_kit(text)? else {
        return Ok(NOT_NOW.into());
    };
    ensure!(kit.org() == keys.org, "that is the kit of another team");
    let (transport, access) = (net.transport(&keys.relay)?, net.access(keys)?);
    let p = team::Party {
        transport: transport.as_ref(),
        state: &state,
        access: &access,
        keys,
    };
    let mut out = Out::default();
    let done = if behind {
        let text = "If that change replaced the kit, type the new one too. If it did not, type \
                    the same one again.";
        let Some(other) = asked_kit(text)? else {
            return Ok(NOT_NOW.into());
        };
        let _passing = passing(dirs)?;
        change(&p, &[&kit, &other], &Change::default())?
    } else {
        let computers = recovery::owners_computers(&p)?;
        let mine = keys.access_key();
        let others: Vec<_> = computers.iter().filter(|c| c.access != mine).collect();
        if !others.is_empty() {
            let picks = taken_out(
                "Take a computer out?",
                "These are the other computers of the team's owners",
                "Type the numbers of those to take out of the team, or 0 to only replace the kit.",
                &others,
                |from| adds::added_by(&p, from),
            )?;
            let Some(picks) = picks else {
                return Ok(NOT_NOW.into());
            };
            out = picks;
        }
        let text = format!(
            "Put the new recovery kit in place of the old, take {} computer(s) out of the team and \
             {} out of a single folder?\n\nEach deletes the copies it received that nobody changed \
             since. Keep both kits until brain says it is done.",
            out.remove.len(),
            out.revoke.len()
        );
        let wanted = Change {
            remove: &out.remove,
            revoke: &out.revoke,
            ..Change::default()
        };
        match with_a_new_kit(dirs, net, &p, &kit, &wanted, &text)? {
            Some(done) => done,
            None => return Ok(UNCHANGED.into()),
        }
    };
    recovery::note(&p)?;
    with_kept(
        &state,
        match done.waiting.len() {
            0 => out.with_later(
                &p,
                "the change is made everywhere: the old recovery kit can be thrown away".into(),
            ),
            n => {
                // The team log says who left the team, and nothing of who left a folder alone.
                let again = match !out.revoke.is_empty() {
                    true => ", and once that is done look again at what was added",
                    false => "",
                };
                format!("{}{again}", unfinished(n))
            }
        },
    )
}

const UNCHANGED: &str = "not now: nothing was changed";

fn unfinished(logs: usize) -> String {
    format!(
        "{logs} of the team's logs did not answer: keep both kits and ask brain to recover again"
    )
}

/// `wanted`, with a new kit in place of `kit`, once the person has kept the new one and says yes to
/// `text`. None where they do not.
fn with_a_new_kit(
    dirs: &Dirs,
    net: &Net,
    p: &team::Party<'_>,
    kit: &Kit,
    wanted: &Change<'_>,
    text: &str,
) -> Result<Option<Removal>> {
    let next = Kit::new(p.keys, &ticket_text(net)?);
    if !proved(next.text())? || !confirm("Change the team?", text, "Change")? {
        return Ok(None);
    }
    let _passing = passing(dirs)?;
    let wanted = Change {
        kit: Some(&next),
        ..*wanted
    };
    Ok(Some(change(p, &[kit, &next], &wanted)?))
}

/// Takes an owner's role from a person, who goes on as a member and keeps every folder. They may
/// have been shown the kit, so a new one takes its place.
pub(crate) fn demote(dirs: &Dirs, net: &Net) -> Result<String> {
    let keys = net.keys()?.context("this computer is in no team")?;
    let state = State::open(&sync::db(dirs))?;
    ensure!(
        state.waiting_for_kit()?.is_empty(),
        "a change to the team is unfinished: the recover action finishes it first"
    );
    let text = "Who stops being an owner? Type their name as the team shows it.\n\nThey stay in \
                the team and keep every folder they have. It takes the recovery kit, and puts a new \
                one in its place.";
    let Some(name) = typed("Take an owner's role?", text)? else {
        return Ok(NOT_NOW.into());
    };
    let name = name.trim();
    let (transport, access) = (net.transport(&keys.relay)?, net.access(&keys)?);
    let p = team::Party {
        transport: transport.as_ref(),
        state: &state,
        access: &access,
        keys: &keys,
    };
    let person = team::other_owner_named(&p, name)?
        .context("no other owner of the team has that name, or more than one has")?;
    let Some(kit) = asked_kit("Type the team's recovery kit.")? else {
        return Ok(NOT_NOW.into());
    };
    ensure!(kit.org() == keys.org, "that is the kit of another team");
    let text = format!(
        "Make {:?} a member, and put the new recovery kit in place of the old?\n\nEvery computer of \
         theirs keeps its folders and changes nobody's rights any more. Keep both kits until brain \
         says it is done.",
        printable(name)
    );
    let wanted = Change {
        demote: &[person],
        ..Change::default()
    };
    let Some(done) = with_a_new_kit(dirs, net, &p, &kit, &wanted, &text)? else {
        return Ok(UNCHANGED.into());
    };
    recovery::note(&p)?;
    let said = match done.waiting.len() {
        0 => "that owner is a member now, and the old recovery kit can be thrown away".into(),
        n => unfinished(n),
    };
    with_kept(&state, said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_takes_the_numbers_of_its_own_lines_only() {
        let marked = [false, true, true];
        let of = |said| places(said, 25, &marked).ok();
        assert_eq!(of("26, 28"), Some(vec![25, 27]));
        assert_eq!(of("marked 26"), Some(vec![26, 27, 25]));
        assert_eq!(of("0"), Some(vec![]));
        assert_eq!(of(""), Some(vec![]));
        for wrong in ["25", "29", "all", "-1"] {
            assert_eq!(of(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_what_came_after_the_time_and_is_still_there_is_marked() {
        let added = |at_ms, gone, here| Added {
            device: Id([1; 16]),
            folder: None,
            name: "laptop".into(),
            person: "Grace".into(),
            owner: false,
            here,
            gone,
            at_ms,
            depth: 0,
        };
        let since = Some(5);
        assert!(is_marked(&added(Some(6), false, false), since));
        for not in [
            added(Some(5), false, false),
            added(Some(0), false, false),
            added(None, false, false),
            added(Some(6), true, false),
            added(Some(6), false, true),
        ] {
            assert!(!is_marked(&not, since), "{not:?}");
        }
        assert!(!is_marked(&added(Some(6), false, false), None));
        assert_eq!(safe_until(" 0 ").unwrap(), None);
        assert!(safe_until("2026-03-14 09:30").unwrap().is_some());
        assert!(safe_until("yesterday").is_err());
    }
}
