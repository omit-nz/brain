//! A room post held for a time: in brain's data folder, never the vault, and posted by the daemon
//! once it is due. The held files are written here as `brain work block` leaves them. Every name
//! here is made up.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::Home;
use super::daemon::{Daemon, until};

/// The time every command but the daemon's runs at.
const T: &str = "2026-11-26T08:00:00Z";
/// An hour after `T`.
const T1: &str = "2026-11-26T09:00:00Z";
const UTC: &str = "UTC";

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
    try_held_json(h, name).unwrap()
}

/// `None` while it cannot be read: the daemon may be replacing it, which on Windows refuses a read.
fn try_held_json(h: &Home, name: &str) -> Option<Value> {
    let text = fs::read_to_string(data(h).join("room-scheduled").join(name)).ok()?;
    serde_json::from_str(&text).ok()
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

// Posting: the daemon looks every 100 ms here, and every absence waits for a witness first.

/// Three minutes after `T1`: due, and not late.
const DUE: &str = "2026-11-26T09:03:00Z";
const EVERY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100");
/// A posted post's held file is removed after it: this wide gap makes a test that reads the held
/// folder as soon as it sees the post fail every time, not once in a while.
const REMOVE_GAP: (&str, &str) = ("BRAIN_TEST_HELD_REMOVE_MS", "500");

/// A daemon whose clock stands at `now`, in UTC, looking for due posts every 100 ms, and slow to
/// remove a posted post's held file.
fn daemon_at(h: &Home, now: &str) -> Daemon {
    let env = [EVERY, REMOVE_GAP, ("TZ", UTC), ("BRAIN_TEST_EMBEDDER", "1")];
    Daemon::start_at(h, now, &env)
}

/// A post by `author` into `room`, held for `at` in the vault at `root`; its id.
fn hold_in(h: &Home, root: &Path, author: &str, room: &str, text: &str, at: &str) -> String {
    let id = uuid::Uuid::now_v7().to_string();
    let mark = fs::read_to_string(root.join(".brain")).unwrap();
    let held = json!({
        "id": id,
        "room": room,
        "author": author,
        "title": null,
        "text": text,
        "at": at,
        "vault": mark.split('"').nth(1).unwrap(),
        "room_existed": root.join("rooms").join(room).is_dir(),
        "error": null,
    });
    put_held(h, &id, held.to_string().as_bytes());
    id
}

/// The held file of `id`, renamed into place as brain writes it, so no look meets half a file.
fn put_held(h: &Home, id: &str, bytes: &[u8]) {
    let dir = data(h).join("room-scheduled");
    fs::create_dir_all(&dir).unwrap();
    let part = dir.join(format!(".{id}"));
    fs::write(&part, bytes).unwrap();
    fs::rename(part, dir.join(format!("{id}.json"))).unwrap();
}

fn hold(h: &Home, room: &str, text: &str, at: &str) -> String {
    hold_in(h, &vault(h), "ana", room, text, at)
}

/// The posts in `room` of the vault at `root`, as text, oldest first; not a writer's temporary
/// file, which starts with a dot.
fn posts_at(root: &Path, room: &str) -> Vec<String> {
    let dir = root.join("rooms").join(room);
    files(&dir)
        .iter()
        .filter(|name| !name.starts_with('.'))
        .filter_map(|name| fs::read_to_string(dir.join(name)).ok())
        .collect()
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
/// It is due after `T1`, so every post held for `T1` is looked at before it.
fn witness(h: &Home, d: &Daemon, word: &str) {
    hold(h, "witness", word, DUE);
    wait_for_post(h, d, "witness", word);
}

/// Waits until the daemon has said `words`: its stderr is read on another thread, so a file it
/// wrote can be seen before the line it said first.
fn wait_said(d: &Daemon, words: &str) {
    until(
        &format!("{words:?} on stderr"),
        || d.stderr().contains(words),
        || d.stderr(),
    );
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

#[test]
fn a_due_post_is_written_once_and_the_held_file_goes() {
    let h = home();
    let id = hold(&h, "squads", "the pelicans are fed", T1);
    let d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    witness(&h, &d, "first look after");
    let all = posts(&h, "squads");
    assert_eq!(all.len(), 1, "{all:?}");
    let post = &all[0];
    for line in [
        "author: ana (scheduled)",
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
    hold(&h, "squads", "the pelicans are fed", "2026-11-26T12:00:00Z");
    hold(&h, "squads", "the kiln is hot", T1);
    let d = daemon_at(&h, DUE);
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
    hold(
        &h,
        "squads",
        "For ana: the pelicans are fed\nthen the kiln",
        T1,
    );
    let d = daemon_at(&h, "2026-11-26T17:00:00Z");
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
    hold(&h, "squads", "For ana: feed the pelicans", T1);
    let mut d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "squads", "pelicans");
    d.kill();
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
    hold(&h, "ops", "For ana: stretch", T1);
    let d = daemon_at(&h, DUE);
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
    hold(&h, "ops", "For bo: the kiln", T1);
    let mut d = daemon_at(&h, DUE);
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
    let id = hold(&h, "squads", "the pelicans are fed", T1);
    fs::create_dir_all(data(&h)).unwrap();
    let lock = brain_platform::fs::Lock::acquire(&data(&h).join("room-scheduled.lock")).unwrap();
    let d = daemon_at(&h, DUE);
    d.wait_for_passes(1);
    // Into a Trash, which the daemon never follows a folder into: it waits for the vault.
    let away = super::daemon::trash(&h).join("v");
    fs::rename(vault(&h), &away).unwrap();
    drop(lock);
    let file = format!("{id}.json");
    until(
        "the error to be stored",
        || try_held_json(&h, &file).is_some_and(|f| f["error"] == "the vault is missing"),
        || d.stderr(),
    );
    assert!(
        !vault(&h).exists(),
        "something was made where the vault was"
    );
    fs::rename(&away, vault(&h)).unwrap();
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    witness(&h, &d, "a later look");
    assert_eq!(posts_with(&h, "squads", "pelicans").len(), 1);
}

#[test]
fn a_removed_room_stays_removed() {
    let h = home();
    ok(&h, &["room", "post", "--room", "ops", "the ops room"]);
    hold(&h, "ops", "the pelicans are fed", T1);
    fs::remove_dir_all(vault(&h).join("rooms/ops")).unwrap();
    hold(&h, "squads", "the kiln is hot", "2026-11-26T09:01:00Z");
    let d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "squads", "kiln");
    wait_said(&d, "its room is gone");
    witness(&h, &d, "a second look");
    assert!(!vault(&h).join("rooms/ops").exists());
    let said = d.stderr().matches("its room is gone").count();
    assert_eq!(said, 1, "{}", d.stderr());
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("(its room is gone)"), "{listed}");
}

#[test]
fn another_vault_leaves_it_held() {
    let h = home();
    let first = hold(&h, "squads", "the pelicans are fed", T1);
    let other = h.vault.path().join("other");
    fs::create_dir_all(&other).unwrap();
    h.init_at(&other);
    h.run(&["index"]);
    hold_in(&h, &other, "ana", "squads", "the kiln is hot", T1);
    let d = daemon_at(&h, DUE);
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
    let waits = format!("held post {first} waits for vault ");
    wait_said(&d, &waits);
    let said = d.stderr();
    assert_eq!(said.matches(&waits).count(), 1, "{said}");
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("(waits for vault "), "{listed}");
}

