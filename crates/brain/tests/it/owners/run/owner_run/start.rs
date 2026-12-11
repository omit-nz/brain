//! Starting owners: the check `brain owner-start` reports, the daemon's owners thread, hops and
//! a post addressed to an owner.

use super::*;

impl Run {
    /// What `brain owner-start <room>` found, at `at` when given; a `Go` detaches a run.
    fn start_in(&self, room: &str, at: Option<&str>) -> String {
        let mut c = self.h.command();
        c.args(["owner-start", room]);
        if let Some(at) = at {
            c.args(["--now", at]);
        }
        let out = c.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn start(&self) -> String {
        self.start_in("app", None)
    }

    /// Waits for room app's `n`th run to end, and says how it ended.
    fn finished(&self, n: usize) -> String {
        until(
            &format!("run {n} ended"),
            || self.rows().len() >= n && self.how() != "running",
            || format!("{:?}", self.rows()),
        );
        self.how()
    }

    /// A daemon whose owners thread checks every room each `backstop_ms`.
    fn daemon(&self, backstop_ms: &str) -> Daemon {
        let d = Daemon::start_with(&self.h, &[("BRAIN_TEST_OWNERS_BACKSTOP_MS", backstop_ms)]);
        d.wait_for_passes(1);
        d
    }

    /// Posts `text` until a new run row is there: a file event can be lost under load, and the
    /// next post's event is not.
    fn post_until_started(&self, d: &Daemon, text: &str) {
        let before = self.rows().len();
        for _ in 0..6 {
            self.post(text);
            let posted = Instant::now();
            while posted.elapsed() < Duration::from_secs(5) {
                if self.rows().len() > before {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        panic!("no run started:\n{}", d.stderr());
    }

    /// The stand-in reads the room, says so in `waiting`, then waits for `open_gate`.
    fn gated(&self) {
        let gate = self.out().join("gate");
        fs::write(
            self.out().join("script"),
            format!(
                "touch '{}'\nuntil [ -e '{}' ]; do sleep 0.1; done\n",
                self.out().join("waiting").display(),
                gate.display()
            ),
        )
        .unwrap();
        self.does("script");
    }

    /// The stand-in fails without reading the room, so its posts stay unseen.
    fn fails_unread(&self) {
        let script = format!(
            "#!/bin/sh\ntouch '{}/started'\nexit 3\n",
            self.out().display()
        );
        fs::write(self.agent(), script).unwrap();
    }

    fn open_gate(&self) {
        fs::write(self.out().join("gate"), "").unwrap();
    }

    fn post_as(&self, room: &str, author: &str, text: &str) -> String {
        self.h
            .run(&["room", "post", "--room", room, "--as", author, text])
    }

    /// The newest post in room app, rewritten by `edit`.
    fn rewrite_last(&self, edit: impl Fn(&str) -> String) {
        let dir = self.h.vault.path().join("rooms/app");
        let mut names: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        let last = names.last().unwrap();
        let text = fs::read_to_string(last).unwrap();
        fs::write(last, edit(&text)).unwrap();
    }

    fn insert_runs(&self, how: &str, at: jiff::Timestamp, n: usize) {
        brain_index::activity::Activity::open(&data(&self.h).join("activity.db")).unwrap();
        let db = self.activity();
        for _ in 0..n {
            db.execute(
                "INSERT INTO runs(room, started, how, listed) VALUES ('app', ?1, ?2, 'x')",
                [&at.to_string(), how],
            )
            .unwrap();
        }
    }
}

fn set_owners(h: &Home, on: bool) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let (from, to) = if on {
        ("enabled = false", "enabled = true")
    } else {
        ("enabled = true", "enabled = false")
    };
    fs::write(&path, config.replace(from, to)).unwrap();
}

/// Every file under the readers folder, with its bytes.
fn readers(h: &Home) -> BTreeMap<PathBuf, Vec<u8>> {
    let Ok(entries) = fs::read_dir(data(h).join("room-readers")) else {
        return BTreeMap::new();
    };
    entries
        .map(|e| e.unwrap().path())
        .map(|p| (p.clone(), fs::read(&p).unwrap()))
        .collect()
}

fn holder_file(h: &Home, room: &str, reader: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("{room}\0{reader}").as_bytes());
    let key: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    data(h).join("room-readers").join(format!("{key}.watch"))
}

fn ago(secs: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(now().as_second() - secs).unwrap()
}

#[test]
fn a_post_in_an_owned_room_starts_the_command() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    let d = r.daemon("600000");
    r.post_until_started(&d, "please tidy the readme");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn the_check_marks_nothing_seen() {
    let r = Run::ready();
    r.does("unread");
    let before = readers(&r.h);
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "unseen");
    assert_eq!(readers(&r.h), before);
}

#[test]
fn with_owners_off_a_post_starts_nothing() {
    let r = Run::ready();
    set_owners(&r.h, false);
    assert_eq!(r.start(), "Off");
    let d = r.daemon("600000");
    r.post("and another");
    a_while();
    a_while();
    assert!(r.rows().is_empty(), "{:?}", r.rows());
    set_owners(&r.h, true);
    r.post_until_started(&d, "now with owners on");
}

#[test]
fn turning_owners_off_while_the_daemon_runs_stops_starts() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    let d = r.daemon("600000");
    set_owners(&r.h, false);
    r.post("while off");
    a_while();
    a_while();
    assert_eq!(r.start(), "Off");
    assert!(r.rows().is_empty(), "{:?}", r.rows());
    set_owners(&r.h, true);
    r.post_until_started(&d, "on again");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn turning_owners_on_while_the_daemon_runs_starts_them() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    set_owners(&r.h, false);
    let d = r.daemon("600000");
    set_owners(&r.h, true);
    r.post_until_started(&d, "go");
}

