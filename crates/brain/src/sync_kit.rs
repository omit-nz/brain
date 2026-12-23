//! The windows that ask for the recovery kit: a team recovered on a new computer, and what an owner
//! changes with it. A kit is shown or typed in a window and is in no file, request or reply. What
//! these return reaches the AI, so it names no person or computer a teammate named.

use anyhow::{Context, Result, ensure};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_sync::keys::TICKET_ITEM;
use brain_sync::kit::{Change, Kit, change};
use brain_sync::recovery::{self, OwnerComputer, Release};
use brain_sync::{Keys, State, SyncError, Transport, team};
use brain_wire::{Id, RecoveryState, Ticket};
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

/// The computers a person picks by number, none for 0.
fn picked(typed: &str, of: &[&OwnerComputer]) -> Result<Vec<Id>> {
    let mut ids = Vec::new();
    for word in typed.split([' ', ',']).filter(|w| !w.is_empty()) {
        let n: usize = word.parse().context("type numbers from the list")?;
        if n == 0 {
            continue;
        }
        ids.push(of.get(n - 1).context("type numbers from the list")?.id);
    }
    Ok(ids)
}

/// `of` as a numbered list, each with its person.
fn numbered(of: &[&OwnerComputer]) -> String {
    let line = |(n, c): (usize, &&OwnerComputer)| {
        let (name, person) = (printable(&c.name), printable(&c.person_name));
        format!("{}. {name:?}, {person:?}", n + 1)
    };
    let lines: Vec<_> = of.iter().enumerate().map(line).collect();
    lines.join("\n")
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
    let taken = team::set_owner(&p, person)?;
    recovery::note(&p)?;
    Ok(match taken {
        true => "the team has another owner",
        false => {
            "the relay kept an owner's computer it once lowered as it was: the recover action, \
             with the recovery kit, makes it an owner's again"
        }
    }
    .into())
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
    let text = format!(
        "These are the computers of the team's owners:\n\n{}\n\nType the numbers of those that \
         are lost or stolen, or 0 for none. They are taken out of the team, and the rest stay.",
        numbered(&others)
    );
    let Some(said) = typed("Which computers are gone?", &text)? else {
        return Ok(NOT_NOW.into());
    };
    let lost = picked(&said, &others)?;
    let mut people: Vec<(Id, &str)> = Vec::new();
    for c in &computers {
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
                return Ok("not now: nothing was changed".into());
            }
            next
        }
    };
    let text = "Finish recovering the team?\n\nThis computer becomes an owner's, the lost \
                computers are taken out, and the new recovery kit takes the place of the old. \
                Keep both kits until brain says it is done.";
    if !confirm("Finish recovering?", text, "Recover")? {
        return Ok("not now: nothing was changed".into());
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
        lost: &lost,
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
    Ok(
        "the team is recovered: ask brain to accept its folders here, and throw the old kit away"
            .into(),
    )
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
        let mut remove = Vec::new();
        if !others.is_empty() {
            let text = format!(
                "These are the other computers of the team's owners:\n\n{}\n\nType the numbers \
                 of those to take out of the team, or 0 to only replace the kit.",
                numbered(&others)
            );
            let Some(said) = typed("Take a computer out?", &text)? else {
                return Ok(NOT_NOW.into());
            };
            remove = picked(&said, &others)?;
        }
        let next = Kit::new(keys, &ticket_text(net)?);
        if !proved(next.text())? {
            return Ok("not now: nothing was changed".into());
        }
        let text = format!(
            "Put the new recovery kit in place of the old, and take {} computer(s) out of the \
             team?\n\nEach deletes the copies it received that nobody changed since. Keep both \
             kits until brain says it is done.",
            remove.len()
        );
        if !confirm("Change the team?", &text, "Change")? {
            return Ok("not now: nothing was changed".into());
        }
        let _passing = passing(dirs)?;
        let wanted = Change {
            remove: &remove,
            demote: &[],
            kit: Some(&next),
        };
        change(&p, &[&kit, &next], &wanted)?
    };
    recovery::note(&p)?;
    Ok(match done.waiting.len() {
        0 => "the change is made everywhere: the old recovery kit can be thrown away".into(),
        n => format!(
            "{n} of the team's logs did not answer: keep both kits and ask brain to recover again"
        ),
    })
}
