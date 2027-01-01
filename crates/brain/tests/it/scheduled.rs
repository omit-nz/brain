//! A room post given a time: held in brain's data folder, never the vault, and posted by the
//! daemon once it is due. Every name here is made up.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

use super::daemon::{Daemon, trash, until};
use super::{Home, texts_in};

/// The time every command but the daemon's runs at.
const T: &str = "2026-11-26T08:00:00Z";
/// An hour after `T`.
const T1: &str = "2026-11-26T09:00:00Z";
const UTC: &str = "UTC";
const AUCKLAND: &str = "Pacific/Auckland";

/// brain set up over a vault folder inside one of its own, so the vault can be moved away and
/// back, and indexed once so it has its mark.
fn home() -> Home {
    let h = Home::new();
    h.init_at(&vault(&h));
    h.set_up();
    h.run(&["index"]);
    h
}

fn vault(h: &Home) -> PathBuf {
    h.vault.path().join("v")
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

/// `brain --now <now> <args>` in time zone `tz`, run from outside the vault so the vault can go.
fn brain_in(h: &Home, tz: &str, now: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut all = vec!["--now", now];
    all.extend_from_slice(args);
    let mut c = h.command();
    c.current_dir(h.vault.path())
        .env("TZ", tz)
        .envs(env.iter().copied())
        .args(&all);
    c.output().unwrap()
}

/// What a command that must succeed printed.
fn ok_in(h: &Home, tz: &str, now: &str, args: &[&str]) -> String {
    let out = brain_in(h, tz, now, args, &[]);
    assert!(
        out.status.success(),
        "brain {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn ok(h: &Home, args: &[&str]) -> String {
    ok_in(h, UTC, T, args)
}

/// What a command that must exit 1 said on stderr.
fn refused_with(h: &Home, tz: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = brain_in(h, tz, T, args, env);
    assert_eq!(out.status.code(), Some(1), "brain {args:?} should fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The held files, by name, sorted: not a writer's temporary file, which starts with a dot.
fn held(h: &Home) -> Vec<String> {
    let Ok(entries) = fs::read_dir(data(h).join("room-scheduled")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

fn held_json(h: &Home, name: &str) -> Value {
    let text = fs::read_to_string(data(h).join("room-scheduled").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Every file under `dir`, as paths relative to it.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries {
            let p = e.unwrap().path();
            if p.is_dir() {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                out.extend(files(&p).into_iter().map(|f| format!("{name}/{f}")));
            } else {
                out.push(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

fn rooms(h: &Home) -> Vec<String> {
    files(&vault(h).join("rooms"))
}

/// The vault moved out of its place and back, for whatever runs in between.
fn with_vault_away<T>(h: &Home, f: impl FnOnce() -> T) -> T {
    let away = h.vault.path().join("away");
    fs::rename(vault(h), &away).unwrap();
    let out = f();
    fs::rename(&away, vault(h)).unwrap();
    out
}

#[test]
fn a_held_post_is_listed_and_is_in_no_room_and_no_search() {
    let h = home();
    let out = ok(
        &h,
        &[
            "room",
            "post",
            "For ana: pelicans",
            "--as",
            "ana",
            "--at",
            T1,
        ],
    );
    assert!(out.starts_with("held "), "{out}");
    assert_eq!(rooms(&h), Vec::<String>::new());
    let listed = ok(&h, &["room", "scheduled"]);
    for word in [
        "squads",
        "ana",
        "For ana: pelicans",
        "2026-11-26 09:00 +00:00",
    ] {
        assert!(listed.contains(word), "{word}: {listed}");
    }
    ok(&h, &["room", "post", "the pelicans are fed", "--as", "bo"]);
    h.run(&["index"]);
    let found = h.json(&["search", "--json", "--rooms", "pelicans"]);
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths.len(), 1, "{found}");
    assert!(paths[0].starts_with("rooms/squads/"), "{found}");
    assert!(!found.to_string().contains("For ana"), "{found}");
}

#[test]
fn a_local_time_is_held_as_its_instant() {
    let h = home();
    let out = ok_in(
        &h,
        AUCKLAND,
        T,
        &["room", "post", "pelicans", "--at", "2026-11-27 09:00"],
    );
    assert!(out.contains("2026-11-27 09:00 +13:00"), "{out}");
    let names = held(&h);
    assert_eq!(names.len(), 1);
    assert_eq!(held_json(&h, &names[0])["at"], "2026-11-26T20:00:00Z");
    let listed: Value = serde_json::from_str(&ok_in(
        &h,
        AUCKLAND,
        T,
        &["room", "scheduled", "--room", "squads", "--json"],
    ))
    .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["at"], "2026-11-26T20:00:00Z", "{listed}");
    let other: Value =
        serde_json::from_str(&ok(&h, &["room", "scheduled", "--room", "ops", "--json"])).unwrap();
    assert_eq!(other, serde_json::json!([]));
    let away = with_vault_away(&h, || ok(&h, &["room", "scheduled"]));
    assert!(away.contains("the vault is missing"), "{away}");
}

/// `--stdin` with `--at` holds the text read from stdin, so a held post's words stay out of `ps`.
#[test]
fn a_post_read_from_stdin_is_held_with_its_text() {
    use std::io::Write;
    use std::process::Stdio;
    let h = home();
    let mut c = h.command();
    c.current_dir(h.vault.path())
        .env("TZ", UTC)
        .args(["--now", T, "room", "post", "--stdin", "--at", T1])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"For ana: pelicans at nine\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let names = held(&h);
    assert_eq!(names.len(), 1, "{out:?}");
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("For ana: pelicans at nine"), "{listed}");
}

/// What gets a mark written again: only a brain that starts writes one it has seen.
const RESTART: &str = "restart brain (`brain stop` then `brain start` on macOS; elsewhere end \
     `brain daemon` and run it again)";

#[test]
fn a_vault_with_no_mark_refuses() {
    let h = home();
    fs::remove_file(vault(&h).join(".brain")).unwrap();
    let said = refused_with(&h, UTC, &["room", "post", "pelicans", "--at", T1], &[]);
    assert!(said.contains("has no .brain"), "{said}");
    assert!(said.contains(RESTART), "{said}");
    assert_eq!(held(&h), Vec::<String>::new());
}

#[test]
fn scheduling_with_no_daemon_says_so_and_still_holds() {
    let h = home();
    let out = ok(&h, &["room", "post", "pelicans", "--at", T1]);
    assert!(out.contains("brain daemon"), "{out}");
    assert_eq!(held(&h).len(), 1);
}

#[test]
fn a_time_that_cannot_be_kept_is_refused_and_nothing_is_held() {
    let h = home();
    let long = "a".repeat(49);
    let cases: [(&str, &[&str]); 9] = [
        (UTC, &["pelicans", "--at", "2026-11-26T07:00:00Z"]),
        (UTC, &["pelicans", "--at", T]),
        (UTC, &["pelicans", "--at", "tomorrow"]),
        // Auckland's clocks go forward over this, and back over the next.
        (AUCKLAND, &["pelicans", "--at", "2027-09-26 02:30"]),
        (AUCKLAND, &["pelicans", "--at", "2027-04-04 02:30"]),
        (AUCKLAND, &["pelicans", "--at", "2027-01-01"]),
        (UTC, &["   ", "--at", T1]),
        (UTC, &["pelicans", "--room", "Bad Room", "--at", T1]),
        (UTC, &["pelicans", "--as", &long, "--at", T1]),
    ];
    for (tz, args) in cases {
        let mut all = vec!["room", "post"];
        all.extend_from_slice(args);
        let said = refused_with(&h, tz, &all, &[]);
        if tz == AUCKLAND {
            assert!(said.contains("offset"), "{args:?}: {said}");
        }
        assert_eq!(held(&h), Vec::<String>::new(), "{args:?}");
    }
    assert_eq!(rooms(&h), Vec::<String>::new());
}

#[test]
fn a_session_cannot_schedule_as_the_owner() {
    let h = home();
    let said = refused_with(
        &h,
        UTC,
        &["room", "post", "pelicans", "--at", T1],
        &[("CLAUDE_CODE_SESSION_ID", "aaaaaaaa-1")],
    );
    assert!(said.contains("cannot post as"), "{said}");
    assert_eq!(held(&h), Vec::<String>::new());
}

// Posting: the daemon looks every 100 ms here, and every absence waits for a witness first.

/// Three minutes after `T1`: due, and not late.
const DUE: &str = "2026-11-26T09:03:00Z";
const EVERY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100");
/// A posted post's held file is removed after it: this wide gap makes a test that reads the held
/// folder as soon as it sees the post fail every time, not once in a while.
const REMOVE_GAP: (&str, &str) = ("BRAIN_TEST_HELD_REMOVE_MS", "500");

/// A daemon whose clock stands at `now`, in UTC, looking for due posts every 100 ms, and slow to
/// remove a posted post's held file.
fn daemon_at(h: &Home, now: &str, env: &[(&str, &str)]) -> Daemon {
    let mut all = vec![EVERY, REMOVE_GAP, ("TZ", UTC)];
    all.extend_from_slice(env);
    Daemon::start_at(h, now, &all)
}

/// Holds `text` for `at`, with `args` after it; the held post's id.
fn hold(h: &Home, text: &str, at: &str, args: &[&str]) -> String {
    hold_with(h, text, at, args, &[])
}

fn hold_with(h: &Home, text: &str, at: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let mut all = vec!["room", "post", text, "--at", at];
    all.extend_from_slice(args);
    let out = brain_in(h, UTC, T, &all, env);
    assert!(
        out.status.success(),
        "brain {all:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = String::from_utf8(out.stdout).unwrap();
    out.split_whitespace().nth(1).unwrap().to_string()
}

/// The posts in `room` of the vault at `root`, as text, oldest first.
fn posts_at(root: &Path, room: &str) -> Vec<String> {
    texts_in(&root.join("rooms").join(room))
}

/// A post the daemon moves between the listing and the read is gone by then, not a fault. A link
/// to nothing lists but cannot be read, as that post does.
#[cfg(unix)]
#[test]
fn a_post_gone_before_it_is_read_is_left_out() {
    let root = tempfile::tempdir().unwrap();
    let room = root.path().join("rooms").join("squads");
    fs::create_dir_all(&room).unwrap();
    fs::write(room.join("a.md"), "ana was here\n").unwrap();
    std::os::unix::fs::symlink(root.path().join("moved"), room.join("b.md")).unwrap();
    assert_eq!(posts_at(root.path(), "squads"), vec!["ana was here\n"]);
}

/// A writer's temporary file holds the whole post before it is renamed into place, and is gone
/// for good if the writer is killed first: a wait that took it as the post would wait for a post
/// that may never be made.
#[test]
fn a_writer_s_temporary_file_is_not_a_post() {
    let root = tempfile::tempdir().unwrap();
    let room = root.path().join("rooms").join("squads");
    fs::create_dir_all(&room).unwrap();
    fs::write(room.join("a.md"), "ana was here\n").unwrap();
    fs::write(room.join(".brain-a1b2c3"), "For ana: feed the pelicans\n").unwrap();
    assert_eq!(posts_at(root.path(), "squads"), vec!["ana was here\n"]);
}

fn posts(h: &Home, room: &str) -> Vec<String> {
    posts_at(&vault(h), room)
}

/// The posts in `room` that hold `word`.
fn posts_with(h: &Home, room: &str, word: &str) -> Vec<String> {
    posts(h, room)
        .into_iter()
        .filter(|p| p.contains(word))
        .collect()
}

/// Waits until `room` holds a post with `word`.
fn wait_for_post(h: &Home, d: &Daemon, room: &str, word: &str) {
    until(
        &format!("a post with {word:?} in {room}"),
        || !posts_with(h, room, word).is_empty(),
        || d.stderr(),
    );
}

/// A post due now, held while the daemon runs, and waited for: a look ran after this was called.
fn witness(h: &Home, d: &Daemon, word: &str) {
    hold(h, word, T1, &["--room", "witness"]);
    wait_for_post(h, d, "witness", word);
}

fn body(post: &str) -> &str {
    post.splitn(3, "---\n").nth(2).unwrap()
}

/// `reader` reads `room`, which holds a post so its folder is there.
fn reads(h: &Home, room: &str, reader: &str, now: &str) {
    ok_in(
        h,
        UTC,
        now,
        &["room", "post", "--room", room, "--as", reader, "up"],
    );
    ok_in(
        h,
        UTC,
        now,
        &["room", "new", "--room", room, "--as", reader],
    );
}

/// A `room watch --once` that must print within the limit: what it printed.
fn watch_once(h: &Home, args: &[&str]) -> String {
    let mut all = vec!["room", "watch", "--once"];
    all.extend_from_slice(args);
    let mut c = h.command();
    c.current_dir(h.vault.path())
        .env("TZ", UTC)
        .args(&all)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > std::time::Duration::from_secs(20) {
            let _ = child.kill();
            panic!("brain {all:?} printed nothing");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Posting to a guarded room reads the client records, which may wait on a locked database. No
/// save waits on it.
#[test]
fn a_save_is_indexed_while_a_look_for_due_posts_is_held_up() {
    let h = home();
    hold(&h, "the pelicans are fed", T1, &[]);
    let gate = h.user.path().join("posting-gate");
    fs::write(&gate, "").unwrap();
    let gated = [("BRAIN_TEST_POSTING_GATE", gate.to_str().unwrap())];
    let d = daemon_at(&h, DUE, &gated);
    let waiting = gate.with_extension("waiting");
    until("the held look", || waiting.exists(), || d.stderr());
    fs::write(vault(&h).join("herons.md"), "a note about herons\n").unwrap();
    until(
        "the save indexed",
        || d.stderr().contains("1 added"),
        || d.stderr(),
    );
    assert!(posts(&h, "squads").is_empty(), "{}", d.stderr());
    fs::remove_file(&waiting).unwrap();
    wait_for_post(&h, &d, "squads", "pelicans");
}

/// Each look runs on its own thread and is handed what the last one said.
#[test]
fn a_look_that_fails_as_a_whole_is_said_once() {
    let h = home();
    hold(&h, "the pelicans are fed", T1, &[]);
    let lock = data(&h).join("room-scheduled.lock");
    let _ = fs::remove_file(&lock);
    fs::create_dir_all(&lock).unwrap();
    let gate = h.user.path().join("posting-gate");
    fs::write(&gate, "").unwrap();
    let gated = [("BRAIN_TEST_POSTING_GATE", gate.to_str().unwrap())];
    let d = daemon_at(&h, DUE, &gated);
    let waiting = gate.with_extension("waiting");
    // Three looks, each held until the gate is back for the next one.
    for _ in 0..3 {
        until("a held look", || waiting.exists(), || d.stderr());
        fs::write(&gate, "").unwrap();
        fs::remove_file(&waiting).unwrap();
    }
    until("a fourth look", || waiting.exists(), || d.stderr());
    assert_eq!(
        d.stderr().matches("scheduled posts:").count(),
        1,
        "{}",
        d.stderr()
    );
    fs::remove_file(&waiting).unwrap();
}

#[test]
fn a_due_post_is_written_once_and_the_held_file_goes() {
    let h = home();
    let id = hold(
        &h,
        "the pelicans are fed",
        T1,
        &["--as", "ana", "--title", "Pelicans", "--kind", "status"],
    );
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    witness(&h, &d, "first look after");
    let all = posts(&h, "squads");
    assert_eq!(all.len(), 1, "{all:?}");
    let post = &all[0];
    for line in [
        "author: ana (scheduled)",
        "title: Pelicans",
        "post_kind: status",
        "scheduled_for: 2026-11-26T09:00:00Z",
        &format!("scheduled_id: {id}"),
        &format!("id: {id}"),
        "posted: 2026-11-26T09:03:00Z",
    ] {
        assert!(post.lines().any(|l| l == line), "{line}: {post}");
    }
    assert!(!post.contains("late"), "{post}");
    assert_eq!(body(post), "the pelicans are fed\n");
}

#[test]
fn a_post_not_yet_due_waits() {
    let h = home();
    hold(&h, "the pelicans are fed", "2026-11-26T12:00:00Z", &[]);
    hold(&h, "the kiln is hot", T1, &[]);
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "kiln");
    witness(&h, &d, "a later look");
    assert_eq!(posts_with(&h, "squads", "pelicans"), Vec::<String>::new());
    // The witness's file goes only after its post is seen.
    until(
        "the witness's held file to go",
        || held(&h).len() == 1,
        || d.stderr(),
    );
}

#[test]
fn a_post_long_overdue_is_marked_late() {
    let h = home();
    hold(&h, "For ana: the pelicans are fed\nthen the kiln", T1, &[]);
    let d = daemon_at(&h, "2026-11-26T17:00:00Z", &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    let post = &posts(&h, "squads")[0];
    // Every value brain writes into frontmatter is text, so the writer quotes it.
    assert!(post.lines().any(|l| l == "late: \"true\""), "{post}");
    let lines: Vec<&str> = body(post).lines().collect();
    assert_eq!(
        lines,
        [
            "For ana: the pelicans are fed",
            "then the kiln",
            "(posted late: it was due 2026-11-26 09:00 +00:00)"
        ]
    );
}

#[test]
fn its_author_is_woken_by_it() {
    let h = home();
    hold(&h, "For ana: feed the pelicans", T1, &["--as", "ana"]);
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    d.kill();
    let named = watch_once(&h, &["--named", "--peek", "--as", "ana"]);
    assert!(named.contains("feed the pelicans"), "{named}");
    let plain = watch_once(&h, &["--as", "ana"]);
    assert!(plain.contains("feed the pelicans"), "{plain}");
    // Control: ana's own post is passed over, and another author's, after it, is not.
    ok(&h, &["room", "post", "ana's own words", "--as", "ana"]);
    ok(&h, &["room", "post", "bo's words", "--as", "bo"]);
    let control = watch_once(&h, &["--as", "ana"]);
    assert!(control.contains("bo's words"), "{control}");
    assert!(!control.contains("ana's own words"), "{control}");
}

#[test]
fn a_self_addressed_reminder_reaches_the_room_its_author_reads() {
    let h = home();
    reads(&h, "lane-ana", "ana", T);
    hold(
        &h,
        "For ana: stretch",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "lane-ana", "stretch");
    wait_for_post(&h, &d, "ops", "stretch");
    let copy = &posts_with(&h, "lane-ana", "stretch")[0];
    assert!(copy.contains("posted_in: ops"), "{copy}");
    assert!(copy.contains("author: ana (scheduled)"), "{copy}");
    let heard = watch_once(&h, &["--room", "lane-ana", "--as", "ana"]);
    assert!(heard.contains("stretch"), "{heard}");
}

#[test]
fn a_quiet_addressee_does_not_refuse_a_scheduled_post() {
    let h = home();
    reads(&h, "lane-bo", "bo", "2026-11-26T06:00:00Z");
    hold(
        &h,
        "For bo: the kiln",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "ops", "the kiln");
    wait_for_post(&h, &d, "lane-bo", "the kiln");
    d.kill();
    // Control: the same post made now is refused.
    let out = brain_in(
        &h,
        UTC,
        DUE,
        &[
            "room",
            "post",
            "For bo: the kiln",
            "--as",
            "ana",
            "--room",
            "ops",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("has read nothing since"));
}

#[test]
fn a_missing_vault_holds_the_post_and_says_why() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    fs::create_dir_all(data(&h)).unwrap();
    let lock = brain_platform::fs::Lock::acquire(&data(&h).join("room-scheduled.lock")).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    d.wait_for_passes(1);
    // Into a Trash, which the daemon never follows a folder into: it waits for the vault.
    let away = trash(&h).join("v");
    fs::rename(vault(&h), &away).unwrap();
    drop(lock);
    let file = format!("{id}.json");
    until(
        "the error to be stored",
        || held_json(&h, &file)["error"] == "the vault is missing",
        || d.stderr(),
    );
    assert!(
        !vault(&h).exists(),
        "something was made where the vault was"
    );
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("the vault is missing"), "{listed}");
    fs::rename(&away, vault(&h)).unwrap();
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    witness(&h, &d, "a later look");
    assert_eq!(posts_with(&h, "squads", "pelicans").len(), 1);
}

#[test]
fn a_post_due_with_no_mark_says_to_restart() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let lock = brain_platform::fs::Lock::acquire(&data(&h).join("room-scheduled.lock")).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    d.wait_for_passes(1);
    // Taken from a daemon that has seen it, which does not write it again.
    fs::remove_file(vault(&h).join(".brain")).unwrap();
    drop(lock);
    let file = format!("{id}.json");
    let said = format!("the vault has no .brain; {RESTART}");
    until(
        "the error to be stored",
        || held_json(&h, &file)["error"] == said.as_str(),
        || format!("{}\n{}", held_json(&h, &file), d.stderr()),
    );
    // And a restart does help.
    drop(d);
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
}

#[test]
fn a_removed_room_stays_removed() {
    let h = home();
    ok(&h, &["room", "post", "--room", "ops", "the ops room"]);
    hold(&h, "the pelicans are fed", T1, &["--room", "ops"]);
    fs::remove_dir_all(vault(&h).join("rooms/ops")).unwrap();
    hold(&h, "the kiln is hot", "2026-11-26T09:01:00Z", &[]);
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "kiln");
    witness(&h, &d, "a second look");
    assert!(!vault(&h).join("rooms/ops").exists());
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("its room is gone"), "{listed}");
    let said = d.stderr().matches("its room is gone").count();
    assert_eq!(said, 1, "{}", d.stderr());
}

#[test]
fn another_vault_leaves_it_held() {
    let h = home();
    let first = hold(&h, "the pelicans are fed", T1, &[]);
    let first_vault = held_json(&h, &format!("{first}.json"))["vault"]
        .as_str()
        .unwrap()
        .to_string();
    let other = h.vault.path().join("other");
    fs::create_dir_all(&other).unwrap();
    h.init_at(&other);
    h.run(&["index"]);
    hold(&h, "the kiln is hot", T1, &[]);
    let d = daemon_at(&h, DUE, &[]);
    until(
        "the second post",
        || !posts_at(&other, "squads").is_empty(),
        || d.stderr(),
    );
    witness_at(&h, &d, &other);
    let all = posts_at(&other, "squads");
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains("the kiln is hot"));
    assert_eq!(posts(&h, "squads"), Vec::<String>::new());
    // The witness's file goes only after its post is seen.
    until(
        "the witness's held file to go",
        || held(&h) == [format!("{first}.json")],
        || d.stderr(),
    );
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(
        listed.contains(&format!("waits for vault {first_vault}")),
        "{listed}"
    );
}

#[test]
fn another_vault_is_said_before_a_stored_error() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let file = data(&h).join("room-scheduled").join(format!("{id}.json"));
    let mut held = held_json(&h, &format!("{id}.json"));
    held["error"] = "its room is gone".into();
    fs::write(&file, held.to_string()).unwrap();
    // Control: in its own vault, the stored error is why it waits.
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("(its room is gone)"), "{listed}");
    let other = h.vault.path().join("other");
    fs::create_dir_all(&other).unwrap();
    h.init_at(&other);
    h.run(&["index"]);
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(
        listed.contains(&format!(
            "(waits for vault {})",
            held["vault"].as_str().unwrap()
        )),
        "{listed}"
    );
}

/// `witness` for a daemon serving the vault at `root`.
fn witness_at(h: &Home, d: &Daemon, root: &Path) {
    hold(h, "a later look", T1, &["--room", "witness"]);
    until(
        "the witness",
        || !posts_at(root, "witness").is_empty(),
        || d.stderr(),
    );
}

#[test]
fn a_held_file_put_back_is_not_posted_again() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let file = data(&h).join("room-scheduled").join(format!("{id}.json"));
    let kept = fs::read(&file).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    fs::write(&file, &kept).unwrap();
    until(
        "the held file to go again",
        || held(&h).is_empty(),
        || d.stderr(),
    );
    assert_eq!(posts_with(&h, "squads", "pelicans").len(), 1);
}

/// Keeps a made up client out of `ops`.
fn guard_ops(h: &Home) {
    let list = h.home.path().join("clients/one/names.txt");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&list, "Zorblat Widgets\n").unwrap();
    fs::write(
        h.home.path().join("config/rooms-guard.toml"),
        format!("guarded = ['ops']\nnames_lists = ['{}']\n", list.display()),
    )
    .unwrap();
}

#[test]
fn a_failed_original_neither_loses_nor_repeats_a_copy() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    let id = hold(
        &h,
        "For bo: the Zorblat Widgets proofs",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    guard_ops(&h);
    hold(
        &h,
        "first look",
        "2026-11-26T09:01:00Z",
        &["--room", "witness"],
    );
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "witness", "first look");
    witness(&h, &d, "second look");
    let copies = posts_with(&h, "lane-bo", "proofs");
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(
        copies[0].contains(&format!("copy_of: {id}")),
        "{}",
        copies[0]
    );
    assert_eq!(posts(&h, "ops"), Vec::<String>::new());
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("refused: names a client"), "{listed}");
}