#[test]
fn with_owners_off_a_post_for_an_owner_is_routed_as_today() {
    let r = Run::new();
    set_owners(&r.h, false);
    seed_owner(&r.h, "site", "bob", "bob");
    let then = ago(3 * 3600).to_string();
    r.h.run(&[
        "--now", &then, "room", "post", "--room", "other", "--as", "bob", "up",
    ]);
    r.h.run(&[
        "--now", &then, "room", "new", "--room", "other", "--as", "bob",
    ]);
    let out =
        r.h.brain()
            .args([
                "room",
                "post",
                "--room",
                "app",
                "--as",
                "ana",
                "For bob: the export",
            ])
            .output()
            .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("bob has read nothing since"), "{err}");
}

#[test]
fn a_post_for_an_owner_from_another_room_is_never_refused_and_its_copy_starts_it() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    // As the yes leaves it.
    let app = r.h.vault.path().join("rooms/app");
    fs::create_dir_all(&app).unwrap();
    let copies = || fs::read_dir(&app).unwrap().count();
    r.post_as("site", "ana", "For builder: the readme needs a line");
    assert_eq!(copies(), 1);
    // Reads three hours old under the owner's name refuse nothing either.
    let then = ago(3 * 3600).to_string();
    r.h.run(&[
        "--now", &then, "room", "post", "--room", "other", "--as", "builder", "up",
    ]);
    r.h.run(&[
        "--now", &then, "room", "new", "--room", "other", "--as", "builder",
    ]);
    r.post_as("site", "ana", "For builder: and one more");
    assert_eq!(copies(), 2);
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn posts_from_before_the_yes_start_nothing() {
    let r = Run::new();
    let then = ago(3600).to_string();
    r.h.run(&[
        "--now", &then, "room", "post", "--room", "app", "--as", "ana", "early",
    ]);
    r.own(&r.top.clone(), &[]);
    assert_eq!(r.start(), "Nothing");
    r.post("after the yes");
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn a_post_with_a_hop_starts_nothing() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    let hop =
        r.h.brain()
            .env("BRAIN_OWNER_HOP", "1")
            .args(["room", "post", "--room", "app", "--as", "ana", "from a run"])
            .output()
            .unwrap();
    assert!(hop.status.success(), "{hop:?}");
    assert_eq!(r.start(), "Nothing");
}

