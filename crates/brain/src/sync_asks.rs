//! The requests `team_sync` leaves, and the windows that answer them. An action that sends or
//! writes only leaves a request here; `serve` asks the person about each in the system's own
//! window, or at a terminal where none can open, and only their yes reaches the relay. No code,
//! kit, invite or ticket is in a request, a reply or a file: each is shown or typed in a window.
//! The daemon calls `serve` (Task 11, P1); `brain sync answer` calls it at a terminal.

use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dialog::{self, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_dir_private, remove, rename_within, write_atomic};
use brain_seal::DeviceSeed;
use brain_seal::codes::hides;
use brain_sync::SyncError;
use brain_sync::join::{Approved, Approving, Invite, Joining, Polled, Whose, open_requests};
use brain_sync::keys::TICKET_ITEM;
use brain_sync::{Keys, State, Timer, Waiter, team};
use brain_wire::{Id, Ticket};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::config::Config;
use crate::share::REQUESTS;
use crate::sync::{self, Net};

/// The folder under `REQUESTS` that holds team sync's requests, one file each.
const FOLDER: &str = "sync";
/// What the last answered request came to, for `status`. It never holds a code.
const RESULT: &str = "sync.result";

/// What a person asked `team_sync` to do that needs their yes in a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Request {
    Create,
    Invite,
    Join,
    Approve,
    /// `folder` is relative to the vault, as `share::resolve` spells it.
    Share {
        folder: String,
        people: Vec<String>,
    },
    Accept,
    Ticket,
    /// `folder` is relative to the vault.
    Reset {
        folder: String,
    },
    Leave,
    On,
}

impl Request {
    /// The request's one word, as `status` names it.
    pub fn word(&self) -> &'static str {
        match self {
            Request::Create => "create",
            Request::Invite => "invite",
            Request::Join => "join",
            Request::Approve => "approve",
            Request::Share { .. } => "share",
            Request::Accept => "accept",
            Request::Ticket => "ticket",
            Request::Reset { .. } => "reset",
            Request::Leave => "leave",
            Request::On => "on",
        }
    }
}

fn folder(dirs: &Dirs) -> PathBuf {
    dirs.data.join(REQUESTS).join(FOLDER)
}

/// Leaves `request` for a window to ask about. The same request asked twice is one.
pub fn leave(dirs: &Dirs, request: &Request) -> Result<()> {
    if waiting(dirs)?.iter().any(|(_, held)| held == request) {
        return Ok(());
    }
    let name = format!(
        "{:020}-{}.json",
        SystemClock.now().as_nanosecond(),
        request.word()
    );
    let rel = Path::new(REQUESTS).join(FOLDER).join(name);
    write_atomic(
        &dirs.data,
        &rel,
        &serde_json::to_vec(request)?,
        Privacy::Private,
    )?;
    Ok(())
}

/// Drops each request over a day old unasked, and says so in the last result.
pub fn drop_stale(dirs: &Dirs) -> Result<()> {
    for (path, request) in queued(dirs)? {
        if stale(&path) {
            remove(&path)?;
            let word = request.word();
            record(
                dirs,
                &format!("the last {word} waited over a day and was dropped"),
            )?;
        }
    }
    Ok(())
}

/// The requests waiting for an answer, oldest first. One older than a day waits no more.
pub fn waiting(dirs: &Dirs) -> Result<Vec<(PathBuf, Request)>> {
    let mut queued = queued(dirs)?;
    queued.retain(|(path, _)| !stale(path));
    Ok(queued)
}

/// Whether the request at `path`, whose name starts with when it was left, is over a day old.
fn stale(path: &Path) -> bool {
    let left = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.split_once('-'))
        .and_then(|(nanos, _)| nanos.parse::<i128>().ok());
    let now = SystemClock.now().as_nanosecond();
    left.is_none_or(|left| now - left > STALE.as_nanos() as i128)
}

/// Every request left, oldest first. One that cannot be read is skipped.
fn queued(dirs: &Dirs) -> Result<Vec<(PathBuf, Request)>> {
    let mut held = match fs::read_dir(folder(dirs)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect::<Vec<_>>(),
    };
    held.sort();
    Ok(held
        .into_iter()
        .filter_map(|path| {
            let request = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some((path, request))
        })
        .collect())
}