#[test]
fn a_copy_that_keeps_failing_beside_its_original_is_said_once() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    hold(
        &h,
        "For bo: the Zorblat Widgets proofs",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    guard_ops(&h);
    fs::remove_dir_all(vault(&h).join("rooms/lane-bo")).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    witness(&h, &d, "first look");
    witness(&h, &d, "second look");
    witness(&h, &d, "third look");
    assert_eq!(posts(&h, "ops"), Vec::<String>::new());
    let said = d.stderr().matches("not copied to lane-bo").count();
    assert_eq!(said, 1, "{}", d.stderr());
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(
        listed.contains("not copied to lane-bo: its room is gone"),
        "{listed}"
    );
}

#[test]
fn a_copy_that_fails_is_said_when_its_original_posts() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    hold(
        &h,
        "For bo: the proofs",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    fs::remove_dir_all(vault(&h).join("rooms/lane-bo")).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "ops", "proofs");
    witness(&h, &d, "a later look");
    let said = d
        .stderr()
        .matches("not copied to lane-bo: its room is gone")
        .count();
    assert_eq!(said, 1, "{}", d.stderr());
}

#[cfg(unix)]
#[test]
fn a_write_that_keeps_failing_is_said_once() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    ok(&h, &["room", "post", "--room", "ops", "the ops room"]);
    let id = hold(&h, "the pelicans are fed", T1, &["--room", "ops"]);
    let ops = vault(&h).join("rooms/ops");
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(ops.join("probe"), "x").is_ok() {
        println!("skipped: this user writes a folder with no write permission");
        fs::set_permissions(&ops, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let d = daemon_at(&h, DUE, &[]);
    witness(&h, &d, "first look");
    witness(&h, &d, "second look");
    witness(&h, &d, "third look");
    let stderr = d.stderr();
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(posts_with(&h, "ops", "pelicans"), Vec::<String>::new());
    let said = stderr.matches(&format!("scheduled post {id}")).count();
    assert_eq!(said, 1, "{stderr}");
    let error = held_json(&h, &format!("{id}.json"))["error"].clone();
    let error = error.as_str().unwrap();
    assert!(error.contains("rooms/ops"), "{error}");
    assert!(!error.contains(".md"), "{error}");
}

#[test]
fn a_held_file_that_cannot_be_read_stops_nothing() {
    let h = home();
    hold(&h, "the pelicans are fed", T1, &[]);
    fs::write(data(&h).join("room-scheduled/x.json"), "{").unwrap();
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("x.json"), "{listed}");
}