#[test]
fn the_owners_own_post_starts_nothing() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    r.post_as("app", "builder", "done");
    assert_eq!(r.start(), "Nothing");
}

#[test]
fn a_slip_starts_nothing() {
    let r = Run::ready();
    r.rewrite_last(|t| t.replacen("---\n", "---\nslip_of: an id\nowes: deck\n", 1));
    assert_eq!(r.start(), "Nothing");
}

#[test]
fn a_post_from_another_machine_starts_nothing() {
    let r = Run::ready();
    let machine = fs::read_to_string(data(&r.h).join("machine-id")).unwrap();
    let line = format!("machine: {}\n", machine.trim());
    r.rewrite_last(|t| {
        assert!(t.contains(&line), "{t}");
        t.replace(&line, "machine: another\n")
    });
    assert_eq!(r.start(), "Nothing");
}

#[test]
fn a_post_not_yet_readable_starts_nothing_until_it_reads() {
    let r = Run::ready();
    let dir = r.h.vault.path().join("rooms/app");
    let post = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let whole = fs::read_to_string(&post).unwrap();
    fs::write(&post, &whole[..whole.len() / 3]).unwrap();
    assert_eq!(r.start(), "Nothing");
    fs::write(&post, whole).unwrap();
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn a_post_while_a_live_listener_holds_the_room_starts_nothing() {
    let r = Run::ready();
    let at = holder_file(&r.h, "app", "builder");
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(&at, "session:s1").unwrap();
    let listener = Lock::acquire(&data(&r.h).join("push/s1.lock")).unwrap();
    assert_eq!(r.start(), "Held");
    drop(listener);
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn a_brain_room_watch_token_does_not_block_a_start() {
    let r = Run::ready();
    let at = holder_file(&r.h, "app", "builder");
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(&at, "0193e0a2-7c1d-7000-8000-000000000000").unwrap();
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn a_check_while_a_run_holds_the_room_returns_held() {
    let r = Run::ready();
    let held = r.lock("app.run.lock");
    assert_eq!(r.start(), "Held");
    a_while();
    assert!(r.rows().is_empty(), "{:?}", r.rows());
    drop(held);
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(1), "done");
}

#[test]
fn with_both_slots_held_a_check_starts_no_process() {
    let r = Run::ready();
    let _held = (r.lock("slot-0.lock"), r.lock("slot-1.lock"));
    assert_eq!(r.start(), "NoSlot");
    a_while();
    assert!(r.rows().is_empty(), "{:?}", r.rows());
    assert!(!r.ran());
}

#[test]
fn a_declaration_not_yet_said_yes_to_starts_nothing() {
    let r = Run::new();
    let (held, _gate) = held(&r.h, 0);
    let d = daemon(&r.h, &held);
    queued(&mut Mcp::start(&r.h), declaration("app", &r.top));
    until("the window", || shown(&r.h).len() == 1, || d.stderr());
    r.post("go");
    assert_eq!(r.start(), "Nothing");
    a_while();
    assert!(r.rows().is_empty(), "{:?}", r.rows());
}

#[test]
fn a_changed_declaration_runs_the_old_one_until_its_yes() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    let next = r.out().join("next");
    fs::write(
        &next,
        format!(
            "#!/bin/sh\ntouch '{}/new'\n'{}' room new --room app --as builder > /dev/null\n",
            r.out().display(),
            crate::built().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&next, fs::Permissions::from_mode(0o755)).unwrap();
    let (held, gate) = held(&r.h, 0);
    let d = daemon(&r.h, &held);
    let mut args = declaration("app", &r.top);
    args["start"] = json!([next]);
    queued(&mut Mcp::start(&r.h), args);
    until("the window", || shown(&r.h).len() == 1, || d.stderr());
    r.post_until_started(&d, "first");
    assert_eq!(r.finished(1), "done");
    assert!(!r.out().join("new").exists());
    release(&gate);
    until(
        "the new one stored",
        || owners(&r.h)[0].start[0] == next.to_string_lossy(),
        || d.stderr(),
    );
    r.post_until_started(&d, "second");
    until(
        "the new one ran",
        || r.out().join("new").exists(),
        || d.stderr(),
    );
}

#[test]
fn a_post_during_a_run_starts_the_next_run_when_it_ends() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    r.gated();
    let d = r.daemon("600000");
    r.post_until_started(&d, "first");
    let read = r.out().join("waiting");
    until(
        "the first run read the room",
        || read.exists(),
        || d.stderr(),
    );
    r.post("during it");
    a_while();
    r.open_gate();
    assert_eq!(r.finished(2), "done");
    assert_eq!(r.rows()[0].0, "done");
}

#[test]
fn five_posts_at_once_start_one_run() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    for i in 0..5 {
        r.post(&format!("post {i}"));
    }
    let d = r.daemon("600000");
    until("a run", || r.ran(), || d.stderr());
    assert_eq!(r.finished(1), "done");
    a_while();
    a_while();
    assert_eq!(r.rows().len(), 1, "{:?}", r.rows());
    assert_eq!(r.read("ran").lines().count(), 1);
}