/// `witness` for a daemon serving the vault at `root`.
fn witness_at(h: &Home, d: &Daemon, root: &Path) {
    hold_in(h, root, "ana", "witness", "a later look", DUE);
    until(
        "the witness",
        || !posts_at(root, "witness").is_empty(),
        || d.stderr(),
    );
}

#[test]
fn a_held_file_put_back_is_not_posted_again() {
    let h = home();
    let id = hold(&h, "squads", "the pelicans are fed", T1);
    let file = data(&h).join("room-scheduled").join(format!("{id}.json"));
    let kept = fs::read(&file).unwrap();
    let d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "squads", "pelicans");
    until("the held file to go", || held(&h).is_empty(), || d.stderr());
    put_held(&h, &id, &kept);
    until(
        "the held file to go again",
        || held(&h).is_empty(),
        || d.stderr(),
    );
    assert_eq!(posts_with(&h, "squads", "pelicans").len(), 1);
}

/// Lists a made up client. No room is guarded but `elsewhere`.
fn list_a_client(h: &Home) -> PathBuf {
    let list = h.home.path().join("clients/one/names.txt");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&list, "Zorblat Widgets\n").unwrap();
    fs::write(
        h.home.path().join("config/rooms-guard.toml"),
        format!(
            "guarded = ['elsewhere']\nnames_lists = ['{}']\n",
            list.display()
        ),
    )
    .unwrap();
    list
}