/// A held file posted or cancelled between the listing and its read is gone, not broken: it is
/// neither held nor unreadable. A link to nothing lists but cannot be read, as that file does.
/// Control: a file that is there and not a held post is still said.
#[cfg(unix)]
#[test]
fn a_held_file_gone_before_it_is_read_is_not_said_to_be_unreadable() {
    let h = home();
    hold(&h, "the pelicans are fed", T1, &[]);
    let dir = data(&h).join("room-scheduled");
    let gone = "01a29660-0000-7000-8000-000000000000.json";
    std::os::unix::fs::symlink(dir.join("posted"), dir.join(gone)).unwrap();
    fs::write(dir.join("x.json"), "{").unwrap();
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("the pelicans are fed"), "{listed}");
    assert!(!listed.contains(gone), "{listed}");
    assert!(listed.contains("x.json  unreadable"), "{listed}");
}

#[test]
fn a_held_file_under_another_name_is_not_posted() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let dir = data(&h).join("room-scheduled");
    fs::copy(dir.join(format!("{id}.json")), dir.join("copy.json")).unwrap();
    fs::remove_file(dir.join(format!("{id}.json"))).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    witness(&h, &d, "a look after");
    assert_eq!(posts(&h, "squads"), Vec::<String>::new());
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(
        listed.contains("copy.json  unreadable: its name is not the id it holds"),
        "{listed}"
    );
}