#[test]
fn a_third_run_starts_when_a_slot_frees() {
    let r = Run::ready();
    let _daemon = daemon_lock(&r.h);
    let wait = r.out().join("wait");
    fs::write(
        &wait,
        format!(
            "#!/bin/sh\nuntil [ -e '{}/gate' ]; do sleep 0.1; done\n",
            r.out().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wait, fs::Permissions::from_mode(0o755)).unwrap();
    let store = brain_index::store::Store::open(&data(&r.h)).unwrap();
    let mut runs = Vec::new();
    for (room, reader) in [("a", "ra"), ("b", "rb")] {
        store
            .set_owner(&brain_index::owners::Owner {
                room: room.into(),
                reader: reader.into(),
                name_key: reader.into(),
                folder: r.top.clone(),
                repo: r.top.join(".git"),
                start: vec![wait.to_string_lossy().into_owned()],
                env: Default::default(),
                declared: ago(60),
            })
            .unwrap();
        r.post_as(room, "ana", "go");
        let mut c = r.h.command();
        c.args(["owner-run", room])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        runs.push(c.spawn().unwrap());
    }
    let slots = |n| data(&r.h).join(format!("owners/slot-{n}.lock"));
    until(
        "both slots taken",
        || Lock::is_held(&slots(0)) && Lock::is_held(&slots(1)),
        String::new,
    );
    assert_eq!(r.start(), "NoSlot");
    r.open_gate();
    for mut run in runs {
        ended(&mut run, Duration::from_secs(60));
    }
    assert_eq!(r.finished(1), "done");
    assert!(r.ran());
}

#[test]
fn a_failed_run_starts_again_only_for_a_newer_post() {
    let r = Run::ready();
    r.fails_unread();
    r.owner_run();
    assert_eq!(r.how(), "failed");
    assert_eq!(r.start(), "SameAgain");
    r.agent_at(&r.agent());
    r.post("try again");
    assert_eq!(r.start(), "Go");
    assert_eq!(r.finished(2), "done");
}

#[test]
fn a_fourth_start_in_ten_minutes_waits_for_the_backstop() {
    let r = Run::ready();
    let first = ago(600 - 30);
    let window_end = first.as_second() + 600;
    r.insert_runs("done", first, 3);
    assert_eq!(r.start(), "Burst");
    let d = r.daemon("1000");
    // The start-up check came inside the window, so only a later check can start the run.
    assert!(now().as_second() < window_end, "{}", d.stderr());
    assert!(!r.ran(), "{}", d.stderr());
    while now().as_second() < window_end {
        std::thread::sleep(Duration::from_millis(100));
    }
    until("the backstop's run", || r.ran(), || d.stderr());
    assert_eq!(r.finished(4), "done");
    let started: String = r
        .activity()
        .query_row(
            "SELECT started FROM runs ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        started.parse::<jiff::Timestamp>().unwrap().as_second() >= window_end,
        "{started}"
    );
}

#[test]
fn over_the_days_limit_the_thread_starts_nothing_until_the_next_day() {
    let r = Run::ready();
    r.insert_runs("over_day", now(), 1);
    assert_eq!(r.start(), "OverDay");
    let tomorrow = jiff::Timestamp::from_second(now().as_second() + 24 * 3600)
        .unwrap()
        .to_string();
    assert_eq!(r.start_in("app", Some(&tomorrow)), "Go");
    // The run that Go detached checks again at the real time, and starts nothing.
    a_while();
    assert_eq!(r.rows().len(), 1, "{:?}", r.rows());
    assert!(!r.ran());
}

#[test]
fn a_second_owner_run_in_the_gap_redoes_nothing() {
    let r = Run::ready();
    r.fails_unread();
    r.owner_run();
    assert_eq!(r.rows(), [("failed".to_string(), Some(3))]);
    fs::remove_file(r.out().join("started")).unwrap();
    let out = r.owner_run();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(r.rows().len(), 1, "{:?}", r.rows());
    assert!(!r.out().join("started").exists());
}

#[test]
fn a_run_survives_a_daemon_restart_and_a_post_during_it_runs_next() {
    let r = Run::new();
    r.own(&r.top.clone(), &[]);
    r.gated();
    let d = r.daemon("500");
    r.post("go");
    let pid = r.pid("pid");
    until(
        "the first run read the room",
        || r.out().join("waiting").exists(),
        || d.stderr(),
    );
    r.post("during it");
    drop(d);
    let d = r.daemon("500");
    a_while();
    a_while();
    assert!(alive(pid), "{}", d.stderr());
    assert_eq!(r.rows().len(), 1, "{:?}", r.rows());
    assert_eq!(r.how(), "running");
    r.open_gate();
    assert_eq!(r.finished(2), "done");
    assert_eq!(r.rows()[0].0, "done");
}

#[test]
fn a_runs_post_through_room_post_carries_the_hop_without_the_env() {
    let r = Run::ready();
    seed_owner(&r.h, "site", "keeper", "keeper");
    fs::write(
        r.out().join("script"),
        format!(
            "env -u BRAIN_OWNER_HOP '{}' room post --room site --as builder 'For keeper: done' > /dev/null\n",
            crate::built().display()
        ),
    )
    .unwrap();
    r.does("script");
    r.owner_run();
    assert_eq!(r.how(), "done");
    let site = r.h.vault.path().join("rooms/site");
    let post = fs::read_dir(&site).unwrap().next().unwrap().unwrap().path();
    let text = fs::read_to_string(post).unwrap();
    assert!(text.contains("\nhop: \"1\"\n"), "{text}");
    assert_eq!(r.start_in("site", None), "Nothing");
}

#[test]
fn a_removal_leaves_a_run_in_flight_to_finish() {
    let r = Run::ready();
    r.gated();
    let mut run = r.spawned();
    r.pid("pid");
    let store = brain_index::store::Store::open(&data(&r.h)).unwrap();
    assert!(store.remove_owner("app").unwrap());
    r.open_gate();
    ended(&mut run, Duration::from_secs(60));
    assert_eq!(r.how(), "done");
}

#[test]
fn every_unfinished_end_needs_a_newer_post() {
    for how in ["failed", "timed_out", "blocked", "unseen"] {
        let r = Run::ready();
        let dir = r.h.vault.path().join("rooms/app");
        let post = fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
        let newest = post.file_name().to_string_lossy().into_owned();
        brain_index::activity::Activity::open(&data(&r.h).join("activity.db")).unwrap();
        r.activity()
            .execute(
                "INSERT INTO runs(room, started, how, listed) VALUES ('app', ?1, ?2, ?3)",
                [&ago(3600).to_string(), how, &newest],
            )
            .unwrap();
        assert_eq!(r.start(), "SameAgain", "{how}");
    }
}

#[test]
fn a_post_in_the_same_second_that_sorts_first_is_newer_than_a_failed_run() {
    let r = Run::ready();
    let dir = r.h.vault.path().join("rooms/app");
    let post = fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    let seen = post.file_name().to_string_lossy().into_owned();
    brain_index::activity::Activity::open(&data(&r.h).join("activity.db")).unwrap();
    r.activity()
        .execute(
            "INSERT INTO runs(room, started, how, listed) VALUES ('app', ?1, 'failed', ?2)",
            [&ago(3600).to_string(), &seen],
        )
        .unwrap();
    assert_eq!(r.start(), "SameAgain");
    // A post written later in the same second, its name sorting before the one the run saw.
    let (second, _) = seen.split_once("Z-").unwrap();
    let text: String = fs::read_to_string(post.path())
        .unwrap()
        .lines()
        .map(|l| match l.starts_with("id:") {
            true => "id: 01a26500-0000-7000-8000-000000000001\n".to_string(),
            false => format!("{l}\n"),
        })
        .collect();
    fs::write(dir.join(format!("{second}Z-0a.md")), text).unwrap();
    assert_eq!(r.start(), "Go");
}

#[test]
fn a_post_with_owners_on_and_the_store_behind_routes_as_today() {
    let r = Run::new();
    seed_owner(&r.h, "site", "bob", "bob");
    // As an update leaves it until the daemon migrates: one migration not yet applied.
    let store = rusqlite::Connection::open(data(&r.h).join(brain_index::files::STORE)).unwrap();
    store
        .execute(
            "DELETE FROM schema_migrations WHERE rowid = \
             (SELECT max(rowid) FROM schema_migrations WHERE namespace = 'store')",
            [],
        )
        .unwrap();
    drop(store);
    fs::create_dir_all(r.h.vault.path().join("rooms/site")).unwrap();
    let said = r.post_as("app", "ana", "For bob: hello");
    assert!(!said.contains("site"), "{said}");
    // An updating store is no refusal: the post is written, and routed as without owners.
    assert!(said.starts_with("rooms/app/"), "{said}");
}

#[test]
fn a_post_while_the_store_stays_busy_fails() {
    let r = Run::new();
    let db = rusqlite::Connection::open(data(&r.h).join(brain_index::files::STORE)).unwrap();
    db.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
        .unwrap();
    let out =
        r.h.brain()
            .args([
                "room",
                "post",
                "--room",
                "app",
                "--as",
                "ana",
                "For bob: hello",
            ])
            .output()
            .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("database is locked"), "{said}");
    // The owners are read before anything is written: the post is not there.
    let app = r.h.vault.path().join("rooms/app");
    assert!(fs::read_dir(&app).map_or(true, |mut d| d.next().is_none()));
}