/// What the last answered request came to.
pub fn last_result(dirs: &Dirs) -> Option<String> {
    let said = fs::read_to_string(dirs.data.join(REQUESTS).join(RESULT)).ok()?;
    Some(said.trim().to_string()).filter(|s| !s.is_empty())
}

fn record(dirs: &Dirs, said: &str) -> Result<()> {
    let rel = Path::new(REQUESTS).join(RESULT);
    Ok(write_atomic(
        &dirs.data,
        &rel,
        said.as_bytes(),
        Privacy::Private,
    )?)
}

/// Held while requests are asked about, so that two processes never ask at once.
const SERVING: &str = "sync.lock";
/// A request nobody answered for this long is dropped unasked.
const STALE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Asks about every waiting request, oldest first, and does each the person says yes to. A
/// request is gone once asked about, whatever the answer; one that could not be asked (no window
/// and no terminal) stays, and that is the error.
pub fn serve(dirs: &Dirs) -> Result<()> {
    let Some(_one) = Lock::try_acquire(&dirs.data.join(REQUESTS).join(SERVING))? else {
        bail!("brain is already asking about a request: answer that window first");
    };
    drop_stale(dirs)?;
    let net = Net::of(dirs);
    for (path, request) in waiting(dirs)? {
        let done = answer(dirs, &net, &request);
        if let Err(e) = &done
            && e.chain()
                .any(|c| c.downcast_ref::<io::Error>().is_some_and(unasked))
        {
            return done.map(drop);
        }
        remove(&path)?;
        let said = match done {
            Ok(said) => said,
            Err(e) => format!("the last {} did not work: {e:#}", request.word()),
        };
        record(dirs, &said)?;
    }
    Ok(())
}

/// A window that could not open, so the request was never asked about.
fn unasked(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported
}

fn answer(dirs: &Dirs, net: &Net, request: &Request) -> Result<String> {
    match request {
        Request::Create => create(dirs, net),
        Request::Invite => invite(net),
        Request::Join => join(dirs, net),
        Request::Approve => approve(dirs, net),
        Request::Share { folder, people } => share(dirs, net, folder, people),
        Request::Accept => accept(dirs, net),
        Request::Ticket => ticket(net),
        Request::Reset { folder } => reset(dirs, folder),
        Request::Leave => leave_team(dirs, net),
        Request::On => turn_on(dirs),
    }
}

const NOT_NOW: &str = "not now: nothing was sent";

/// Held by a sync pass while it runs, and by what moves a synced folder or `sync.db` aside.
const PASSING: &str = "pass.lock";

pub fn passing(dirs: &Dirs) -> Result<Lock> {
    Ok(Lock::acquire(&dirs.data.join(REQUESTS).join(PASSING))?)
}

fn turn_on(dirs: &Dirs) -> Result<String> {
    let text = "Turn team sync on?\n\nWhat you changed in synced folders since it was turned off \
                is sent to the team.";
    if !confirm("Turn team sync on?", text, "Turn on")? {
        return Ok(NOT_NOW.into());
    }
    let db = sync::db(dirs);
    ensure!(db.try_exists()?, "this computer is in no team");
    State::open(&db)?.set_off(false)?;
    Ok("team sync is on".into())
}

/// A `sync.db` that was not there before a team was asked for, removed again unless the team
/// was made or joined.
struct NewDb(Option<PathBuf>);