#[test]
fn the_session_is_the_scheduler_s_not_the_daemon_s() {
    let h = home();
    hold_with(
        &h,
        "the pelicans are fed",
        T1,
        &["--as", "ana"],
        &[("CLAUDE_CODE_SESSION_ID", "aaaaaaaa-1")],
    );
    hold(&h, "the kiln is hot", T1, &["--as", "ana"]);
    let d = daemon_at(&h, DUE, &[("CLAUDE_CODE_SESSION_ID", "bbbbbbbb-2")]);
    wait_for_post(&h, &d, "squads", "pelicans");
    wait_for_post(&h, &d, "squads", "kiln");
    let fed = &posts_with(&h, "squads", "pelicans")[0];
    assert!(fed.lines().any(|l| l == "session: aaaaaaaa-1"), "{fed}");
    let hot = &posts_with(&h, "squads", "kiln")[0];
    assert!(!hot.contains("session:"), "{hot}");
}

// Cancelling.

/// `brain room cancel <id>`.
fn cancel(h: &Home, id: &str) -> Output {
    brain_in(h, UTC, T, &["room", "cancel", id], &[])
}

fn cancelled(h: &Home, id: &str) {
    let out = cancel(h, id);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("cancelled {id}\n")
    );
}

fn cancel_refused(h: &Home, id: &str) -> String {
    let out = cancel(h, id);
    assert_eq!(out.status.code(), Some(1), "cancel {id} should fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_cancelled_post_is_never_posted() {
    let h = home();
    let first = hold(&h, "the pelicans are fed", T1, &[]);
    let second = hold(&h, "the kiln is hot", T1, &[]);
    cancelled(&h, &first);
    with_vault_away(&h, || cancelled(&h, &second));
    assert_eq!(held(&h), Vec::<String>::new());
    let d = daemon_at(&h, DUE, &[]);
    witness(&h, &d, "a look after");
    assert_eq!(posts(&h, "squads"), Vec::<String>::new());
}

#[test]
fn cancelling_after_it_was_posted_says_so() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let file = data(&h).join("room-scheduled").join(format!("{id}.json"));
    let kept = fs::read(&file).unwrap();
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    d.kill();
    assert!(cancel_refused(&h, &id).contains("already posted"));
    fs::write(&file, &kept).unwrap();
    assert!(cancel_refused(&h, &id).contains("already posted"));
    assert_eq!(held(&h), Vec::<String>::new());
}

