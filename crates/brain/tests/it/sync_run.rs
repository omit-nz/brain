//! The daemon of a computer that is in a team, against a relay on this computer.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use brain_index::files;
use brain_index::store::Store;
use brain_seal::Act;
use brain_sync::{State, Transport, VaultFolder};
use brain_wire::{Method, Prove, Request, ServerMsg, Wire};
use tungstenite::Message;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::sync_log::{Computer, FOLDER, ORG, Relay, World, bodies};

#[derive(Default)]
struct Seen {
    sockets: AtomicUsize,
    closed: AtomicUsize,
    /// Set to keep a blob upload unanswered.
    hold: AtomicBool,
    holding: AtomicBool,
    answered: AtomicUsize,
}

/// A request of the daemon's, handed to the relay; or its socket, which is told of no heads.
fn serve(mut stream: TcpStream, relay: &Relay, seen: &Seen) -> std::io::Result<()> {
    let mut line = [0; 512];
    // Left unread, for the socket's own handshake.
    loop {
        let n = stream.peek(&mut line)?;
        if n == 0 {
            return Ok(());
        }
        if line[..n].contains(&b'\n') {
            break;
        }
    }
    if String::from_utf8_lossy(&line).contains("/socket ") {
        let mut socket = tungstenite::accept(stream).unwrap();
        let challenge = [3; 32];
        let hello = ServerMsg::Challenge(challenge).to_bytes();
        socket.send(Message::binary(hello)).unwrap();
        let proof = socket.read().unwrap().into_data();
        Prove::from_bytes(&proof)
            .unwrap()
            .verify(challenge)
            .unwrap();
        let heads = ServerMsg::Heads(Vec::new()).to_bytes();
        socket.send(Message::binary(heads)).unwrap();
        seen.sockets.fetch_add(1, Ordering::SeqCst);
        while socket.read().is_ok() {}
        seen.closed.fetch_add(1, Ordering::SeqCst);
        return Ok(());
    }
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut words = first.split(' ');
    let method = match words.next() {
        Some("GET") => Method::Get,
        Some("POST") => Method::Post,
        _ => Method::Delete,
    };
    let path = words.next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let Some((name, value)) = header.trim().split_once(':') else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let upload = method == Method::Post && path.ends_with("/b");
    if upload && seen.hold.load(Ordering::SeqCst) {
        seen.holding.store(true, Ordering::SeqCst);
        while seen.hold.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(20));
        }
    }
    let answer = relay
        .send(Request {
            method,
            path,
            headers,
            body,
        })
        .unwrap();
    let head = format!(
        "HTTP/1.1 {} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        answer.status,
        answer.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&answer.body)?;
    if upload {
        seen.answered.fetch_add(1, Ordering::SeqCst);
    }
    Ok(())
}

/// A computer in a team whose folder is `team` in its vault, and the other computer of its owner.
struct Joined {
    h: Home,
    relay: Arc<Relay>,
    seen: Arc<Seen>,
    second: Computer,
    secrets: tempfile::TempDir,
}

fn joined(notes: &[(&str, &str)]) -> Joined {
    let World {
        relay,
        mut first,
        second,
        ..
    } = World::new();
    let (relay, seen) = (Arc::new(relay), Arc::new(Seen::default()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    first.keys.relay = format!("http://{}", listener.local_addr().unwrap());
    let (served, at) = (Arc::clone(&relay), Arc::clone(&seen));
    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let (relay, seen) = (Arc::clone(&served), Arc::clone(&at));
            // A daemon that has gone leaves a connection half used.
            thread::spawn(move || serve(stream, &relay, &seen));
        }
    });

    let h = Home::new();
    h.init();
    h.share(Some("team"));
    fs::create_dir_all(h.vault.path().join("team")).unwrap();
    for (rel, text) in notes {
        h.put(rel, text);
    }
    let secrets = tempfile::tempdir().unwrap();
    fs::write(secrets.path().join("keys"), &*first.keys.encode().unwrap()).unwrap();
    fs::write(secrets.path().join("ticket"), "a ticket").unwrap();
    let root = fs::canonicalize(h.vault.path()).unwrap();
    let data = h.home.path().join("data");
    let store = Store::open(&data).unwrap();
    let id = store.vault_id(&root).unwrap().expect("recorded");
    let team = VaultFolder {
        vault: &id,
        root: &root,
        path: Path::new("team"),
    };
    State::open(&data.join(files::SYNC))
        .unwrap()
        .set_folder(FOLDER, team)
        .unwrap();
    Joined {
        h,
        relay,
        seen,
        second,
        secrets,
    }
}

