//! Team sync as the `brain` binary runs it, built only with the `team-sync` feature.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain_sync::State;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::Home;
use super::mcp::Mcp;

/// A set up home and the `sync.db` a computer in a team has.
fn in_a_team() -> (Home, PathBuf) {
    let h = Home::new();
    h.init();
    let db = h.home.path().join("data").join(brain_index::files::SYNC);
    // A mark is kept only for a note sync could carry.
    let shared = h.vault.path().join("plans");
    fs::create_dir_all(&shared).unwrap();
    State::open(&db)
        .unwrap()
        .set_folder(brain_wire::Id([9; 16]), &shared)
        .unwrap();
    (h, db)
}

fn hook(h: &Home, path: &Path) {
    let payload = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    });
    h.brain()
        .args(["hook", "post-write"])
        .write_stdin(payload.to_string())
        .assert()
        .success();
}

fn marked(db: &Path, rel: &str, bytes: &[u8]) -> bool {
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    State::open(db).unwrap().is_agent_write(rel, hash).unwrap()
}

#[test]
fn a_write_the_hook_saw_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    assert!(!marked(&db, "plans/a.md", b"one\n"));
    hook(&h, &h.vault.path().join("plans/a.md"));
    assert!(marked(&db, "plans/a.md", b"one\n"));
    assert!(!marked(&db, "plans/a.md", b"edited by hand\n"));
}