/// With no held file to say when it was due, a post is looked for from a day before its id was made:
/// none is older than the id it carries. An id that says no time is looked for in every post.
#[test]
fn a_post_with_no_held_file_is_looked_for_from_a_day_before_its_id() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    fs::remove_file(data(&h).join("room-scheduled").join(format!("{id}.json"))).unwrap();
    let squads = vault(&h).join("rooms/squads");
    fs::create_dir_all(&squads).unwrap();
    let post = |at: &str, id: &str| {
        let text = format!("---\nauthor: ana\nscheduled_id: {id}\n---\nthe pelicans are fed\n");
        fs::write(squads.join(format!("{at}-p.md")), text).unwrap();
    };
    // The id was made at `T`.
    post("20261125T075959Z", &id);
    let said = cancel_refused(&h, &id);
    assert!(said.contains("none was posted"), "{said}");
    post("20261125T080000Z", &id);
    let said = cancel_refused(&h, &id);
    assert!(said.contains("already posted"), "{said}");
    post("20200101T000000Z", "kept-by-hand");
    let said = cancel_refused(&h, "kept-by-hand");
    assert!(said.contains("already posted"), "{said}");
}

#[test]
fn cancelling_an_unknown_id_is_an_error() {
    let h = home();
    let said = cancel_refused(&h, "01a2c0de-0000-7000-8000-000000000000");
    assert!(said.contains("no post"), "{said}");
    fs::write(data(&h).join("x.json"), "{}").unwrap();
    for id in ["../x", ".x", "a/x", "a\\x", "C:x"] {
        let said = cancel_refused(&h, id);
        assert!(said.contains("is not the id of a held post"), "{said}");
    }
    assert!(data(&h).join("x.json").exists());
}