impl Joined {
    fn start(&self, env: &[(&str, &str)]) -> Daemon {
        let secrets = [("BRAIN_TEST_SECRETS", self.secrets.path().to_str().unwrap())];
        Daemon::start_with(&self.h, &[&secrets[..], env].concat())
    }

    fn state(&self) -> State {
        State::open(&self.h.home.path().join("data").join(files::SYNC)).unwrap()
    }

    /// The folder's log as the other computer reads it: the texts put, and how many files were
    /// deleted.
    fn arrived(&self) -> (Vec<String>, usize) {
        let team = self.second.pull_log(&self.relay, ORG).unwrap();
        let cursor = Some(team.cursor);
        self.second.state.written(ORG, &[], cursor).unwrap();
        let folder = self.second.pull_log(&self.relay, FOLDER).unwrap();
        let deletes = folder.applied.iter();
        let deletes = deletes.filter(|a| matches!(a.change.act, Act::Delete { .. }));
        (bodies(&folder), deletes.count())
    }

    fn wait_for_note(&self, text: &str, d: &Daemon) {
        until(
            &format!("{text:?} at the other computer"),
            || self.arrived().0.iter().any(|body| body.contains(text)),
            || d.stderr(),
        );
    }

    fn commits(&self) -> usize {
        let folder = format!("/l/{}/entries", FOLDER.hex());
        let sent = self.relay.sent.lock().unwrap();
        sent.iter()
            .filter(|(method, path)| *method == Method::Post && path.ends_with(&folder))
            .count()
    }

    fn count(&self, what: fn(&Seen) -> &AtomicUsize) -> usize {
        what(&self.seen).load(Ordering::SeqCst)
    }
}

#[test]
fn what_stops_sync_is_said_with_the_daemons_other_words() {
    let j = joined(&[]);
    let ticket = j.secrets.path().join("ticket");
    fs::remove_file(&ticket).unwrap();
    let said = |d: &Daemon, what: &str| until(what, || d.stderr().contains(what), || d.stderr());
    let d = j.start(&[]);
    said(&d, "sync did not start: this computer holds no ticket");
    drop(d);
    // The next request is refused, so the first pass has something to say.
    j.relay.next.store(429, Ordering::SeqCst);
    fs::write(&ticket, "a ticket").unwrap();
    // A daemon that runs reads again only a minute after a try that failed.
    let d = j.start(&[]);
    said(&d, "sync: the team: ");
}

/// Nothing marks a save here: the watch is deaf, so only a pass by the clock finds the second
/// note, and it goes out after that pass. The index is asked of each: a note outside the folder
/// chosen to be shared stays.
#[test]
fn a_note_the_index_has_only_now_read_goes_out_with_no_save() {
    let j = joined(&[
        ("team/open/first.md", "first note\n"),
        ("team/closed.md", "kept back\n"),
    ]);
    j.h.share(Some("team/open"));
    let d = j.start(&[
        ("BRAIN_TEST_DEAF_WATCH", "1"),
        ("BRAIN_TEST_BACKSTOP_MS", "1000"),
    ]);
    j.wait_for_note("first note\n", &d);
    j.h.put("team/open/second.md", "second note\n");
    j.wait_for_note("second note\n", &d);
    let texts = j.arrived().0;
    assert!(
        !texts.iter().any(|body| body.contains("kept back")),
        "{texts:?}"
    );
}