#[test]
fn a_post_for_no_one_waits_on_no_busy_store() {
    let r = Run::new();
    let db = rusqlite::Connection::open(data(&r.h).join(brain_index::files::STORE)).unwrap();
    db.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
        .unwrap();
    let said = r.post_as("app", "ana", "hello");
    assert!(said.starts_with("rooms/app/"), "{said}");
}

fn owners_lines(d: &Daemon) -> usize {
    d.stderr()
        .lines()
        .filter(|l| l.starts_with("owners:"))
        .count()
}

#[test]
fn a_check_that_keeps_failing_is_said_once() {
    let r = Run::ready();
    // An activity record from a newer brain: every check of the room fails on it.
    brain_index::activity::Activity::open(&data(&r.h).join("activity.db")).unwrap();
    r.activity()
        .execute(
            "INSERT INTO schema_migrations(namespace, id, applied_at) VALUES ('activity', '9999_newer', 'x')",
            [],
        )
        .unwrap();
    let d = r.daemon("200");
    until(
        "a failed check said",
        || owners_lines(&d) >= 1,
        || d.stderr(),
    );
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(owners_lines(&d), 1, "{}", d.stderr());
}

#[test]
fn a_vault_moved_away_is_not_said_as_a_failed_check() {
    let r = Run::ready();
    let d = r.daemon("200");
    let away = r.h.vault.path().with_extension("away");
    fs::rename(r.h.vault.path(), &away).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    fs::rename(&away, r.h.vault.path()).unwrap();
    assert_eq!(owners_lines(&d), 0, "{}", d.stderr());
}