/// The post was held before the client was listed, so only the daemon can refuse it: into no
/// room, guarded or not, and into no addressee's.
#[test]
fn a_held_post_naming_a_client_listed_since_goes_nowhere() {
    for (author, room, text) in [
        ("ana", "ops", "For bo: the Zorblat-Widgets proofs"),
        ("Zorblat Widgets", "ops", "For bo: the proofs"),
        ("ana", "zorblat-widgets", "For bo: the proofs"),
    ] {
        let h = home();
        reads(&h, "lane-bo", "bo", T);
        let id = hold_in(&h, &vault(&h), author, room, text, T1);
        list_a_client(&h);
        let d = daemon_at(&h, DUE);
        wait_said(&d, &id);
        witness(&h, &d, "first look");
        witness(&h, &d, "second look");
        assert_eq!(posts(&h, room), Vec::<String>::new());
        assert_eq!(posts_with(&h, "lane-bo", "proofs"), Vec::<String>::new());
        let error = held_json(&h, &format!("{id}.json"))["error"].to_string();
        assert!(error.contains("refused: names a client in"), "{error}");
        let said = d.stderr();
        let said: Vec<&str> = said.lines().filter(|l| l.contains(&id)).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            !said[0].to_lowercase().contains("zorblat"),
            "it repeats the name: {}",
            said[0]
        );
    }
}

#[test]
fn a_held_post_goes_nowhere_while_the_list_cannot_be_read() {
    let h = home();
    let id = hold(&h, "ops", "the proofs", T1);
    let list = list_a_client(&h);
    let names = fs::read(&list).unwrap();
    fs::remove_file(&list).unwrap();
    let d = daemon_at(&h, DUE);
    let file = format!("{id}.json");
    until(
        "the refusal to be stored",
        || {
            try_held_json(&h, &file).is_some_and(|f| {
                f["error"]
                    .to_string()
                    .contains("is missing, empty or unreadable")
            })
        },
        || d.stderr(),
    );
    assert_eq!(posts(&h, "ops"), Vec::<String>::new());
    // Control: with the list back it is posted.
    fs::write(&list, names).unwrap();
    wait_for_post(&h, &d, "ops", "proofs");
}

/// Makes the room `ops`, and lets nothing be written in it. False where this user can anyway.
#[cfg(unix)]
fn shut_ops(h: &Home) -> bool {
    use std::os::unix::fs::PermissionsExt;
    ok(h, &["room", "post", "--room", "ops", "the ops room"]);
    let ops = vault(h).join("rooms/ops");
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(ops.join("probe"), "x").is_ok() {
        println!("skipped: this user writes a folder with no write permission");
        open_ops(h);
        return false;
    }
    true
}

#[cfg(unix)]
fn open_ops(h: &Home) {
    use std::os::unix::fs::PermissionsExt;
    let ops = vault(h).join("rooms/ops");
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_failed_original_neither_loses_nor_repeats_a_copy_and_is_said_once() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    if !shut_ops(&h) {
        return;
    }
    let id = hold(&h, "ops", "For bo: the proofs", T1);
    let d = daemon_at(&h, DUE);
    wait_said(&d, &format!("scheduled post {id}"));
    witness(&h, &d, "first look");
    witness(&h, &d, "second look");
    witness(&h, &d, "third look");
    open_ops(&h);
    let copies = posts_with(&h, "lane-bo", "proofs");
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(
        copies[0].contains(&format!("copy_of: {id}")),
        "{}",
        copies[0]
    );
    let stderr = d.stderr();
    let said = stderr.matches(&format!("scheduled post {id}")).count();
    assert_eq!(said, 1, "{stderr}");
    assert!(stderr.contains("writing a post in rooms/ops: "), "{stderr}");
    assert!(!stderr.contains(".md"), "{stderr}");
    wait_for_post(&h, &d, "ops", "proofs");
    witness(&h, &d, "a look after");
    assert_eq!(posts_with(&h, "lane-bo", "proofs").len(), 1);
}