#[test]
fn a_delete_goes_out_while_the_index_cannot_be_written() {
    let j = joined(&[
        ("team/kept.md", "kept note\n"),
        ("team/gone.md", "gone note\n"),
    ]);
    let d = j.start(&[("BRAIN_TEST_BACKSTOP_MS", "600000")]);
    j.wait_for_note("kept note\n", &d);
    j.wait_for_note("gone note\n", &d);
    let index = rusqlite::Connection::open(j.h.store_db()).unwrap();
    index.execute_batch("BEGIN IMMEDIATE").unwrap();
    fs::remove_file(j.h.vault.path().join("team/gone.md")).unwrap();
    until("the delete", || j.arrived().1 == 1, || d.stderr());
    index.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn sync_turned_off_by_another_process_ends_the_daemons_threads_before_a_commit() {
    let j = joined(&[("team/a.md", "a note\n")]);
    j.seen.hold.store(true, Ordering::SeqCst);
    let d = j.start(&[]);
    until(
        "the held upload",
        || j.seen.holding.load(Ordering::SeqCst) && j.count(|s| &s.sockets) == 1,
        || d.stderr(),
    );
    // What was committed before the upload, the folder's own first entry among them.
    let committed = j.commits();
    j.state().set_off(true).unwrap();
    until(
        "the socket to close",
        || j.count(|s| &s.closed) == 1,
        || d.stderr(),
    );
    // The daemon's own work goes on beside the threads that are ending.
    let before = d.passes();
    j.h.put("later.md", "later\n");
    d.wait_for_passes(before + 1);
    j.seen.hold.store(false, Ordering::SeqCst);
    until(
        "the upload answered",
        || j.count(|s| &s.answered) == 1,
        || d.stderr(),
    );
    thread::sleep(Duration::from_secs(3));
    assert_eq!(j.commits(), committed, "{}", d.stderr());
    assert_eq!(j.count(|s| &s.sockets), 1, "{}", d.stderr());
}

/// The daemon is held before the new vault's service starts, so the old vault's threads are ended
/// by the service that ends and by nothing that follows it.
#[test]
fn a_daemon_starting_over_on_another_vault_ends_the_threads_of_the_old_one() {
    let j = joined(&[]);
    let gate = j.h.user.path().join("start-gate");
    let waiting = gate.with_extension("waiting");
    let d = j.start(&[("BRAIN_TEST_START_GATE", gate.to_str().unwrap())]);
    until("the socket", || j.count(|s| &s.sockets) == 1, || d.stderr());
    fs::write(&gate, "").unwrap();
    let next = tempfile::tempdir().unwrap();
    j.h.init_at(next.path());
    until("the held start", || waiting.exists(), || d.stderr());
    until(
        "the old socket to close",
        || j.count(|s| &s.closed) == 1,
        || d.stderr(),
    );
    fs::remove_file(&waiting).unwrap();
}

/// The vault of `h` moved to a folder of its own, which the returned guard removes.
fn moved_away(h: &Home) -> (tempfile::TempDir, PathBuf) {
    let next = tempfile::tempdir().unwrap();
    let to = next.path().join("moved");
    fs::rename(h.vault.path(), &to).unwrap();
    (next, to)
}

/// Only macOS follows a vault that is moved while the daemon runs.
#[cfg(target_os = "macos")]
#[test]
fn a_vault_the_daemon_follows_goes_on_syncing() {
    let j = joined(&[("team/first.md", "first note\n")]);
    let d = j.start(&[]);
    j.wait_for_note("first note\n", &d);
    let (_next, moved) = moved_away(&j.h);
    until(
        "the vault followed",
        || d.stderr().contains("brain followed it"),
        || d.stderr(),
    );
    fs::write(moved.join("team/second.md"), "second note\n").unwrap();
    j.wait_for_note("second note\n", &d);
}

/// Moved while no daemon ran, then `brain init` in the new place, as on every system.
#[test]
fn a_vault_moved_by_hand_goes_on_syncing() {
    let j = joined(&[("team/first.md", "first note\n")]);
    let d = j.start(&[]);
    j.wait_for_note("first note\n", &d);
    drop(d);
    let (_next, moved) = moved_away(&j.h);
    // Every `brain` here is run from where the vault was, so an empty folder is left there.
    fs::create_dir(j.h.vault.path()).unwrap();
    j.h.init_at(&moved);
    fs::write(moved.join("team/second.md"), "second note\n").unwrap();
    let d = j.start(&[]);
    j.wait_for_note("second note\n", &d);
}

#[test]
fn another_vault_at_the_old_path_of_a_shared_one_sends_nothing() {
    let j = joined(&[("team/first.md", "first note\n")]);
    let d = j.start(&[]);
    j.wait_for_note("first note\n", &d);
    drop(d);
    let (_next, moved) = moved_away(&j.h);
    // Every `brain` here is run from where the vault was, so an empty folder is left there.
    fs::create_dir(j.h.vault.path()).unwrap();
    j.h.init_at(&moved);
    // The empty folder becomes a vault of its own, with a folder of the shared one's name, which
    // this computer's choice lets be read. `init` takes no folder that holds notes already.
    j.h.init_at(j.h.vault.path());
    j.h.put("team/other.md", "of another vault\n");
    // A pass records the new vault, so the choice lands on it too.
    j.h.run(&["index"]);
    j.h.share(Some("team"));
    let before = j.arrived();
    let d = j.start(&[]);
    until("the socket", || j.count(|s| &s.sockets) == 2, || d.stderr());
    let passes = d.passes();
    j.h.put("team/later.md", "saved later\n");
    d.wait_for_passes(passes + 1);
    // Longer than a saved file is left to settle before a sync pass reads it.
    thread::sleep(Duration::from_secs(5));
    assert_eq!(j.arrived(), before, "{}", d.stderr());
}

#[test]
fn the_next_vaults_threads_start_only_once_the_old_ones_have_ended() {
    let j = joined(&[("team/a.md", "a note\n")]);
    // Recorded before the daemon runs, so that nothing but the old threads keeps its own from
    // starting at once.
    let next = tempfile::tempdir().unwrap();
    j.h.init_at(next.path());
    j.h.run(&["index"]);
    j.h.init_at(j.h.vault.path());
    j.seen.hold.store(true, Ordering::SeqCst);
    let d = j.start(&[]);
    until(
        "the held upload",
        || j.seen.holding.load(Ordering::SeqCst) && j.count(|s| &s.sockets) == 1,
        || d.stderr(),
    );
    j.h.init_at(next.path());
    let over = "starting over on it";
    until(
        "the next vault",
        || d.stderr().contains(over),
        || d.stderr(),
    );
    fs::write(next.path().join("later.md"), "later\n").unwrap();
    until(
        "a pass of the next vault",
        || {
            let said = d.stderr();
            said.split_once(over)
                .is_some_and(|(_, after)| after.contains("\npass "))
        },
        || d.stderr(),
    );
    // Longer than a service that ends waits for a pass of its threads.
    thread::sleep(Duration::from_secs(4));
    assert_eq!(j.count(|s| &s.sockets), 1, "{}", d.stderr());
    j.seen.hold.store(false, Ordering::SeqCst);
    until(
        "the next vault's socket",
        || j.count(|s| &s.sockets) == 2,
        || d.stderr(),
    );
}

#[test]
fn a_mark_that_does_not_name_the_vault_ends_sync_and_says_so_until_it_is_mended() {
    let j = joined(&[("team/first.md", "first note\n")]);
    let d = j.start(&[]);
    j.wait_for_note("first note\n", &d);
    let mark = j.h.vault.path().join(".brain");
    let own = fs::read(&mark).unwrap();
    fs::write(&mark, "not a mark").unwrap();
    until(
        "sync said to be off",
        || d.stderr().contains("sync is off until"),
        || d.stderr(),
    );
    until(
        "the socket to close",
        || j.count(|s| &s.closed) == 1,
        || d.stderr(),
    );
    let before = j.arrived();
    let passes = d.passes();
    j.h.put("team/meanwhile.md", "meanwhile\n");
    d.wait_for_passes(passes + 1);
    // Longer than a saved file is left to settle before a sync pass reads it.
    thread::sleep(Duration::from_secs(5));
    assert_eq!(j.arrived(), before, "{}", d.stderr());

    fs::write(&mark, own).unwrap();
    j.wait_for_note("meanwhile\n", &d);
}

/// Two folders change places by two renames and a third. The first is parked in a Trash, which
/// brain follows no vault into, should the daemon look in between.
#[cfg(unix)]
fn swap(first: &Path, second: &Path, park: &Path) {
    let parked = park.join(".Trash/first");
    fs::create_dir_all(parked.parent().unwrap()).unwrap();
    fs::rename(first, &parked).unwrap();
    fs::rename(second, first).unwrap();
    fs::rename(&parked, second).unwrap();
}

/// Windows renames no folder the daemon watches.
#[cfg(unix)]
#[test]
fn a_vault_swapped_in_while_the_daemon_runs_is_sent_nothing_of() {
    let j = joined(&[("team/first.md", "first note\n")]);
    // A second vault, with a note in a folder of the shared one's name, which this computer's
    // choice lets be read. It is recorded before the choice, which so lands on it too.
    let second = tempfile::tempdir().unwrap();
    j.h.init_at(second.path());
    fs::create_dir(second.path().join("team")).unwrap();
    fs::write(second.path().join("team/other.md"), "of the second vault\n").unwrap();
    j.h.run(&["index"]);
    j.h.share(Some("team"));
    j.h.init_at(j.h.vault.path());
    // Passes by the clock alone, so both kinds of system see the same.
    let d = j.start(&[
        ("BRAIN_TEST_DEAF_WATCH", "1"),
        ("BRAIN_TEST_BACKSTOP_MS", "1000"),
    ]);
    j.wait_for_note("first note\n", &d);
    let before = j.arrived();
    let park = tempfile::tempdir().unwrap();
    swap(j.h.vault.path(), second.path(), park.path());
    // News for a pass of the index, which tells sync of it.
    let passes = d.passes();
    j.h.put("team/later.md", "saved later\n");
    d.wait_for_passes(passes + 1);
    // Longer than a saved file is left to settle before a sync pass reads it.
    thread::sleep(Duration::from_secs(8));
    assert_eq!(j.arrived(), before, "{}", d.stderr());

    swap(j.h.vault.path(), second.path(), park.path());
    j.h.put("team/second.md", "second note\n");
    j.wait_for_note("second note\n", &d);
    let (texts, deletes) = j.arrived();
    let of_the_second = |text: &String| text.contains("second vault") || text.contains("later");
    assert!(!texts.iter().any(of_the_second), "{texts:?}");
    assert_eq!(deletes, 0, "{}", d.stderr());
}