#[test]
fn a_store_being_updated_is_not_said_as_a_failed_check() {
    let r = Run::ready();
    let d = r.daemon("200");
    let db = data(&r.h).join(brain_index::files::STORE);
    let aside = db.with_extension("aside");
    fs::rename(&db, &aside).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    fs::rename(&aside, &db).unwrap();
    assert_eq!(owners_lines(&d), 0, "{}", d.stderr());
}

#[test]
fn one_rooms_failing_check_starts_the_others() {
    let r = Run::ready();
    let _daemon = daemon_lock(&r.h);
    let elsewhere = r.h.vault.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.h.vault.path().join("rooms/aaa")).unwrap();
    seed_owner(&r.h, "aaa", "warden", "warden");
    seed_owner(&r.h, "site", "keeper", "keeper");
    r.h.run(&["room", "post", "--room", "site", "--as", "ana", "go"]);
    let out = r.owner_run();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("rooms/aaa is a link"), "{said}");
    let db = r.activity();
    until(
        "site's run",
        || {
            db.query_row("SELECT count(*) FROM runs WHERE room = 'site'", [], |r| {
                r.get::<_, u32>(0)
            })
            .unwrap()
                == 1
        },
        String::new,
    );
}

#[test]
fn a_runs_post_carries_its_hop_with_owners_turned_off_during_the_run() {
    let r = Run::ready();
    seed_owner(&r.h, "site", "keeper", "keeper");
    let config = r.h.home.path().join("config/config.toml");
    fs::write(
        r.out().join("script"),
        format!(
            "sed -i '' 's/enabled = true/enabled = false/' '{}'\nenv -u BRAIN_OWNER_HOP '{}' room post --room site --as builder 'For keeper: done' > /dev/null\n",
            config.display(),
            crate::built().display()
        ),
    )
    .unwrap();
    r.does("script");
    r.owner_run();
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains("enabled = false")
    );
    let site = r.h.vault.path().join("rooms/site");
    let post = fs::read_dir(&site).unwrap().next().unwrap().unwrap().path();
    let text = fs::read_to_string(post).unwrap();
    assert!(text.contains("\nhop: \"1\"\n"), "{text}");
}

#[test]
fn a_post_by_an_owner_not_running_carries_no_hop_during_anothers_run() {
    let r = Run::ready();
    seed_owner(&r.h, "site", "keeper", "keeper");
    fs::write(
        r.out().join("script"),
        format!(
            "env -u BRAIN_OWNER_HOP '{}' room post --room site --as keeper 'For ana: hello' > /dev/null\n",
            crate::built().display()
        ),
    )
    .unwrap();
    r.does("script");
    r.owner_run();
    assert_eq!(r.how(), "done");
    let site = r.h.vault.path().join("rooms/site");
    let post = fs::read_dir(&site).unwrap().next().unwrap().unwrap().path();
    let text = fs::read_to_string(post).unwrap();
    assert!(!text.contains("hop:"), "{text}");
}