#[test]
fn a_capture_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    let out = h
        .brain()
        .args(["add", "the plan is agreed"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    // The command prints where it put the note.
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let note = h.vault.path().join(&rel);
    assert!(marked(&db, &rel, &fs::read(&note).unwrap()));
}

#[test]
fn a_computer_in_no_team_gets_no_sync_db_from_a_write() {
    let h = Home::new();
    h.init();
    h.put("a.md", "one\n");
    hook(&h, &h.vault.path().join("a.md"));
    h.brain().args(["add", "kept"]).assert().success();
    assert!(
        !h.home
            .path()
            .join("data")
            .join(brain_index::files::SYNC)
            .exists()
    );
}

#[test]
fn a_save_during_a_first_sync_is_not_held_by_the_mark() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    let busy = rusqlite::Connection::open(&db).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    hook(&h, &h.vault.path().join("plans/a.md"));
    // Well under the five seconds a write otherwise waits for a database.
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    busy.execute_batch("ROLLBACK").unwrap();
    assert!(!marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_write_an_antigravity_hook_saw_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    let path = h.vault.path().join("plans/a.md");
    let payload = json!({"conversationId": "c1", "error": "",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    h.brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(payload.to_string())
        .assert()
        .success();
    assert!(marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_capture_and_a_correction_over_mcp_are_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let mut server = Mcp::start_with(&h, &[]);
    // The reply names the note it wrote as `path="..."`.
    let mut saved = |tool: &str, args| {
        let (text, err) = server.text(tool, args);
        assert!(!err, "{text}");
        text.split("path=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    };
    let first = saved("capture", json!({"text": "the plan is agreed"}));
    assert!(marked(
        &db,
        &first,
        &fs::read(h.vault.path().join(&first)).unwrap()
    ));
    let second = saved(
        "correct",
        json!({"target": "plans/plan.md", "correction": "tuesday"}),
    );
    assert!(marked(
        &db,
        &second,
        &fs::read(h.vault.path().join(&second)).unwrap()
    ));
}

#[test]
fn a_correction_at_a_terminal_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let out = h
        .brain()
        .args(["correct", "plans/plan.md", "tuesday"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let note = fs::read(h.vault.path().join(&rel)).unwrap();
    assert!(marked(&db, &rel, &note));
}

#[test]
fn a_confirm_at_a_terminal_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\nowner: riley\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let out = h
        .brain()
        .args(["confirm", "plans/plan.md"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let note = fs::read(h.vault.path().join("plans/plan.md")).unwrap();
    assert!(String::from_utf8_lossy(&note).contains("confirmed: "));
    assert!(marked(&db, "plans/plan.md", &note));
}

#[test]
fn a_note_outside_every_synced_folder_is_not_written_down() {
    let (h, db) = in_a_team();
    h.put("private/a.md", "one\n");
    hook(&h, &h.vault.path().join("private/a.md"));
    assert!(!marked(&db, "private/a.md", b"one\n"));
}

#[test]
fn an_edit_is_marked_and_a_failed_antigravity_write_is_not() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "two\n");
    let path = h.vault.path().join("plans/a.md");
    let failed = json!({"conversationId": "c1", "error": "denied",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    h.brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(failed.to_string())
        .assert()
        .success();
    assert!(!marked(&db, "plans/a.md", b"two\n"));
    let edit = json!({"tool_name": "Edit", "tool_input": {"file_path": path},
        "tool_response": {"originalFile": "one", "structuredPatch": []}});
    h.brain()
        .args(["hook", "post-write"])
        .write_stdin(edit.to_string())
        .assert()
        .success();
    assert!(marked(&db, "plans/a.md", b"two\n"));
}

#[test]
fn what_the_hook_says_still_comes_with_a_mark_to_keep() {
    let (h, db) = in_a_team();
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{text}\n[guards]\ndashes = true\n")).unwrap();
    let body = "one \u{2014} two\n";
    h.put("plans/a.md", body);
    let path = h.vault.path().join("plans/a.md");
    let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path},
        "tool_response": {"type": "create", "originalFile": null, "structuredPatch": []}});
    let out = h
        .brain()
        .args(["hook", "post-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("The save went through"),
        "{out:?}"
    );
    assert!(marked(&db, "plans/a.md", body.as_bytes()));
}

#[test]
fn a_capture_kept_into_a_synced_folder_stays_an_agents() {
    let (h, db) = in_a_team();
    let kept = h.vault.path().join("3-permanent");
    fs::create_dir_all(&kept).unwrap();
    State::open(&db)
        .unwrap()
        .set_folder(brain_wire::Id([8; 16]), &kept)
        .unwrap();
    let out = h.brain().args(["add", "kept for all"]).output().unwrap();
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let name = rel.rsplit('/').next().unwrap();
    let bytes = fs::read(h.vault.path().join(&rel)).unwrap();
    h.brain()
        .args(["inbox", "keep", &rel, "--to", "permanent"])
        .assert()
        .success();
    assert!(marked(&db, &format!("3-permanent/{name}"), &bytes));
    assert!(!marked(&db, &rel, &bytes));
}

#[test]
fn a_confirmed_note_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let mut server = Mcp::start_with(&h, &[]);
    let (text, err) = server.text("confirm", json!({"target": "plans/plan.md"}));
    assert!(!err, "{text}");
    let now = fs::read(h.vault.path().join("plans/plan.md")).unwrap();
    assert!(marked(&db, "plans/plan.md", &now));
}

// Only a disk that folds case answers to the other spelling.
#[cfg(target_os = "macos")]
#[test]
fn a_path_spelled_in_another_case_is_marked_as_the_disk_spells_it() {
    let (h, db) = in_a_team();
    h.put("plans/Agreed.md", "one\n");
    hook(&h, &h.vault.path().join("plans/agreed.md"));
    assert!(marked(&db, "plans/Agreed.md", b"one\n"));
}

/// The team sync actions and their windows, as the binary runs them: a window stand-in that the
/// test answers in Rust, a secret store in a folder (a debug build's `BRAIN_TEST_SECRETS`), and a
/// relay on loopback that is either the in process relay of `sync_log` or a listener that counts.
#[cfg(unix)]
mod actions {
    use brain_platform::fs::Lock;
    use std::fs;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Child;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use brain_seal::codes::RecoveryCode;
    use brain_seal::{DeviceSeed, Proposable, Role, TeamOp};
    use brain_sync::{Keys, State, Transport, pull};
    use brain_wire::{AccessState, Head, Id, Method, Request, Right, ServerMsg, Ticket, Wire};
    use ed25519_dalek::SigningKey;
    use serde_json::json;
    use tungstenite::Message;

    use super::super::Home;
    use super::super::mcp::Mcp;
    use crate::sync_log::{Computer, ORG, Relay, World, get};
    use crate::sync_team::{BEA, by_hand, team3};

    /// A relay address whose listener counts the connections made to it and answers none.
    struct Counted {
        addr: String,
        hits: Arc<AtomicUsize>,
    }

    fn counted() -> Counted {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = hits.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                seen.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        Counted { addr, hits }
    }

    /// The in process relay behind a loopback HTTP/1.1 listener, one request a connection.
    struct Served {
        addr: String,
        relay: Arc<Relay>,
    }

    fn served() -> Served {
        serving(Relay::default())
    }

    fn serving(relay: Relay) -> Served {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let relay = Arc::new(relay);
        let held = relay.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let relay = held.clone();
                thread::spawn(move || match asks_socket(&stream) {
                    true => push_heads(&relay, stream),
                    false => answer_http(&relay, stream),
                });
            }
        });
        Served { addr, relay }
    }

    fn asks_socket(stream: &TcpStream) -> bool {
        let mut first = [0; 200];
        loop {
            let n = stream.peek(&mut first).unwrap_or(0);
            let line = &first[..n];
            if n == 0 || n == first.len() || line.contains(&b'\n') {
                return String::from_utf8_lossy(line)
                    .split("\r\n")
                    .next()
                    .is_some_and(|l| l.contains("/socket "));
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The relay's socket as far as these tests need it: a challenge whose answer is not checked,
    /// then every log's head after each commit. The heads say nothing but which log it is.
    fn push_heads(relay: &Relay, stream: TcpStream) {
        let Ok(mut socket) = tungstenite::accept(stream) else {
            return;
        };
        let challenge = ServerMsg::Challenge([7; 32]).to_bytes();
        if socket.send(Message::binary(challenge)).is_err() || socket.read().is_err() {
            return;
        }
        let mut told = None;
        loop {
            let commits = commits(relay);
            if told != Some(commits) {
                told = Some(commits);
                let logs = relay.logs.lock().unwrap();
                let heads = logs.keys().map(|log| (*log, Head::default())).collect();
                drop(logs);
                let message = Message::binary(ServerMsg::Heads(heads).to_bytes());
                if socket.send(message).is_err() {
                    return;
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn commits(relay: &Relay) -> usize {
        let sent = relay.sent.lock().unwrap();
        sent.iter()
            .filter(|(method, path)| *method == Method::Post && path.ends_with("/entries"))
            .count()
    }

    fn answer_http(relay: &Relay, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = match parts.next() {
            Some("GET") => Method::Get,
            Some("POST") => Method::Post,
            Some("DELETE") => Method::Delete,
            _ => return,
        };
        let path = parts.next().unwrap_or("/").to_string();
        let (mut headers, mut length) = (Vec::new(), 0);
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_string());
            if name == "content-length" {
                length = value.parse().unwrap();
            }
            headers.push((name, value));
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut out = stream;
        let reply = relay
            .send(Request {
                method,
                path,
                headers,
                body,
            })
            .unwrap();
        let head = format!(
            "HTTP/1.1 {} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            reply.status,
            reply.body.len()
        );
        let _ = out.write_all(head.as_bytes());
        let _ = out.write_all(&reply.body);
    }

    /// A ticket for the relay's organisation, ending in a year.
    fn ticket() -> String {
        let year = super::super::sync_log::now_ms() + 365 * 24 * 3600 * 1000;
        Ticket {
            org: ORG,
            not_after_ms: year,
        }
        .sign(&SigningKey::from_bytes(&[3; 32]))
    }

    /// An invite to the relay's organisation, as one string: `brain1-`, then the relay address,
    /// the organisation, the inviter and the genesis hash in hex, then the ticket.
    fn invite(relay: &str) -> String {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        format!(
            "brain1-{}-{}-{}-{}-{}",
            hex(relay.as_bytes()),
            hex(&ORG.0),
            hex(&[2; 32]),
            hex(&[1; 32]),
            ticket()
        )
    }

    /// One window the binary opened: its kind and text.
    #[derive(Debug)]
    struct Asked {
        kind: String,
        text: String,
        /// What a `copy` window offers to carry to another computer.
        value: String,
    }

    /// The window stand-in: each window's words land in `asked.N`, and it waits for `answer.N`,
    /// whose first line is `no` for a no and otherwise the answer.
    struct Windows {
        dir: PathBuf,
        program: PathBuf,
        next: usize,
    }

    impl Windows {
        fn new(h: &Home) -> Windows {
            let dir = h.user.path().join("windows");
            fs::create_dir_all(&dir).unwrap();
            let program = h.user.path().join("window");
            let d = dir.display();
            let script = format!(
                "#!/bin/sh\nd='{d}'\nn=$(ls \"$d\" | grep -c '^asked\\.')\n\
                 {{ echo \"$1\"; cat; }} > \"$d/asking.$n\"\nmv \"$d/asking.$n\" \"$d/asked.$n\"\n\
                 until [ -e \"$d/answer.$n\" ] || [ ! -d \"$d\" ]; do sleep 0.05; done\n\
                 a=$(cat \"$d/answer.$n\")\n[ \"$a\" = no ] && exit 1\nprintf '%s\\n' \"$a\"\nexit 0\n"
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Windows {
                dir,
                program,
                next: 0,
            }
        }

        /// The next window, once it opens, or `None` when `child` ends first.
        fn next(&mut self, child: &mut Child) -> Option<Asked> {
            let path = self.dir.join(format!("asked.{}", self.next));
            let began = Instant::now();
            while !path.exists() {
                if child.try_wait().unwrap().is_some() && !path.exists() {
                    return None;
                }
                assert!(
                    began.elapsed() < Duration::from_secs(60),
                    "no window opened"
                );
                thread::sleep(Duration::from_millis(20));
            }
            let words = fs::read_to_string(&path).unwrap();
            let (kind, rest) = words.split_once('\n').unwrap();
            let mut parts = rest.split('\u{1f}');
            let _title = parts.next();
            let text = parts.next().unwrap_or_default().to_string();
            let _label = parts.next();
            let value = parts.next().unwrap_or_default().to_string();
            Some(Asked {
                kind: kind.to_string(),
                text,
                value,
            })
        }

        fn answer(&mut self, said: &str) {
            fs::write(self.dir.join(format!("answer.{}", self.next)), said).unwrap();
            self.next += 1;
        }
    }

    /// A computer of the tests: a home, its windows and its secrets folder.
    struct Box_ {
        h: Home,
        windows: Windows,
        secrets: PathBuf,
    }

    fn computer() -> Box_ {
        let h = Home::new();
        h.init();
        let windows = Windows::new(&h);
        let secrets = h.user.path().join("secrets");
        fs::create_dir_all(&secrets).unwrap();
        Box_ {
            h,
            windows,
            secrets,
        }
    }

    impl Box_ {
        fn sync(&self, args: &[&str]) -> std::process::Command {
            let mut c = self.h.command();
            c.arg("sync")
                .args(args)
                .env("BRAIN_TEST_DIALOG", &self.windows.program)
                .env("BRAIN_TEST_SECRETS", &self.secrets);
            c
        }

        fn run(&self, args: &[&str]) -> std::process::Output {
            self.sync(args).output().unwrap()
        }

        /// `brain sync answer`, running while the test answers its windows.
        fn answering(&self) -> Child {
            self.sync(&["answer"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        }

        /// Keys as a computer in a team holds them, reaching `relay`.
        fn in_team(&self, relay: &str) {
            let keys = Keys {
                seed: DeviceSeed::from_bytes(&[5; 32]),
                org: ORG,
                genesis: [1; 32],
                inviter: [2; 32],
                machine: [0; 32],
                relay: relay.to_string(),
            };
            fs::write(self.secrets.join("keys"), &*keys.encode().unwrap()).unwrap();
            fs::write(self.secrets.join("ticket"), ticket()).unwrap();
            State::open(&self.db()).unwrap();
        }

        fn db(&self) -> PathBuf {
            self.h
                .home
                .path()
                .join("data")
                .join(brain_index::files::SYNC)
        }

        fn every_file(&self) -> Vec<(PathBuf, Vec<u8>)> {
            let mut out = Vec::new();
            for root in [self.h.home.path(), self.h.vault.path()] {
                walk(root, &mut out);
            }
            out
        }
    }

    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if let Ok(bytes) = fs::read(&path) {
                out.push((path, bytes));
            }
        }
    }

    fn ok(out: &std::process::Output) -> String {
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn finished(child: Child) -> std::process::Output {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        out
    }

    /// Answers the windows of the waiting requests with `said`, until none waits. With a daemon
    /// running it may be the one that asks, and `sync answer` is then refused. Gives the words of
    /// each window.
    fn settled(b: &mut Box_, said: &str) -> Vec<String> {
        let mut shown = Vec::new();
        let queue = b.h.home.path().join("data/requests/sync");
        let mut child = b.answering();
        let began = Instant::now();
        loop {
            let running = child.try_wait().unwrap().is_none();
            if let Some(asked) = b.windows.next(&mut child) {
                shown.push(asked.text);
                b.windows.answer(said);
                continue;
            }
            let queued = fs::read_dir(&queue).map_or(0, Iterator::count);
            if queued == 0 && !running {
                return shown;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "never settled");
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Answers every window of `child` with what `said` makes of it, until it ends.
    fn answered(b: &mut Box_, mut child: Child, mut said: impl FnMut(&Asked) -> String) {
        while let Some(asked) = b.windows.next(&mut child) {
            let answer = said(&asked);
            b.windows.answer(&answer);
        }
        finished(child);
    }

    /// The code a window shows, on a line of its own after its first words.
    fn code_in(asked: &Asked) -> String {
        asked.text.split("\n\n").nth(1).unwrap().to_string()
    }

    /// A daemon of one computer, killed when dropped.
    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn daemon(b: &Box_) -> Running {
        let log = fs::File::create(b.h.user.path().join("daemon.log")).unwrap();
        let child =
            b.h.command()
                .arg("daemon")
                .env("BRAIN_TEST_DIALOG", &b.windows.program)
                .env("BRAIN_TEST_SECRETS", &b.secrets)
                .stdout(std::process::Stdio::null())
                .stderr(log)
                .spawn()
                .unwrap();
        Running(child)
    }

    fn arrives(b: &Box_, path: &Path, body: &str) {
        let began = Instant::now();
        while fs::read_to_string(path).ok().as_deref() != Some(body) {
            let log = b.h.user.path().join("daemon.log");
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "{path:?} never held {body:?}: {}",
                fs::read_to_string(log).unwrap_or_default()
            );
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits for the `n`th join request to reach the relay, which the approver is asked after.
    fn asked_to_join(relay: &Relay, n: usize) {
        let began = Instant::now();
        let joins = || {
            let sent = relay.sent.lock().unwrap();
            sent.iter()
                .filter(|(method, path)| *method == Method::Post && path.ends_with("/join"))
                .count()
        };
        while joins() < n {
            assert!(began.elapsed() < Duration::from_secs(60), "no join request");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn two_homes_share_a_folder_end_to_end() {
        let relay = served();
        let (mut a, mut b) = (computer(), computer());
        let plans = a.h.vault.path().join("plans");
        fs::create_dir_all(&plans).unwrap();
        fs::write(plans.join("first.md"), "one\n").unwrap();

        ok(&a.run(&["create"]));
        let child = a.answering();
        let mut kit = Vec::new();
        answered(&mut a, child, |asked| match asked.kind.as_str() {
            "type" if asked.text.contains("relay") => relay.addr.clone(),
            "type" if asked.text.contains("ticket") => ticket(),
            "confirm" => "Create".into(),
            "show" => {
                kit = kit_groups(&asked.text);
                "Done".into()
            }
            _ => {
                let wanted = groups_asked(&asked.text);
                wanted
                    .iter()
                    .map(|n| kit[n - 1].clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        });

        ok(&a.run(&["invite"]));
        let child = a.answering();
        let mut invite = String::new();
        answered(&mut a, child, |asked| {
            let found = (asked.kind == "copy").then_some(&asked.value);
            match found {
                Some(found) => {
                    invite = found.clone();
                    "Done".into()
                }
                None => "Make".into(),
            }
        });

        // An approve cancelled at its code window ends the request: the joiner, continuing with
        // the right code, is told rather than left to wait.
        ok(&b.run(&["join"]));
        ok(&a.run(&["approve"]));
        let mut joiner = b.answering();
        b.windows.next(&mut joiner).unwrap();
        b.windows.answer(&invite);
        b.windows.next(&mut joiner).unwrap();
        b.windows.answer("Join");
        asked_to_join(&relay.relay, 1);
        let mut approver = a.answering();
        a.windows.next(&mut approver).unwrap();
        a.windows.answer("Dana");
        a.windows.next(&mut approver).unwrap();
        a.windows.answer("Add");
        let finish = a.windows.next(&mut approver).unwrap();
        b.windows.next(&mut joiner).unwrap();
        a.windows.answer("no");
        finished(approver);
        b.windows.answer(&code_in(&finish));
        finished(joiner);
        assert!(ok(&b.run(&["status"])).contains("refused"));

        // Both sit at their windows at once: each types the code the other shows.
        ok(&b.run(&["join"]));
        ok(&a.run(&["approve"]));
        let mut joiner = b.answering();
        let asked = b.windows.next(&mut joiner).unwrap();
        assert_eq!(asked.kind, "type", "{asked:?}");
        b.windows.answer(&invite);
        b.windows.next(&mut joiner).unwrap();
        b.windows.answer("Join");
        asked_to_join(&relay.relay, 2);
        let mut approver = a.answering();
        a.windows.next(&mut approver).unwrap();
        a.windows.answer("Dana");
        // The computer is named before anything adds it.
        let add = a.windows.next(&mut approver).unwrap();
        assert_eq!(add.kind, "confirm", "{add:?}");
        assert!(add.text.contains("calls itself \""), "{add:?}");
        assert!(!add.text.contains("calls itself \"\""), "{add:?}");
        let before = commits(&relay.relay);
        a.windows.answer("Add");
        let finish = a.windows.next(&mut approver).unwrap();
        let approve = b.windows.next(&mut joiner).unwrap();
        assert_eq!(commits(&relay.relay), before, "added before the code");
        // A mistyped code is asked for again, and the joiner may continue before the owner.
        b.windows.answer("0000-0000");
        let again = b.windows.next(&mut joiner).unwrap();
        assert!(again.text.contains("not the code"), "{again:?}");
        b.windows.answer(&code_in(&finish));
        thread::sleep(Duration::from_secs(1));
        a.windows.answer(&code_in(&approve));
        finished(joiner);
        finished(approver);

        ok(&a.run(&["share", "plans", "--with", "Dana"]));
        let child = a.answering();
        answered(&mut a, child, |_| "Share".into());
        let theirs = b.h.vault.path().join("plans");
        let one = daemon(&a);
        let two = daemon(&b);
        // The folder is offered once the second daemon has heard of its log.
        let mut shown = Vec::new();
        let began = Instant::now();
        while !theirs.exists() {
            assert!(began.elapsed() < Duration::from_secs(60), "never offered");
            thread::sleep(Duration::from_secs(1));
            ok(&b.run(&["accept"]));
            shown.extend(settled(&mut b, "Accept"));
        }
        // The yes is kept as a yes to the deletion, so the window must have said it.
        let state = State::open(&b.db()).unwrap();
        let (log, _) = state.folders().unwrap().remove(0);
        assert!(state.consent(log).unwrap().is_some());
        let words = "If this computer is later removed from the team or from this folder, brain \
                     deletes the copies it received here that have not been changed since. Every \
                     other file is left. Pressing Accept agrees to that.";
        assert!(shown.iter().any(|text| text.contains(words)), "{shown:?}");
        arrives(&b, &theirs.join("first.md"), "one\n");

        fs::write(plans.join("first.md"), "two\n").unwrap();
        arrives(&b, &theirs.join("first.md"), "two\n");
        fs::write(theirs.join("first.md"), "three\n").unwrap();
        arrives(&a, &plans.join("first.md"), "three\n");

        // A folder of one note set aside sends no delete: it comes back, and stays with the other.
        ok(&b.run(&["reset", "plans"]));
        settled(&mut b, "Set aside");
        assert_eq!(State::open(&b.db()).unwrap().resets().unwrap(), 1);
        arrives(&b, &theirs.join("first.md"), "three\n");
        fs::write(plans.join("second.md"), "more\n").unwrap();
        arrives(&b, &theirs.join("second.md"), "more\n");
        assert_eq!(
            fs::read_to_string(plans.join("first.md")).unwrap(),
            "three\n"
        );
        // No reply holds what only a window showed.
        for home in [&a, &b] {
            let said = ok(&home.run(&["status"]));
            assert!(!said.contains(&invite), "{said}");
            assert!(!said.contains(&code_in(&finish)), "{said}");
            assert!(!said.contains(&code_in(&approve)), "{said}");
        }
        drop((one, two));
    }

    #[test]
    fn a_second_serve_asks_nothing_while_one_is_asking() {
        let b = computer();
        ok(&b.run(&["leave"]));
        b.in_team(&counted().addr);
        let _held = Lock::acquire(&b.h.home.path().join("data/requests/sync.lock")).unwrap();
        let out = b.answering().wait_with_output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert_eq!(fs::read_dir(&b.windows.dir).unwrap().count(), 0);
        assert!(ok(&b.run(&["status"])).contains("leave"));
    }

    #[test]
    fn a_request_over_a_day_old_is_dropped_unasked() {
        let b = computer();
        b.in_team(&counted().addr);
        let queue = b.h.home.path().join("data/requests/sync");
        fs::create_dir_all(&queue).unwrap();
        let old = queue.join(format!("{:020}-leave.json", 1));
        fs::write(&old, r#"{"kind":"leave"}"#).unwrap();
        finished(b.answering());
        assert_eq!(fs::read_dir(&b.windows.dir).unwrap().count(), 0);
        assert!(!old.exists());
        assert!(ok(&b.run(&["status"])).contains("over a day"));
        assert!(b.secrets.join("keys").exists());
    }

    #[test]
    fn a_refused_team_leaves_no_keys_and_one_that_may_stand_keeps_them() {
        for (status, kept) in [(403, false), (503, true)] {
            create_answered(status, kept);
        }
    }

    /// Creates a team at a relay that answers the commit with `status`.
    fn create_answered(status: u16, kept: bool) {
        let relay = served();
        relay.relay.next.store(status, Ordering::SeqCst);
        let mut b = computer();
        ok(&b.run(&["create"]));
        let mut child = b.answering();
        let mut kit = Vec::new();
        while let Some(asked) = b.windows.next(&mut child) {
            let said = match asked.kind.as_str() {
                "type" if asked.text.contains("relay") => relay.addr.clone(),
                "type" if asked.text.contains("ticket") => ticket(),
                "confirm" => "Create".into(),
                "show" => {
                    kit = kit_groups(&asked.text);
                    "Done".into()
                }
                _ => {
                    let wanted = groups_asked(&asked.text);
                    wanted
                        .iter()
                        .map(|n| kit[n - 1].clone())
                        .collect::<Vec<_>>()
                        .join(" ")
                }
            };
            b.windows.answer(&said);
        }
        finished(child);
        assert!(!relay.relay.sent.lock().unwrap().is_empty());
        assert_eq!(b.db().exists(), kept, "{status}");
        assert_eq!(b.secrets.join("keys").exists(), kept, "{status}");
    }

    #[test]
    fn no_request_is_sent_before_the_yes() {
        let relay = counted();
        // Each action as it is asked for, after which every window is refused.
        let actions: &[&[&str]] = &[
            &["create"],
            &["invite"],
            &["join"],
            &["approve"],
            &["share", "plans", "--with", "Dana"],
            &["accept"],
            &["ticket"],
            &["reset", "plans"],
            &["leave"],
        ];
        for action in actions {
            let mut b = computer();
            fs::create_dir_all(b.h.vault.path().join("plans")).unwrap();
            if action[0] != "create" && action[0] != "join" {
                b.in_team(&relay.addr);
            }
            if action[0] == "reset" {
                State::open(&b.db())
                    .unwrap()
                    .set_folder(brain_wire::Id([4; 16]), &b.h.vault.path().join("plans"))
                    .unwrap();
            }
            let said = ok(&b.run(action));
            assert!(said.contains("nothing is sent"), "{action:?}: {said}");
            let mut child = b.answering();
            let mut windows = 0;
            while let Some(asked) = b.windows.next(&mut child) {
                windows += 1;
                // Create and join first take what is typed, then ask the yes that names it.
                let said = match (action[0], asked.kind.as_str()) {
                    ("create", "type") if asked.text.contains("relay") => relay.addr.clone(),
                    ("create", "type") => ticket(),
                    ("join", "type") => invite(&relay.addr),
                    _ => "no".to_string(),
                };
                b.windows.answer(&said);
            }
            let _ = child.wait_with_output().unwrap();
            assert_eq!(relay.hits.load(Ordering::SeqCst), 0, "{action:?} sent");
            if action[0] != "accept" {
                assert!(windows > 0, "{action:?} opened no window");
            }
        }
    }

    #[test]
    fn an_action_names_no_code_and_waits_for_the_window() {
        let b = computer();
        let said = ok(&b.run(&["create"]));
        assert!(said.contains("nothing is sent"), "{said}");
        let status = ok(&b.run(&["status"]));
        assert!(status.contains("create"), "{status}");
    }

    #[test]
    fn a_folder_name_with_a_parent_step_or_named_private_is_refused() {
        let b = computer();
        b.in_team(&counted().addr);
        for bad in ["../outside", "private", "inbox", "a/b"] {
            let out = b.run(&["share", bad, "--with", "Dana"]);
            assert!(!out.status.success(), "{bad}: {out:?}");
        }
    }

    #[test]
    fn a_nested_or_overlapping_folder_is_refused() {
        let b = computer();
        b.in_team(&counted().addr);
        let vault = b.h.vault.path();
        for rel in ["plans", "plans/inner", "outer/plans2"] {
            fs::create_dir_all(vault.join(rel)).unwrap();
        }
        let state = State::open(&b.db()).unwrap();
        state
            .set_folder(brain_wire::Id([4; 16]), &vault.join("plans"))
            .unwrap();
        state
            .set_folder(brain_wire::Id([5; 16]), &vault.join("outer/plans2"))
            .unwrap();
        // One inside, one around, the same one.
        for folder in ["plans/inner", "outer", "plans"] {
            let out = b.run(&["share", folder, "--with", "Dana"]);
            assert!(!out.status.success(), "{folder}: {out:?}");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(said.contains("synced folder"), "{folder}: {said}");
        }
    }

    #[test]
    fn turning_sync_off_keeps_every_file() {
        let mut b = computer();
        b.in_team(&counted().addr);
        let vault = b.h.vault.path().to_path_buf();
        fs::create_dir_all(vault.join("plans")).unwrap();
        fs::write(vault.join("plans/a.md"), "one\n").unwrap();
        State::open(&b.db())
            .unwrap()
            .set_folder(brain_wire::Id([4; 16]), &vault.join("plans"))
            .unwrap();
        let before = b.every_file();
        ok(&b.run(&["off"]));
        assert!(State::open(&b.db()).unwrap().is_off().unwrap());
        let notes: Vec<_> = before
            .iter()
            .filter(|(p, _)| p.starts_with(&vault))
            .collect();
        for (path, bytes) in notes {
            assert_eq!(&fs::read(path).unwrap(), bytes, "{path:?}");
        }
        assert!(ok(&b.run(&["status"])).contains("off"));
        // Turning it on again sends, so it waits for a yes.
        ok(&b.run(&["on"]));
        assert!(State::open(&b.db()).unwrap().is_off().unwrap());
        let child = b.answering();
        answered(&mut b, child, |_| "Turn on".into());
        assert!(!State::open(&b.db()).unwrap().is_off().unwrap());
    }

    #[test]
    fn off_and_status_on_a_computer_in_no_team_make_no_sync_db() {
        let b = computer();
        let said = ok(&b.run(&["status"]));
        assert!(said.contains("no team"), "{said}");
        assert!(!b.run(&["off"]).status.success());
        assert!(!b.db().exists());
    }

    // macOS always has a window to open; Linux has none once no desktop is named.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_waiting_request_is_refused_without_a_window_or_a_terminal() {
        let b = computer();
        ok(&b.run(&["leave"]));
        // No window stand-in and no terminal: the request stays for a later answer.
        let out =
            b.h.command()
                .args(["sync", "answer"])
                .env("BRAIN_TEST_SECRETS", &b.secrets)
                // No desktop for zenity to open on.
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .output()
                .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(ok(&b.run(&["status"])).contains("leave"));
    }

    #[test]
    fn an_expired_ticket_is_replaced_from_a_window() {
        let mut b = computer();
        let relay = counted();
        b.in_team(&relay.addr);
        fs::write(b.secrets.join("ticket"), "expired.ticket").unwrap();
        ok(&b.run(&["ticket"]));
        let mut child = b.answering();
        let asked = b.windows.next(&mut child).unwrap();
        assert_eq!(asked.kind, "type", "{asked:?}");
        let new = ticket();
        b.windows.answer(&new);
        let out = finished(child);
        assert_eq!(fs::read_to_string(b.secrets.join("ticket")).unwrap(), new);
        // The ticket is in no reply, no status and no request left behind.
        assert!(!String::from_utf8_lossy(&out.stdout).contains(&new));
        assert!(!ok(&b.run(&["status"])).contains(&new));
        assert_eq!(relay.hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_ticket_for_another_team_is_refused() {
        let mut b = computer();
        b.in_team(&counted().addr);
        let before = fs::read_to_string(b.secrets.join("ticket")).unwrap();
        ok(&b.run(&["ticket"]));
        let mut child = b.answering();
        b.windows.next(&mut child).unwrap();
        let other = Ticket {
            org: brain_wire::Id([1; 16]),
            not_after_ms: u64::MAX,
        }
        .sign(&SigningKey::from_bytes(&[3; 32]));
        b.windows.answer(&other);
        let _ = child.wait_with_output().unwrap();
        assert_eq!(
            fs::read_to_string(b.secrets.join("ticket")).unwrap(),
            before
        );
        assert!(ok(&b.run(&["status"])).contains("another team"));
    }

    #[test]
    fn leaving_forgets_the_keys_keeps_the_files_and_allows_a_new_join() {
        let mut b = computer();
        b.in_team(&counted().addr);
        let vault = b.h.vault.path();
        fs::create_dir_all(vault.join("plans")).unwrap();
        fs::write(vault.join("plans/a.md"), "one\n").unwrap();
        State::open(&b.db())
            .unwrap()
            .set_folder(brain_wire::Id([4; 16]), &vault.join("plans"))
            .unwrap();
        ok(&b.run(&["leave"]));
        let mut child = b.answering();
        let asked = b.windows.next(&mut child).unwrap();
        assert_eq!(asked.kind, "confirm");
        assert!(asked.text.contains("keeps every file"), "{asked:?}");
        b.windows.answer("Leave");
        finished(child);
        assert!(!b.secrets.join("keys").exists());
        assert!(!b.secrets.join("ticket").exists());
        assert_eq!(
            fs::read_to_string(vault.join("plans/a.md")).unwrap(),
            "one\n"
        );
        // `sync.db` is set aside, so no folder mapping outlives the team.
        assert!(!b.db().exists());
        let data = b.h.home.path().join("data");
        assert!(
            fs::read_dir(&data)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("sync.db.left-")),
        );
        assert!(ok(&b.run(&["status"])).contains("no team"));
        // A new join can be asked for.
        ok(&b.run(&["join"]));
    }

    #[test]
    fn nothing_opens_a_window_unasked() {
        let b = computer();
        b.in_team(&counted().addr);
        // With no request waiting, answering opens no window.
        let out = b.run(&["answer"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_dir(&b.windows.dir).unwrap().count(), 0);
    }

    #[test]
    fn no_tool_reply_holds_a_code_or_the_kit() {
        let mut b = computer();
        let relay = counted();
        b.in_team(&relay.addr);
        let mut server = Mcp::start_with(
            &b.h,
            &[
                ("BRAIN_TEST_DIALOG", b.windows.program.to_str().unwrap()),
                ("BRAIN_TEST_SECRETS", b.secrets.to_str().unwrap()),
            ],
        );
        let (text, err) = server.text("team_sync", json!({"action": "invite"}));
        assert!(!err, "{text}");
        let mut child = b.answering();
        let asked = b.windows.next(&mut child).unwrap();
        assert_eq!(asked.kind, "confirm");
        b.windows.answer("Make");
        let shown = b.windows.next(&mut child).unwrap();
        assert_eq!(shown.kind, "copy", "an invite can be copied: {shown:?}");
        let invite = shown.value;
        assert!(invite.starts_with("brain1-"), "{invite}");
        assert!(!shown.text.contains(&invite), "shown once, in the field");
        b.windows.answer("Done");
        let out = finished(child);
        let (status, err) = server.text("team_sync", json!({"action": "status"}));
        assert!(!err, "{status}");
        for said in [
            text,
            status,
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ] {
            assert!(!said.contains(&invite), "{said}");
            assert!(!said.contains(&ticket()[..20]), "{said}");
        }
        // The invite holds the ticket, which is in no file but the secret store.
        for (path, bytes) in b.every_file() {
            if !path.starts_with(&b.secrets) && !path.starts_with(&b.windows.dir) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains(&invite), "{path:?}");
            }
        }
        assert_eq!(relay.hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn creating_a_team_shows_the_recovery_kit_once_and_waits_for_three_of_its_groups_back() {
        let relay = served();
        let mut b = computer();
        fs::create_dir_all(b.h.vault.path().join("plans")).unwrap();
        ok(&b.run(&["create"]));
        let mut child = b.answering();
        let mut kit = None;
        let mut shown = 0;
        while let Some(asked) = b.windows.next(&mut child) {
            let said = match asked.kind.as_str() {
                "type" if asked.text.contains("relay") => relay.addr.clone(),
                "type" if asked.text.contains("ticket") => ticket(),
                "confirm" => "Create".to_string(),
                "show" => {
                    shown += 1;
                    kit = Some(asked.text.clone());
                    "Done".to_string()
                }
                // Asked for groups back: the first try is wrong, the second right.
                "type" => {
                    let kit = kit.as_deref().unwrap();
                    let wanted = groups_asked(&asked.text);
                    if shown == 1 {
                        "wrong wrong wrong".to_string()
                    } else {
                        let groups = kit_groups(kit);
                        wanted
                            .iter()
                            .map(|n| groups[n - 1].clone())
                            .collect::<Vec<_>>()
                            .join(" ")
                    }
                }
                other => panic!("{other}: {asked:?}"),
            };
            // No share is possible before the kit is back.
            if asked.kind == "show" {
                assert!(!b.secrets.join("keys").exists());
            }
            b.windows.answer(&said);
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(shown, 2, "the kit is shown again after a wrong answer only");
        assert!(b.secrets.join("keys").exists());
        assert!(!relay.relay.sent.lock().unwrap().is_empty());
        // The kit is in no file afterwards.
        let kit = kit.unwrap();
        let groups = kit_groups(&kit);
        assert!(groups.len() > 3, "{kit}");
        let (spaced, dashed) = (groups.join(" "), groups.join("-"));
        let middle = groups[1..groups.len() - 1].concat();
        for (path, bytes) in b.every_file() {
            if path.starts_with(&b.windows.dir) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for form in [&spaced, &dashed, &middle] {
                assert!(!text.contains(form.as_str()), "{path:?}");
            }
        }
    }

    /// Runs `args` then answers its windows: `kits` in turn where a kit is asked for, `numbers`
    /// where computers are picked, and yes to the rest. Gives the kit shown, if one was.
    fn with_kits(b: &mut Box_, args: &[&str], kits: &[&str], numbers: &str) -> Option<String> {
        ok(&b.run(args));
        let child = b.answering();
        let (mut shown, mut kits) = (None, kits.iter());
        answered(b, child, |asked| match asked.kind.as_str() {
            "show" => {
                shown = Some(kit_groups(&asked.text));
                "Done".into()
            }
            "type" if asked.text.contains("type groups") => {
                let groups: &Vec<String> = shown.as_ref().unwrap();
                let wanted = groups_asked(&asked.text).into_iter();
                let back: Vec<_> = wanted.map(|n| groups[n - 1].clone()).collect();
                back.join(" ")
            }
            "type" if asked.text.contains("numbers") => numbers.into(),
            "type" => kits.next().expect("one kit too many was asked").to_string(),
            _ => "Yes".into(),
        });
        shown.map(|groups| groups.join("-"))
    }

    /// A team made on a new computer through its windows, and its kit.
    fn founded(relay: &Served) -> (Box_, String) {
        let mut b = computer();
        let (addr, ticket) = (relay.addr.clone(), ticket());
        let kit = with_kits(&mut b, &["create"], &[&addr, &ticket], "0").unwrap();
        (b, kit)
    }

    fn status(b: &Box_) -> String {
        ok(&b.run(&["status"]))
    }

    #[test]
    fn a_team_with_one_owner_is_told_to_add_a_second() {
        let relay = served();
        let (b, _) = founded(&relay);
        let said = status(&b);
        assert!(said.contains("Last team sync answer: the team is made"));
        assert!(said.contains("The team: It has one owner"), "{said}");
        let state = State::open(&b.db()).unwrap();
        state.set_owners(2).unwrap();
        assert!(!status(&b).contains("The team: It has one owner"));
    }

    #[test]
    fn a_team_is_recovered_on_a_new_computer_and_its_owner_replaces_the_kit() {
        let relay = served();
        let (mut lost, kit) = founded(&relay);
        let mut b = computer();
        with_kits(&mut b, &["recover"], &[&kit], "");
        assert!(
            status(&b).contains("the recovery is started"),
            "{}",
            status(&b)
        );
        assert!(!b.db().exists() && !b.secrets.join("keys").exists());
        with_kits(&mut b, &["recover"], &[&kit], "");
        assert!(status(&b).contains("the recovery waits"), "{}", status(&b));

        crate::sync_recovery::waits_out(&relay.relay);
        let next = with_kits(&mut b, &["recover"], &[&kit], "1").unwrap();
        assert_ne!(next, kit);
        assert!(
            status(&b).contains("the team is recovered"),
            "{}",
            status(&b)
        );

        // The lost computer changes nothing any more, whichever kit it has.
        with_kits(&mut lost, &["recover"], &[&next], "0");
        assert!(status(&lost).contains("did not work"), "{}", status(&lost));

        // An owner's computer replaces the kit at once.
        let third = with_kits(&mut b, &["recover"], &[&next], "0").unwrap();
        let said = status(&b);
        assert!(said.contains("the change is made everywhere"), "{said}");
        with_kits(&mut b, &["recover"], &[&next], "0");
        assert!(status(&b).contains("did not work"), "{}", status(&b));

        // No kit is in a file, a reply or what `status` says.
        for kit in [&kit, &next, &third] {
            let plain = kit.replace('-', "");
            for (path, bytes) in b.every_file().into_iter().chain(lost.every_file()) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains(kit.as_str()), "{path:?}");
                assert!(!text.contains(&plain), "{path:?}");
            }
            assert!(!status(&b).contains(kit.as_str()));
        }
    }

    #[test]
    fn a_recovery_cut_short_is_finished_with_both_kits_typed_again() {
        let relay = served();
        let (_lost, kit) = founded(&relay);
        let mut b = computer();
        with_kits(&mut b, &["recover"], &[&kit], "");
        crate::sync_recovery::waits_out(&relay.relay);
        // The relay takes the new owners and then no commit.
        relay.relay.next_commit.store(400, Ordering::SeqCst);
        let next = with_kits(&mut b, &["recover"], &[&kit], "1").unwrap();
        let said = status(&b);
        assert!(
            said.contains("A recovery begun here is unfinished"),
            "{said}"
        );
        let shown = with_kits(&mut b, &["recover"], &[&kit, &next], "1");
        assert!(shown.is_none(), "no third kit is made");
        let said = status(&b);
        assert!(said.contains("the team is recovered"), "{said}");
        assert!(!said.contains("unfinished"), "{said}");
    }

    #[test]
    fn a_recovery_that_waits_and_a_log_behind_are_in_the_status() {
        let relay = counted();
        let b = computer();
        b.in_team(&relay.addr);
        let state = State::open(&b.db()).unwrap();
        let now = super::super::sync_log::now_ms();
        state
            .set_release_ms(Some(now + 5 * 3_600_000 - 60_000))
            .unwrap();
        state.set_waits_for_kit(ORG, true).unwrap();
        let said = status(&b);
        assert!(said.contains("in about 5 hours"), "{said}");
        assert!(said.contains("Keep both kits until then"), "{said}");
        state.set_release_ms(None).unwrap();
        state.set_waits_for_kit(ORG, false).unwrap();
        let said = status(&b);
        assert!(!said.contains("recover"), "{said}");
    }

    /// The first computer of a test's team as a person's computer, which has read `folder`, and its relay behind HTTP.
    fn computer_of(world: World, folder: Id) -> (Box_, Served) {
        let relay = serving(world.relay);
        let b = computer();
        let first = &world.first.keys;
        let keys = Keys {
            seed: DeviceSeed::from_bytes(&first.seed.to_bytes()),
            org: ORG,
            genesis: first.genesis,
            inviter: [0; 32],
            machine: [0; 32],
            relay: relay.addr.clone(),
        };
        fs::write(b.secrets.join("keys"), &*keys.encode().unwrap()).unwrap();
        fs::write(b.secrets.join("ticket"), ticket()).unwrap();
        // As the daemon reads each log the relay names to it.
        let state = State::open(&b.db()).unwrap();
        for log in [ORG, folder] {
            pull(&state, &*relay.relay, &world.first.access, log, &keys).unwrap();
        }
        (b, relay)
    }

    fn right_at(relay: &Served, log: Id, by: &Computer, of: &Computer) -> Option<Right> {
        let listed: AccessState = get(&relay.relay, by, log, "access");
        let key = of.access.key.verifying_key().to_bytes();
        let found = listed.keys.iter().find(|l| l.key == key);
        found.map(|l| l.right)
    }

    /// `with_kits`, its first kit typed and the windows after it answered by `said` where it has
    /// an answer.
    fn with_kit_and(
        b: &mut Box_,
        args: &[&str],
        kits: &[&str],
        said: impl Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        ok(&b.run(args));
        let child = b.answering();
        let (mut shown, mut kits) = (None, kits.iter());
        let mut all = Vec::new();
        answered(b, child, |asked| {
            all.push(asked.text.clone());
            if let Some(said) = said(&asked.text) {
                return said;
            }
            match asked.kind.as_str() {
                "show" => {
                    shown = Some(kit_groups(&asked.text));
                    "Done".into()
                }
                "type" if asked.text.contains("type groups") => {
                    let groups: &Vec<String> = shown.as_ref().unwrap();
                    let wanted = groups_asked(&asked.text).into_iter();
                    let back: Vec<_> = wanted.map(|n| groups[n - 1].clone()).collect();
                    back.join(" ")
                }
                "type" => kits.next().expect("one answer too many").to_string(),
                _ => "Yes".into(),
            }
        });
        all
    }

    #[test]
    fn a_window_shows_who_a_stolen_computer_added_and_takes_out_what_is_marked() {
        let s = crate::sync_adds::stolen();
        let kit = crate::sync_recovery::typed(&s.t.world, &s.t.world.kit);
        let kit = kit.text().to_string();
        let (first, second) = (Computer::new(1), Computer::new(2));
        // The stolen computer added the owner's third one long before it was stolen.
        {
            let logs = s.t.world.relay.logs.lock().unwrap();
            let sql = "UPDATE arrivals SET at_ms = 1577880000000 WHERE first = 10";
            assert_eq!(logs[&ORG].execute(sql, []).unwrap(), 1);
        }
        let (mut b, relay) = computer_of(s.t.world, s.log);
        let asked = with_kit_and(&mut b, &["recover"], &[&kit], |text| {
            if text.contains("other computers of the team's owners") {
                return Some("1".into());
            }
            if text.contains("last in safe hands") {
                return Some("2020-06-01 12:00".into());
            }
            text.contains("These are what").then(|| "marked".into())
        });
        let tree = asked.iter().find(|t| t.contains("These are what")).unwrap();
        let lines: Vec<&str> = tree.lines().filter(|l| l.contains("computer 1")).collect();
        assert_eq!(lines.len(), 3, "{tree}");
        assert!(
            lines[0].starts_with("1. ") && lines[0].contains("2020-01-01"),
            "{tree}"
        );
        assert!(!lines[0].contains("[marked]"), "{tree}");
        assert!(
            lines[1].starts_with("    2. ") && lines[1].contains("\"Dan\""),
            "{tree}"
        );
        assert!(lines[1].contains("[marked]"), "{tree}");
        assert!(
            lines[2].starts_with("3. ") && lines[2].contains("\"plans\""),
            "{tree}"
        );
        assert!(lines[2].contains("[marked]"), "{tree}");

        let is_out = |right| matches!(right, Some(Right::Removed { .. }));
        assert!(is_out(right_at(&relay, ORG, &first, &second)));
        assert!(is_out(right_at(&relay, ORG, &first, &s.dan)));
        assert!(is_out(right_at(&relay, s.log, &first, &s.partner)));
        assert_eq!(right_at(&relay, ORG, &first, &s.own), Some(Right::Admin));
        // No name a teammate gave reaches the AI.
        let said = status(&b);
        assert!(said.contains("the change is made everywhere"), "{said}");
        assert!(
            !said.contains("Dan") && !said.contains("computer 1"),
            "{said}"
        );
    }

    #[test]
    fn a_window_marks_nothing_when_no_time_is_known_and_takes_out_the_numbers_typed() {
        let s = crate::sync_adds::stolen();
        let kit = crate::sync_recovery::typed(&s.t.world, &s.t.world.kit);
        let kit = kit.text().to_string();
        let first = Computer::new(1);
        let (mut b, relay) = computer_of(s.t.world, s.log);
        let asked = with_kit_and(&mut b, &["recover"], &[&kit], |text| {
            if text.contains("other computers of the team's owners") {
                return Some("1".into());
            }
            if text.contains("last in safe hands") {
                return Some("0".into());
            }
            text.contains("These are what").then(|| "3".into())
        });
        let tree = asked.iter().find(|t| t.contains("These are what")).unwrap();
        assert!(!tree.contains("[marked]"), "{tree}");
        let is_out = |right| matches!(right, Some(Right::Removed { .. }));
        assert!(is_out(right_at(&relay, s.log, &first, &s.partner)));
        assert_eq!(right_at(&relay, ORG, &first, &s.own), Some(Right::Admin));
        assert!(!is_out(right_at(&relay, ORG, &first, &s.dan)));
    }

    #[test]
    fn a_recovery_shows_what_the_lost_computers_added_and_takes_out_what_is_picked() {
        let s = crate::sync_adds::stolen();
        let world = s.t.world;
        let relay = serving(world.relay);
        let code = RecoveryCode {
            seed: DeviceSeed::from_bytes(&world.kit.keys.seed.to_bytes()),
            org: ORG.0,
            genesis: world.first.keys.genesis,
            relay: relay.addr.clone(),
            ticket: ticket(),
        };
        let kit = code.to_text().to_string();
        let mut b = computer();
        with_kits(&mut b, &["recover"], &[&kit], "");
        crate::sync_recovery::waits_out(&relay.relay);
        let asked = with_kit_and(&mut b, &["recover"], &[&kit], |text| {
            if text.contains("the computers of the team's owners") {
                // The second one, and the first stays.
                return Some("2".into());
            }
            if text.contains("last in safe hands") {
                return Some("2020-06-01 12:00".into());
            }
            text.contains("These are what").then(|| "1".into())
        });
        let tree = asked.iter().find(|t| t.contains("These are what")).unwrap();
        assert!(
            tree.contains("computer 10") && tree.contains("[marked]"),
            "{tree}"
        );
        assert!(!tree.contains("computer 12"), "{tree}");
        let said = status(&b);
        assert!(said.contains("the team is recovered"), "{said}");
        assert!(said.contains("added more than the list showed"), "{said}");
        let is_out = |right| matches!(right, Some(Right::Removed { .. }));
        assert!(is_out(right_at(&relay, ORG, &world.first, &world.second)));
        assert!(is_out(right_at(&relay, ORG, &world.first, &s.own)));
        assert!(!is_out(right_at(&relay, ORG, &world.first, &s.dan)));
        let first = right_at(&relay, ORG, &world.first, &world.first);
        assert_eq!(first, Some(Right::Admin));
    }

    #[test]
    fn a_window_takes_an_owners_role_with_the_kit() {
        let t = team3();
        let owner = TeamOp::Change(Proposable::SetRole {
            person: BEA,
            role: Role::Owner,
        });
        by_hand(&t.world, owner, &[]);
        let kit = crate::sync_recovery::typed(&t.world, &t.world.kit);
        let kit = kit.text().to_string();
        let first = Computer::new(1);
        let (mut b, relay) = computer_of(t.world, crate::sync_log::FOLDER);
        assert_eq!(right_at(&relay, ORG, &first, &t.bea), Some(Right::Admin));
        // A member, a name nobody has and the person at this computer have no role to take.
        for (name, why) in [
            ("Cy", "no other owner"),
            ("Eve", "no other owner"),
            ("owner", "no other owner"),
        ] {
            with_kits(&mut b, &["demote"], &[name], "");
            assert!(status(&b).contains(why), "{name}: {}", status(&b));
        }
        let next = with_kits(&mut b, &["demote"], &["Bea", &kit], "").unwrap();
        assert_ne!(next, kit);
        let said = status(&b);
        assert!(said.contains("is a member now"), "{said}");
        assert!(!said.contains("Bea"), "{said}");
        for computer in [&t.bea, &t.bea2] {
            assert_eq!(right_at(&relay, ORG, &first, computer), Some(Right::Read));
        }
        // The kit was replaced with it.
        with_kits(&mut b, &["recover"], &[&kit], "0");
        assert!(status(&b).contains("did not work"), "{}", status(&b));
    }

    #[test]
    fn a_kept_owners_computer_is_in_the_status() {
        let relay = counted();
        let b = computer();
        b.in_team(&relay.addr);
        let state = State::open(&b.db()).unwrap();
        state.set_kept_owners(2).unwrap();
        let said = status(&b);
        assert!(
            said.contains("The relay kept 2 owner's computer(s)"),
            "{said}"
        );
        state.set_kept_owners(0).unwrap();
        assert!(!status(&b).contains("The relay kept"));
    }

    /// The groups a window asks for, as numbers from one.
    fn groups_asked(text: &str) -> Vec<usize> {
        let asked = text.split("groups").nth(1).unwrap();
        asked
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .take(3)
            .collect()
    }

    /// The kit as the window shows it: the lines between the blank lines, in groups.
    fn kit_groups(text: &str) -> Vec<String> {
        let lines = text.split("\n\n").nth(1).unwrap();
        lines.split_whitespace().map(str::to_string).collect()
    }
}