#[test]
fn an_unreadable_held_file_is_cancelled_by_the_name_scheduled_shows() {
    let h = home();
    fs::create_dir_all(data(&h).join("room-scheduled")).unwrap();
    fs::write(data(&h).join("room-scheduled/x.json"), "{").unwrap();
    assert!(ok(&h, &["room", "scheduled"]).contains("x.json  unreadable"));
    cancelled(&h, "x.json");
    assert_eq!(held(&h), Vec::<String>::new());
    // Put back, so a refusal that took it would be seen. Only the one `.json` the listing adds
    // comes off, and nothing outside the folder is a held post.
    fs::write(data(&h).join("room-scheduled/x.json"), "{").unwrap();
    let said = cancel_refused(&h, "x.json.json");
    assert!(said.contains("no post x.json is held"), "{said}");
    let said = cancel_refused(&h, "../x.json");
    assert!(said.contains("is not the id of a held post"), "{said}");
    assert_eq!(held(&h), vec!["x.json"]);
}

#[test]
fn a_held_file_copied_by_hand_can_be_cancelled() {
    let h = home();
    fs::create_dir_all(data(&h).join("room-scheduled")).unwrap();
    fs::write(data(&h).join("room-scheduled/x copy.json"), "{").unwrap();
    assert!(ok(&h, &["room", "scheduled"]).contains("x copy.json  unreadable"));
    cancelled(&h, "x copy.json");
    assert_eq!(held(&h), Vec::<String>::new());
}