#[test]
fn a_copy_that_fails_is_said_when_its_original_posts() {
    let h = home();
    reads(&h, "lane-bo", "bo", T);
    hold(&h, "ops", "For bo: the proofs", T1);
    fs::remove_dir_all(vault(&h).join("rooms/lane-bo")).unwrap();
    let d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "ops", "proofs");
    wait_said(&d, "not copied to lane-bo: its room is gone");
    witness(&h, &d, "a later look");
    let said = d
        .stderr()
        .matches("not copied to lane-bo: its room is gone")
        .count();
    assert_eq!(said, 1, "{}", d.stderr());
}

#[test]
fn a_held_file_that_cannot_be_read_stops_nothing() {
    let h = home();
    hold(&h, "squads", "the pelicans are fed", T1);
    fs::write(data(&h).join("room-scheduled/x.json"), "{").unwrap();
    let d = daemon_at(&h, DUE);
    wait_for_post(&h, &d, "squads", "pelicans");
    wait_said(&d, "held post x.json cannot be read");
    witness(&h, &d, "a later look");
    let said = d.stderr();
    assert_eq!(
        said.matches("held post x.json cannot be read").count(),
        1,
        "{said}"
    );
    let listed = ok(&h, &["room", "scheduled"]);
    assert!(listed.contains("x.json  unreadable: "), "{listed}");
    // Taken back by the name the list shows.
    ok(&h, &["room", "cancel", "x.json"]);
    assert_eq!(ok(&h, &["room", "scheduled"]), "nothing held\n");
}

#[test]
fn a_held_file_under_another_name_is_not_posted() {
    let h = home();
    let id = hold(&h, "squads", "the pelicans are fed", T1);
    let dir = data(&h).join("room-scheduled");
    fs::copy(dir.join(format!("{id}.json")), dir.join("copy.json")).unwrap();
    fs::remove_file(dir.join(format!("{id}.json"))).unwrap();
    let d = daemon_at(&h, DUE);
    wait_said(&d, "its name is not the id it holds");
    witness(&h, &d, "a look after");
    assert_eq!(posts(&h, "squads"), Vec::<String>::new());
}

// Not a reply.

/// ana and bo each read their own lane room, and bo asks ana in bo's: the ask is copied to
/// lane-ana, which ana does not read again.
fn bo_asks_ana(h: &Home) {
    ok(h, &["slips", "tick"]);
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
    ok_in(h, UTC, "2026-11-26T11:00:00Z", &["slips", "tick"]);
    files(&vault(h).join("rooms"))
        .iter()
        .map(|f| fs::read_to_string(vault(h).join("rooms").join(f)).unwrap())
        .filter(|p| p.contains("slip_of: ") && p.lines().any(|l| l == "owes: ana"))
        .count()
}

#[test]
fn a_scheduled_post_answers_no_ask() {
    let h = home();
    hold(&h, "lane-ana", "For bo: the proofs are ready", T1);
    bo_asks_ana(&h);
    let mut d = daemon_at(&h, DUE);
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

#[test]
fn held_posts_are_listed_soonest_first_and_cancelled_by_id() {
    let h = home();
    let later = hold(&h, "ops", "the kiln is hot", "2026-11-26T10:00:00Z");
    let sooner = hold(&h, "squads", "the pelicans are fed", T1);
    let listed = ok(&h, &["room", "scheduled"]);
    let lines: Vec<&str> = listed.lines().collect();
    assert_eq!(
        lines,
        [
            format!("{sooner}  2026-11-26 09:00 +00:00  squads  ana  the pelicans are fed"),
            format!("{later}  2026-11-26 10:00 +00:00  ops  ana  the kiln is hot"),
        ]
    );
    let ops = ok(&h, &["room", "scheduled", "--room", "ops", "--json"]);
    let ops: Value = serde_json::from_str(&ops).unwrap();
    assert_eq!(ops.as_array().unwrap().len(), 1);
    assert_eq!(ops[0]["id"], later.as_str());
    assert_eq!(
        ok(&h, &["room", "cancel", &sooner]),
        format!("cancelled {sooner}\n")
    );
    assert_eq!(held(&h), [format!("{later}.json")]);
    let again = brain_in(&h, UTC, T, &["room", "cancel", &sooner], &[]);
    assert_eq!(again.status.code(), Some(1));
}