impl NewDb {
    fn of(dirs: &Dirs) -> Result<NewDb> {
        let db = sync::db(dirs);
        Ok(NewDb((!db.try_exists()?).then_some(db)))
    }

    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for NewDb {
    fn drop(&mut self) {
        let Some(db) = &self.0 else { return };
        for end in ["", "-wal", "-shm"] {
            let mut path = db.clone().into_os_string();
            path.push(end);
            // Left behind, it says only that a team was asked for.
            let _ = remove(Path::new(&path));
        }
    }
}

/// Each window is the system's own, or a terminal prompt where none can open (`dialog::typed`),
/// so what is typed is zeroed when dropped.
fn confirm(title: &str, text: &str, yes: &'static str) -> Result<bool> {
    Ok(dialog::typed(&Ask::Confirm { title, text, yes })?.is_some())
}

fn typed(title: &str, text: &str) -> Result<Option<impl Deref<Target = String> + use<>>> {
    Ok(dialog::typed(&Ask::Type {
        title,
        text,
        ok: "Continue",
    })?)
}

fn show(title: &str, text: &str) -> Result<bool> {
    Ok(dialog::typed(&Ask::Show {
        title,
        text,
        done: "Done",
    })?
    .is_some())
}

/// The keys of the team this computer is in.
fn keys(net: &Net) -> Result<Keys> {
    net.keys()?.context("this computer is in no team")
}

fn ticket_text(net: &Net) -> Result<String> {
    let held = net
        .secrets()
        .load(TICKET_ITEM)?
        .context("this computer holds no ticket")?;
    Ok(String::from_utf8(held.to_vec())?)
}

fn create(dirs: &Dirs, net: &Net) -> Result<String> {
    ensure!(net.keys()?.is_none(), "this computer is already in a team");
    let config = Config::load(dirs)?;
    let computer = sync::computer_name();
    let Some(relay) = typed("Create a team", "Type the address of the team's relay.")? else {
        return Ok(NOT_NOW.into());
    };
    let Some(ticket) = typed("Create a team", "Paste the team's ticket.")? else {
        return Ok(NOT_NOW.into());
    };
    let (relay, ticket) = (relay.trim(), ticket.trim());
    // As the relay will be reached, so a look-alike name shows as what it is.
    let shown = crate::sync_http::origin(relay)?;
    Ticket::org_unverified(ticket).map_err(|_| anyhow::anyhow!("that is not a ticket"))?;
    let text = format!(
        "Create a team on the relay at {}?\n\nThe relay learns this computer's public keys and a \
         random team number. It never learns your name, {:?}, this computer's name, {:?}, or \
         any note.",
        printable(shown.as_str()),
        printable(&config.me),
        printable(&computer)
    );
    if !confirm("Create a team?", &text, "Create")? {
        return Ok(NOT_NOW.into());
    }
    let founding = team::found(relay, ticket, &computer, &config.me)?;
    // Shown, then three of its groups typed back, before the team exists: a closed window
    // leaves no team without its kit.
    let kit = Zeroizing::new(founding.kit().to_string());
    // Groups of four apart by dashes, shown eight to a line.
    let groups: Vec<&str> = kit
        .split(['-', ' ', '\n'])
        .filter(|g| !g.is_empty())
        .collect();
    let lines = Zeroizing::new(
        groups
            .chunks(8)
            .map(|row| row.join(" "))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    loop {
        let text = Zeroizing::new(format!(
            "Write down this recovery kit and keep it somewhere safe, away from this computer. \
             With it a lost team can be recovered; without it, it cannot.\n\n{}\n\nbrain shows \
             it once and keeps no copy.",
            *lines
        ));
        if !show("Your recovery kit", &text)? {
            return Ok("not now: no team was made".into());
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
            return Ok("not now: no team was made".into());
        };
        let back: Vec<&str> = back.split_whitespace().collect();
        let right = back.len() == 3
            && wanted
                .iter()
                .zip(&back)
                .all(|(&n, typed)| groups[n].eq_ignore_ascii_case(typed));
        if right {
            break;
        }
    }
    let transport = net.transport(relay)?;
    let new = NewDb::of(dirs)?;
    let state = State::open(&sync::db(dirs))?;
    // Saved before anything is sent, so no team is made whose seed is nowhere.
    let mut keys = founding.keys();
    keys.machine = net.machine();
    net.secrets().store(TICKET_ITEM, ticket.as_bytes())?;
    net.save_keys(&keys)?;
    if let Err(error) = founding.commit(transport.as_ref(), &state) {
        // Only a refusal says the team is not at the relay: after anything else, a server's
        // own error included, it may stand there, and the seed is all that reaches it.
        if matches!(
            error,
            SyncError::Refused(..500)
                | SyncError::Conflict
                | SyncError::TicketExpired
                | SyncError::ClockWrong
        ) {
            net.forget_keys()?;
        } else {
            new.keep();
        }
        return Err(error.into());
    }
    new.keep();
    Ok("the team is made".into())
}

/// Three different groups of `count`, in order; any three where there are fewer.
fn three(count: usize) -> [usize; 3] {
    let count = count.max(1);
    let mut picked = Vec::with_capacity(3);
    while picked.len() < 3.min(count) {
        let mut byte = [0; 8];
        getrandom::fill(&mut byte).expect("the system's random numbers");
        let n = (u64::from_le_bytes(byte) % count as u64) as usize;
        if !picked.contains(&n) {
            picked.push(n);
        }
    }
    while picked.len() < 3 {
        picked.push(picked[picked.len() - 1]);
    }
    picked.sort_unstable();
    [picked[0], picked[1], picked[2]]
}

fn invite(net: &Net) -> Result<String> {
    let keys = keys(net)?;
    let text = "Make an invite? Whoever you give it to can ask to join the team, and you approve \
                each computer with two codes. Send it the way you would send a password.";
    if !confirm("Invite to the team?", text, "Make")? {
        return Ok(NOT_NOW.into());
    }
    let identity = keys.seed.identity(keys.org.0).public().hash();
    let mut invite = Invite {
        relay: keys.relay.clone(),
        org: keys.org,
        log: None,
        ticket: ticket_text(net)?,
        inviter: identity,
        genesis: keys.genesis,
    };
    let text = Zeroizing::new(encode_invite(&invite));
    invite.ticket.zeroize();
    let shown = dialog::typed(&Ask::Copy {
        title: "Your invite",
        text: "Copy this invite and send it to the person joining. Then ask brain to approve \
               their computer. What the Copy button copies leaves the clipboard after 90 \
               seconds, so paste it soon.",
        value: &text,
        done: "Done",
    })?;
    Ok(match shown {
        Some(_) => "an invite was shown".into(),
        None => "not now: the invite was closed".into(),
    })
}

/// An invite as one string a person pastes: `brain1-`, then the relay address, the organisation,
/// the inviter and the genesis hash in hex with `-` between, then the ticket.
pub fn encode_invite(invite: &Invite) -> String {
    format!(
        "brain1-{}-{}-{}-{}-{}",
        hex(invite.relay.as_bytes()),
        hex(&invite.org.0),
        hex(&invite.inviter),
        hex(&invite.genesis),
        invite.ticket
    )
}

pub fn decode_invite(text: &str) -> Result<Invite> {
    let bad = || anyhow::anyhow!("that is not an invite");
    let rest = text.trim().strip_prefix("brain1-").ok_or_else(bad)?;
    let mut parts = rest.splitn(5, '-');
    let mut next = || parts.next().ok_or_else(bad);
    let relay = String::from_utf8(unhex(next()?).ok_or_else(bad)?)?;
    let org: [u8; 16] = unhex(next()?)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(bad)?;
    let inviter: [u8; 32] = unhex(next()?)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(bad)?;
    let genesis: [u8; 32] = unhex(next()?)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(bad)?;
    let ticket = next()?.to_string();
    ensure!(
        Ticket::org_unverified(&ticket).is_ok_and(|t| t == Id(org)),
        bad()
    );
    Ok(Invite {
        relay,
        org: Id(org),
        log: None,
        ticket,
        inviter,
        genesis,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// How long a join waits between asks of the relay while the other computer answers.
const POLL: std::time::Duration = std::time::Duration::from_secs(3);
/// How long the joiner waits, its code typed, for the owner to type theirs.
const WELCOME_WAIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// How long the joiner waits for an owner to answer: the relay's 30 minutes, by this clock.
const CHALLENGE_WAIT: std::time::Duration = std::time::Duration::from_secs(31 * 60);
/// How often a finish code is asked for before the join is given up.
const CODE_TRIES: u32 = 3;

fn join(dirs: &Dirs, net: &Net) -> Result<String> {
    ensure!(net.keys()?.is_none(), "this computer is already in a team");
    let mut refused = "";
    let (pasted, invite) = loop {
        let prompt = format!("{refused}Paste the invite you were sent.");
        let Some(pasted) = typed("Join a team", &prompt)? else {
            return Ok(NOT_NOW.into());
        };
        if let Ok(invite) = decode_invite(&pasted) {
            break (pasted, invite);
        }
        refused = "That is not a whole invite. Copy all of it, from brain1- to its end.\n\n";
    };
    // The paste box showed only the end. Whole, an invite is ASCII, so any byte is a boundary.
    let whole = pasted.trim();
    let computer = sync::computer_name();
    let shown = crate::sync_http::origin(&invite.relay)?;
    let text = format!(
        "Ask to join the team on the relay at {}?\n\nTeam number: {}\nYou pasted: {}...{}\n\n\
         The relay learns this computer's public keys. The team's owner sees this computer's \
         name, {:?}, and approves it with two codes.",
        printable(shown.as_str()),
        hex(&invite.org.0[..4]),
        &whole[..12],
        &whole[whole.len() - 12..],
        printable(&computer)
    );
    if !confirm("Join the team?", &text, "Join")? {
        return Ok(NOT_NOW.into());
    }
    let transport = net.transport(&invite.relay)?;
    let new = NewDb::of(dirs)?;
    let state = State::open(&sync::db(dirs))?;
    let seed = DeviceSeed::random();
    let seed_bytes = seed.to_bytes();
    let mut joining = Joining::start(transport.as_ref(), &invite, seed, &computer)?;
    let timer = Timer::default();
    let until = Instant::now() + CHALLENGE_WAIT;
    let code = loop {
        match joining.poll(transport.as_ref())? {
            Polled::Challenged { approve_code } => break approve_code,
            Polled::Waiting | Polled::Welcomed => {
                ensure!(Instant::now() < until, "no owner answered in time");
                timer.wait(Some(POLL));
            }
        }
    };
    let asked = format!(
        "Read this code to the owner approving this computer:\n\n{}\n\nThen type the code \
         their screen shows.",
        code.text()
    );
    let mut tries = 0;
    let finish = loop {
        let again = if tries == 0 {
            ""
        } else {
            "That is not the code their screen shows.\n\n"
        };
        let prompt = format!("{again}{asked}");
        let Some(finish) = typed("Join the team", &prompt)? else {
            return Ok("not now: the request ends on its own".into());
        };
        tries += 1;
        if joining.finishes(&finish) {
            break finish;
        }
        ensure!(tries < CODE_TRIES, "the code did not match");
    };
    // Both sides show a code at once, so this one may be typed before the owner has finished.
    let until = Instant::now() + WELCOME_WAIT;
    while !matches!(joining.poll(transport.as_ref())?, Polled::Welcomed) {
        ensure!(Instant::now() < until, "the owner did not finish in time");
        timer.wait(Some(POLL));
    }
    let welcome = joining.finish(transport.as_ref(), &state, &finish)?;
    let _ = welcome;
    let keys = Keys {
        seed: DeviceSeed::from_bytes(&seed_bytes),
        org: invite.org,
        genesis: invite.genesis,
        inviter: invite.inviter,
        machine: net.machine(),
        relay: invite.relay.clone(),
    };
    // The ticket first: keys with no ticket would be a computer in a team it cannot reach.
    net.secrets().store(TICKET_ITEM, invite.ticket.as_bytes())?;
    net.save_keys(&keys)?;
    new.keep();
    Ok("this computer joined the team".into())
}

fn approve(dirs: &Dirs, net: &Net) -> Result<String> {
    let keys = keys(net)?;
    // Asked before the relay is: even the list of requests is fetched only after the yes.
    let text = "Approve a computer asking to join the team? Approve it only if you invited it and \
                its person is with you or on a call.\n\nType a name for the person whose \
                computer it is, one nobody in the team has yet.";
    let Some(name) = typed("Approve a computer?", text)? else {
        return Ok(NOT_NOW.into());
    };
    let name = printable(name.trim());
    let transport = net.transport(&keys.relay)?;
    let access = net.access(&keys)?;
    let state = State::open(&sync::db(dirs))?;
    // The newest, since an older one left unanswered was likely given up on.
    let now = u64::try_from(SystemClock.now().as_millisecond()).unwrap_or_default();
    let Some(request) = open_requests(transport.as_ref(), &access, &keys)?
        .into_iter()
        .filter(|r| !r.answered && r.expires_ms > now)
        .max_by_key(|r| r.opened_ms)
    else {
        return Ok("no computer is asking to join".into());
    };
    let mut approving = Approving::open(transport.as_ref(), &access, &keys, request.n)?;
    approving.whose(Whose::New(name.clone()));
    let finish = approving.challenge(transport.as_ref(), &keys)?;
    let computer = printable(approving.computer().unwrap_or_default());
    let text = format!(
        "The computer asking to join calls itself {computer:?}.\n\nAdd it as {name:?}? It reads \
         the team's list of people and computers, and gets no folder until one is shared with \
         them."
    );
    if !confirm("Add this computer?", &text, "Add")? {
        approving.decline(transport.as_ref())?;
        return Ok("not now: nothing was added".into());
    }
    let asked = format!(
        "Tell {name:?} this code:\n\n{}\n\nThen type the code their screen shows. The \
         computer joins once you continue.",
        finish.text()
    );
    let Some(code) = typed("Approve a computer", &asked)? else {
        // Ended, so that a joiner waiting for the welcome, or continuing later, hears at once.
        approving.decline(transport.as_ref())?;
        return Ok("not now: nothing was added".into());
    };
    match approving.approve(transport.as_ref(), &state, &keys, &code)? {
        Approved::Welcome(_) => Ok(format!("{name}'s computer joined the team")),
        Approved::Waiting(_) => Ok(format!("{name}'s computer waits for a second owner's yes")),
    }
}

fn share(dirs: &Dirs, net: &Net, folder: &str, people: &[String]) -> Result<String> {
    let keys = keys(net)?;
    // Checked again: the request file was left some time ago.
    let folder = &sync::shareable(dirs, folder)?;
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let path = vault.root.join(folder);
    let state = State::open(&sync::db(dirs))?;
    sync::not_overlapping(&state, &path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let names: Vec<String> = people.iter().map(|p| printable(p)).collect();
    let text = format!(
        "Share {:?} with {}?\n\nEvery computer of theirs gets its notes, end to end encrypted, \
         and what anyone writes there reaches everyone. The relay sees sizes and times, never \
         names or notes.",
        printable(folder),
        names.join(", ")
    );
    if !confirm("Share this folder?", &text, "Share")? {
        return Ok(NOT_NOW.into());
    }
    let transport = net.transport(&keys.relay)?;
    let access = net.access(&keys)?;
    let p = team::Party {
        transport: transport.as_ref(),
        state: &state,
        access: &access,
        keys: &keys,
    };
    team::share(&p, &path, &name, people)?;
    Ok(format!("{folder:?} is shared"))
}

fn accept(dirs: &Dirs, net: &Net) -> Result<String> {
    let keys = keys(net)?;
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let state = State::open(&sync::db(dirs))?;
    let transport = net.transport(&keys.relay)?;
    let access = net.access(&keys)?;
    let p = team::Party {
        transport: transport.as_ref(),
        state: &state,
        access: &access,
        keys: &keys,
    };
    let offered = team::offered(&p)?;
    if offered.is_empty() {
        return Ok("no folder waits to be accepted".into());
    }
    // The result reaches the AI, so no name a teammate chose is in it.
    let (mut kept, mut left) = (0, 0);
    for (log, name) in offered {
        let Ok(name) = sync::safe_name(&vault, &name) else {
            left += 1;
            continue;
        };
        let path = sync::fresh_path(&vault.root, name);
        let text = format!(
            "A teammate shared the folder {:?} with you. Keep it in a new folder at {}?",
            name,
            printable(&path.display().to_string())
        );
        if !confirm("Accept a shared folder?", &text, "Accept")? {
            continue;
        }
        create_dir_private(&path)?;
        team::accept(&state, log, &path)?;
        kept += 1;
    }
    Ok(match (kept, left) {
        (0, 0) => NOT_NOW.into(),
        (kept, 0) => format!("{kept} shared folder(s) accepted; status lists them"),
        (kept, left) => {
            format!("{kept} shared folder(s) accepted, {left} left for a name brain will not use")
        }
    })
}

fn ticket(net: &Net) -> Result<String> {
    let keys = keys(net)?;
    let Some(new) = typed("A new ticket", "Paste the team's new ticket.")? else {
        return Ok(NOT_NOW.into());
    };
    let org = Ticket::org_unverified(new.trim()).map_err(|_| anyhow::anyhow!("not a ticket"))?;
    ensure!(org == keys.org, "that ticket is for another team");
    net.secrets().store(TICKET_ITEM, new.trim().as_bytes())?;
    Ok("the new ticket is kept".into())
}

fn reset(dirs: &Dirs, folder: &str) -> Result<String> {
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let path = vault.root.join(folder);
    let state = State::open(&sync::db(dirs))?;
    let (log, held) = sync::log_of(&state, &path)?.context("that folder is not synced")?;
    let head = state
        .high_water(log)?
        .map_or("none".to_string(), |h| format!("entry {}", h.seq));
    let stopped = state.stopped(log)?;
    let text = format!(
        "Set {:?} aside and pull it afresh?\n\nThis computer holds the folder up to {head}{}. \
         Its files are moved to a folder beside it, and nothing in it is deleted or sent.",
        printable(&held.display().to_string()),
        match stopped {
            Some(n) => format!(", and it stopped after {n} refusals"),
            None => String::new(),
        }
    );
    if !confirm("Pull this folder afresh?", &text, "Set aside")? {
        return Ok(NOT_NOW.into());
    }
    let _passing = passing(dirs)?;
    let aside = sync::fresh_path(
        held.parent().context("a synced folder has a parent")?,
        &format!(
            "{} set aside",
            held.file_name().unwrap_or_default().to_string_lossy()
        ),
    );
    let parent = held.parent().context("a synced folder has a parent")?;
    // Forgotten before the files move: with nothing held of them, none reads as deleted.
    state.forget_log(log)?;
    state.restart(log)?;
    // Counted before the move, so that a move that fails is filled again too.
    state.count_reset()?;
    rename_within(
        parent,
        Path::new(held.file_name().context("a synced folder has a name")?),
        Path::new(aside.file_name().context("a folder set aside has a name")?),
    )?;
    create_dir_private(&held)?;
    state.set_folder(log, &held)?;
    Ok(format!(
        "{folder:?} was set aside at {} and is pulled afresh",
        aside.display()
    ))
}

fn leave_team(dirs: &Dirs, net: &Net) -> Result<String> {
    let text = "Leave the team?\n\nbrain forgets this computer's team keys and stops syncing. It \
                keeps every file: your synced folders stay as they are now. To come back, join \
                again.";
    if !confirm("Leave the team?", text, "Leave")? {
        return Ok(NOT_NOW.into());
    }
    let _passing = passing(dirs)?;
    // Set aside, never deleted, with the two files SQLite keeps beside it. Before the keys go:
    // where it cannot be moved, this computer is still in the team.
    let aside = format!(
        "{}.left-{}",
        brain_index::files::SYNC,
        SystemClock.now().as_millisecond()
    );
    for end in ["", "-wal", "-shm"] {
        let from = format!("{}{end}", brain_index::files::SYNC);
        if fs::symlink_metadata(dirs.data.join(&from)).is_ok() {
            rename_within(
                &dirs.data,
                Path::new(&from),
                Path::new(&format!("{aside}{end}")),
            )?;
        }
    }
    net.forget_keys()?;
    Ok("this computer left the team and kept every file".into())
}

/// `text` with control and formatting characters taken out, as a name a teammate wrote is before
/// a window shows it.
pub fn printable(text: &str) -> String {
    text.chars().filter(|&c| !hides(c)).collect()
}

/// Checks a request's words can be left at all: nothing here sends.
pub fn check(request: &Request) -> Result<()> {
    if let Request::Share { people, .. } = request
        && people.is_empty()
    {
        bail!("name the people the folder is shared with");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_reads_back_as_itself() {
        let ticket = Ticket {
            org: Id([7; 16]),
            not_after_ms: 9,
        }
        .sign(&ed25519_dalek::SigningKey::from_bytes(&[1; 32]));
        let invite = Invite {
            relay: "https://relay.example".into(),
            org: Id([7; 16]),
            log: None,
            ticket,
            inviter: [3; 32],
            genesis: [4; 32],
        };
        let text = encode_invite(&invite);
        assert_eq!(decode_invite(&text).unwrap(), invite);
        assert_eq!(decode_invite(&format!("  {text}\n")).unwrap(), invite);
        for n in 0..text.len() {
            assert!(decode_invite(&text[..n]).is_err(), "cut at {n}");
        }
    }

    #[test]
    fn an_invite_whose_ticket_names_another_team_is_refused() {
        let ticket = Ticket {
            org: Id([8; 16]),
            not_after_ms: 9,
        }
        .sign(&ed25519_dalek::SigningKey::from_bytes(&[1; 32]));
        let invite = Invite {
            relay: "https://relay.example".into(),
            org: Id([7; 16]),
            log: None,
            ticket,
            inviter: [3; 32],
            genesis: [4; 32],
        };
        assert!(decode_invite(&encode_invite(&invite)).is_err());
        assert!(decode_invite("brain1-zz").is_err());
        assert!(decode_invite("").is_err());
    }

    #[test]
    fn three_groups_are_different_and_in_order() {
        for _ in 0..100 {
            let [a, b, c] = three(12);
            assert!(a < b && b < c && c < 12);
        }
        assert_eq!(three(1), [0, 0, 0]);
    }

    #[test]
    fn a_name_loses_what_could_move_the_words() {
        assert_eq!(printable("Da\u{202e}na\n\u{1b}[2J"), "Dana[2J");
    }
}