#[test]
fn cancel_waits_for_the_daemon_s_lock() {
    let h = home();
    let id = hold(&h, "the pelicans are fed", T1, &[]);
    let lock = brain_platform::fs::Lock::acquire(&data(&h).join("room-scheduled.lock")).unwrap();
    let mut c = h.command();
    c.current_dir(h.vault.path())
        .args(["--now", T, "room", "cancel", &id])
        .stdout(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(child.try_wait().unwrap().is_none(), "cancel did not wait");
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("cancelled {id}\n")
    );
}

#[test]
fn a_copy_alone_is_not_already_posted() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    let id = hold(
        &h,
        "For bo: the Zorblat Widgets proofs",
        T1,
        &["--as", "ana", "--room", "ops"],
    );
    guard_ops(&h);
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "lane-bo", "proofs");
    d.kill();
    cancelled(&h, &id);
    assert_eq!(held(&h), Vec::<String>::new());
}

// Not a reply.

/// ana and bo each read their own lane room, and bo asks ana in bo's: the ask is copied to
/// lane-ana, which ana does not read again.
fn bo_asks_ana(h: &Home) {
    ok(h, &["unread-asks", "tick"]);
    reads(h, "lane-ana", "ana", T);
    reads(h, "lane-bo", "bo", T);
    ok_in(
        h,
        UTC,
        "2026-11-26T08:05:00Z",
        &[
            "room",
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "For ana: are the proofs ready?",
        ],
    );
}

/// The slips a tick three hours after the ask raises for ana: what ana owes.
fn ana_owes(h: &Home) -> usize {
    ok_in(h, UTC, "2026-11-26T11:00:00Z", &["unread-asks", "tick"]);
    files(&vault(h).join("rooms"))
        .iter()
        .map(|f| fs::read_to_string(vault(h).join("rooms").join(f)).unwrap())
        .filter(|p| p.contains("slip_of: ") && p.lines().any(|l| l == "owes: ana"))
        .count()
}

#[test]
fn a_scheduled_post_answers_no_ask() {
    let h = home();
    hold(
        &h,
        "For bo: the proofs are ready",
        T1,
        &["--as", "ana", "--room", "lane-ana"],
    );
    bo_asks_ana(&h);
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "lane-ana", "the proofs are ready");
    d.kill();
    assert_eq!(ana_owes(&h), 1);
    // Control: the same words posted by ana after the ask answer it.
    let h = home();
    bo_asks_ana(&h);
    ok_in(
        &h,
        UTC,
        "2026-11-26T08:30:00Z",
        &[
            "room",
            "post",
            "--room",
            "lane-ana",
            "--as",
            "ana",
            "For bo: the proofs are ready",
        ],
    );
    assert_eq!(ana_owes(&h), 0);
}

// Replacing a post.

#[test]
fn held_post_keeps_replaces_and_old_held_file_still_parses() {
    let h = home();
    let out = ok(&h, &["room", "post", "plan one", "--as", "ana"]);
    let old = out.lines().next().unwrap();
    let id = hold(&h, "plan two", T1, &["--as", "ana", "--replaces", old]);
    let name = format!("{id}.json");
    assert_eq!(held_json(&h, &name)["replaces"], old);
    // As a brain from before `replaces` wrote it.
    let before = hold(&h, "the kiln is hot", T1, &[]);
    let file = data(&h)
        .join("room-scheduled")
        .join(format!("{before}.json"));
    let mut json = held_json(&h, &format!("{before}.json"));
    json.as_object_mut().unwrap().remove("replaces").unwrap();
    fs::write(&file, json.to_string()).unwrap();
    let d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "plan two");
    wait_for_post(&h, &d, "squads", "kiln");
    let two = &posts_with(&h, "squads", "plan two")[0];
    let line = format!("supersedes: {old}");
    assert!(two.lines().any(|l| l == line), "{two}");
    let kiln = &posts_with(&h, "squads", "kiln")[0];
    assert!(!kiln.contains("supersedes"), "{kiln}");
    let shown = ok(&h, &["room", "read"]);
    assert!(shown.contains(&format!("overtaken by {id}")), "{shown}");
}

/// Its id is minted when it is held, before that of a post made while it waits.
#[test]
fn a_held_post_overtakes_a_replacement_posted_while_it_waited() {
    let h = home();
    let out = ok(&h, &["room", "post", "plan one", "--as", "ana"]);
    let old = out.lines().next().unwrap();
    let id = hold(&h, "plan three", T1, &["--as", "ana", "--replaces", old]);
    let two = ["room", "post", "plan two", "--as", "ana", "--replaces", old];
    ok_in(&h, UTC, "2026-11-26T08:30:00Z", &two);
    let mut d = daemon_at(&h, DUE, &[]);
    wait_for_post(&h, &d, "squads", "plan three");
    d.kill();
    let shown = ok(&h, &["room", "read"]);
    assert!(shown.contains(&format!("overtaken by {id}")), "{shown}");
    h.run(&["index"]);
    let found = h.json(&["search", "--json", "--rooms", "plan one"]);
    let hits = found["hits"].as_array().unwrap();
    let path = |word: &str| {
        let hit = hits
            .iter()
            .find(|x| x["path"].as_str().unwrap().contains(word));
        hit.unwrap_or_else(|| panic!("{found}"))
    };
    assert_eq!(
        path("plan-one")["overtaken_by"],
        path("plan-three")["path"],
        "{found}"
    );
}
