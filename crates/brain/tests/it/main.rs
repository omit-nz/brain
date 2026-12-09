mod brief;
mod calls;
mod capture;
mod clients;
mod close;
mod confirm;
// The doors run on macOS; their stubs are shell scripts.
#[cfg(unix)]
mod connect;
mod daemon;
mod due;
// Extensions in the tests are shell scripts.
#[cfg(unix)]
mod extension;
mod follow;
mod gaps;
mod hook;
mod hours;
mod hours_bridge;
mod import;
mod listen;
mod mcp;
#[cfg(unix)]
mod meetings;
mod memory_trim;
mod misses;
mod offer;
mod people_cli;
mod post_write;
mod record;
mod room;
mod room_watch;
mod service;
mod sessions;
mod setup;
mod share;
mod slips;
mod tls;
mod tutorial;
mod update;
mod usage;
mod vault;

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A file's hash as brain's records keep it.
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The binary under test.
pub(crate) fn built() -> PathBuf {
    PathBuf::from(assert_cmd::cargo::cargo_bin!("brain"))
}

/// `program` as every test starts brain: `user` as its home folder, brain's folders under it and
/// no launchd, so no run reads or changes anything of whoever runs the tests. Windows finds no
/// data folder under a made-up profile, so `BRAIN_HOME` is always set.
pub(crate) fn confined(program: &Path, user: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.env("HOME", user)
        .env("USERPROFILE", user)
        .env("BRAIN_HOME", user.join("brain-home"))
        .env("BRAIN_LAUNCHCTL", user.join("no-launchctl"))
        // No test opens an app of whoever runs it.
        .env("BRAIN_OPEN", user.join("no-open"));
    c
}

struct Home {
    home: tempfile::TempDir,
    vault: tempfile::TempDir,
    /// The person's home folder, empty.
    user: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        Home {
            home: tempfile::tempdir().unwrap(),
            vault: tempfile::tempdir().unwrap(),
            user: tempfile::tempdir().unwrap(),
        }
    }

    /// A binary where brain's install folder is, so a stopped reply may offer to turn updating
    /// on: that is only offered where it can work.
    fn install(&self) {
        let current = self.home.path().join("data/bin/brain-current");
        fs::create_dir_all(&current).unwrap();
        fs::write(current.join(brain::update::exe_name()), "binary").unwrap();
    }

    fn brain(&self) -> Command {
        Command::from_std(self.command())
    }

    /// `brain` as every test runs it, for one that has to spawn it.
    fn command(&self) -> std::process::Command {
        let mut c = confined(&built(), self.user.path());
        c.env("BRAIN_HOME", self.home.path())
            // A loaded CI runner must not turn a hook test into a timing test.
            .env("BRAIN_TEST_HOOK_BUDGET_MS", "30000")
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .current_dir(self.vault.path());
        c
    }

    /// A clearing run held once its first records are saved and before it writes a note. It goes
    /// on once the file returned is removed.
    fn held(&self, args: &[&str]) -> (std::process::Child, std::path::PathBuf) {
        let gate = self.home.path().join("gate");
        fs::write(&gate, "").unwrap();
        let waiting = self.home.path().join("gate.waiting");
        let mut child = self
            .command()
            .args(args)
            .env("BRAIN_TEST_CLEAR_GATE", &gate)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        while !waiting.exists() {
            assert!(child.try_wait().unwrap().is_none(), "it was not held");
            assert!(
                started.elapsed().as_secs() < 60,
                "it never reached the gate"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        (child, waiting)
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.brain().args(args).output().unwrap();
        assert!(
            out.status.success(),
            "brain {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// Configured, and setup run: nothing is offered.
    fn init(&self) {
        self.init_without_setup();
        self.set_up();
    }

    /// Records setup as run in a config `brain init` made.
    fn set_up(&self) {
        let path = self.home.path().join("config/config.toml");
        let config = fs::read_to_string(&path).unwrap();
        // Before `[usage]`, which `usage` replaces with all that follows it.
        let at = config.find("[usage]").unwrap();
        let (kept, usage) = config.split_at(at);
        fs::write(
            &path,
            format!("{kept}[setup]\nran = \"2026-01-01\"\n\n{usage}"),
        )
        .unwrap();
    }

    /// Configured by `brain init`, with setup never run.
    fn init_without_setup(&self) {
        self.init_at(self.vault.path());
    }

    /// `brain init` over `vault`, sending nothing.
    fn init_at(&self, vault: &std::path::Path) {
        self.run(&["init", "--me", "robin", "--vault", vault.to_str().unwrap()]);
        // No test reaches the real endpoint: only the usage tests turn sending on, at their own
        // listener.
        self.usage("send = false");
    }

    /// Replaces the config's `[usage]` table with `table`.
    fn usage(&self, table: &str) {
        let path = self.home.path().join("config/config.toml");
        let config = fs::read_to_string(&path).unwrap();
        let rest = config.split("[usage]").next().unwrap().trim_end();
        fs::write(&path, format!("{rest}\n\n[usage]\n{table}\n")).unwrap();
    }

    /// The index brain answers from, in the home's data folder.
    fn index_db(&self) -> std::path::PathBuf {
        self.home
            .path()
            .join("data")
            .join(brain_index::files::INDEX)
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.vault.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn store_db(&self) -> std::path::PathBuf {
        self.home
            .path()
            .join("data")
            .join(brain_index::files::STORE)
    }

    /// Chooses `folder` as the shared one, the empty string being the whole vault, as the
    /// daemon would after a yes. A vault row exists once a pass has run.
    fn share(&self, folder: Option<&str>) {
        let store = rusqlite::Connection::open(self.store_db()).unwrap();
        let rows = store
            .execute("UPDATE vaults SET shared_folder = ?1", [folder])
            .unwrap();
        assert!(rows > 0, "no vault row to share");
    }

    fn share_all(&self) {
        self.share(Some(""));
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.run(args)).unwrap()
    }

    fn inbox(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.vault.path().join("0-inbox"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }
}

#[test]
fn init_then_status_reports_an_empty_vault() {
    let h = Home::new();
    h.init();
    for folder in ["0-inbox", "private", "working-memory"] {
        assert!(h.vault.path().join(folder).is_dir(), "{folder}");
    }
    let s = h.json(&["status", "--json"]);
    assert_eq!(s["notes"], 0);
    assert_eq!(s["pending"], 0);
    assert_eq!(
        Path::new(s["vault"].as_str().unwrap()),
        h.vault.path().canonicalize().unwrap()
    );
    assert_eq!(s["version"], env!("CARGO_PKG_VERSION"));
}

/// brain writes ids into every note under its vault, so a home folder is refused as one whether
/// named or the folder init runs in, and a code repository when init falls back to the folder it
/// runs in.
#[test]
fn init_refuses_a_home_folder_or_a_code_repository() {
    let h = Home::new();
    let fake_home = tempfile::tempdir().unwrap();
    fs::create_dir_all(fake_home.path().join("dev")).unwrap();
    let repo = tempfile::tempdir().unwrap();
    fs::create_dir_all(repo.path().join(".git")).unwrap();
    for (cwd, vault) in [
        (fake_home.path(), None),
        (h.vault.path(), Some(fake_home.path())),
        (repo.path(), None),
    ] {
        let mut args = vec!["init", "--me", "robin"];
        if let Some(v) = vault {
            args.extend(["--vault", v.to_str().unwrap()]);
        }
        let out = h
            .brain()
            .env("HOME", fake_home.path())
            .env("USERPROFILE", fake_home.path())
            .current_dir(cwd)
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{cwd:?} {vault:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("--vault"));
    }
    assert_eq!(fs::read_dir(fake_home.path()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(repo.path()).unwrap().count(), 1);
    assert!(!h.home.path().join("config").exists());
}

/// A notes folder synced with git (obsidian-git keeps `.git` in the vault root) is a vault when
/// the person names it.
#[test]
fn a_named_vault_holding_git_is_accepted() {
    let h = Home::new();
    fs::create_dir_all(h.vault.path().join(".git")).unwrap();
    let note = "---\nid: 0197b1c2-0000-7000-8000-000000000001\n---\na note\n";
    h.put("a.md", note);
    let elsewhere = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .current_dir(elsewhere.path())
        .args([
            "init",
            "--me",
            "robin",
            "--vault",
            h.vault.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(h.vault.path().join("0-inbox").is_dir());
    assert_eq!(
        fs::read_to_string(h.vault.path().join("a.md")).unwrap(),
        note
    );
}

#[test]
fn init_never_touches_existing_notes() {
    let h = Home::new();
    h.init();
    let notes = [
        ("a.md", "no frontmatter\n"),
        ("private/b.md", "---\ntitle: b\n---\nx\n"),
    ];
    for (rel, text) in notes {
        h.put(rel, text);
    }
    let vault = h.vault.path().to_str().unwrap();
    h.run(&["init", "--me", "robin", "--vault", vault]);
    for (rel, text) in notes {
        assert_eq!(fs::read_to_string(h.vault.path().join(rel)).unwrap(), text);
    }
}

/// The config as it is on disk.
fn config_of(h: &Home) -> String {
    fs::read_to_string(h.home.path().join("config/config.toml")).unwrap()
}

#[test]
fn a_second_init_keeps_every_setup_table() {
    let h = Home::new();
    h.init();
    let path = h.home.path().join("config/config.toml");
    fs::write(
        &path,
        format!("{}\n[session]\nindexes = [\"x\"]\n", config_of(&h)),
    )
    .unwrap();
    let vault = h.vault.path().to_str().unwrap();
    h.run(&["init", "--me", "robin", "--vault", vault]);
    let config = config_of(&h);
    assert!(config.contains("ran = \"2026-01-01\""), "{config}");
    assert!(config.contains("indexes = [\"x\"]"), "{config}");
}

/// Whoever writes the config reads it and saves it under one lock, so a key another writer adds
/// meanwhile survives.
#[test]
fn two_setup_writes_never_lose_a_key() {
    let followed = tempfile::tempdir().unwrap();
    let followed = followed.path().to_str().unwrap();
    // Each command, with what the config holds afterwards because of it. `usage on` is the
    // default, so its mark is that sending is no longer written as off.
    let writes: [(&[&str], &str); 4] = [
        (&["init", "--me", "sam", "--vault"], "me = \"sam\""),
        (&["usage", "on"], "!send = false"),
        (&["memory", "follow", followed], "projects = "),
        (&["memory", "unfollow"], "[setup]"),
    ];
    for (args, change) in writes.into_iter().chain([(&["setup"][..], "ran = ")]) {
        let h = Home::new();
        h.init();
        let mut args: Vec<&str> = args.to_vec();
        if args[0] == "init" {
            args.push(h.vault.path().to_str().unwrap());
        }
        let config = h.home.path().join("config");
        let held = brain_platform::fs::Lock::acquire(&config.join("config.lock")).unwrap();
        let mut child = h.command().args(&args).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(child.try_wait().unwrap().is_none(), "{args:?} did not wait");
        fs::write(
            config.join("config.toml"),
            format!("{}\n[session]\nindexes = [\"kept\"]\n", config_of(&h)),
        )
        .unwrap();
        drop(held);
        assert!(child.wait().unwrap().success(), "{args:?}");
        let after = config_of(&h);
        assert!(after.contains("indexes = [\"kept\"]"), "{args:?} {after}");
        match change.strip_prefix('!') {
            Some(gone) => assert!(!after.contains(gone), "{args:?} {after}"),
            None => assert!(after.contains(change), "{args:?} {after}"),
        }
    }
}

#[test]
fn a_command_before_setup_writes_nothing() {
    let followed = tempfile::tempdir().unwrap();
    let followed = followed.path().to_str().unwrap();
    let h = Home::new();
    for args in [
        vec!["usage", "off"],
        vec!["memory", "unfollow"],
        vec!["memory", "follow", followed],
        vec![
            "misses",
            "report",
            "--query",
            "q",
            "--kind",
            "missing",
            "--expected",
            "e",
            "--truth",
            "t",
            "--source",
            "s",
        ],
    ] {
        let out = h.brain().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
    }
    assert_eq!(fs::read_dir(h.home.path()).unwrap().count(), 0);
}

#[test]
fn add_lands_in_the_inbox_with_an_id() {
    let h = Home::new();
    h.init();
    h.run(&[
        "add",
        "The kettle descaler lives under the sink",
        "--title",
        "Kettle",
    ]);
    let names = h.inbox();
    assert_eq!(names, vec!["kettle.md"]);
    let text = fs::read_to_string(h.vault.path().join("0-inbox/kettle.md")).unwrap();
    let id = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 7);
    assert!(text.contains("title: Kettle\n"));
    assert!(text.ends_with("The kettle descaler lives under the sink\n"));
    h.run(&["add", "a second kettle note", "--title", "Kettle"]);
    assert_eq!(h.inbox(), vec!["kettle-1.md", "kettle.md"]);
}

#[test]
fn add_sets_owner_and_review() {
    let h = Home::new();
    h.init();
    h.run(&[
        "--now",
        "2026-11-25T03:00:00Z",
        "add",
        "remember the bins go out Tuesday",
        "--kind",
        "rule",
    ]);
    let name = &h.inbox()[0];
    let text = fs::read_to_string(h.vault.path().join("0-inbox").join(name)).unwrap();
    assert!(text.contains("owner: robin\n"), "{text}");
    assert!(text.contains("date: 2026-11-25\n"), "{text}");
    assert!(text.contains("review: 2027-02-23\n"), "{text}");
    assert!(text.contains("kind: rule\n"), "{text}");
}

#[test]
fn index_then_search_finds_the_added_note() {
    let h = Home::new();
    h.init();
    h.run(&[
        "add",
        "the gate code is behind the mailbox",
        "--title",
        "Gate",
    ]);
    h.run(&["index"]);
    let hits = h.json(&["search", "mailbox", "--json"]);
    let hits = hits["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["path"], "0-inbox/gate.md");
    assert_eq!(hits[0]["title"], "Gate");
    assert!(hits[0]["id"].as_str().is_some());
    let shown = h.run(&["show", hits[0]["id"].as_str().unwrap()]);
    assert!(shown.contains("the gate code is behind the mailbox"));
    assert_eq!(h.run(&["show", "0-inbox/gate.md"]), shown);
}

#[test]
fn shared_only_hides_private_and_inbox_notes() {
    let h = Home::new();
    h.init();
    h.put("kept.md", "quokka shared\n");
    h.put(
        "hidden.md",
        "---\nvisibility: private\n---\nquokka private\n",
    );
    h.put("private/p.md", "quokka folder\n");
    h.put("0-inbox/i.md", "quokka inbox\n");
    h.run(&["index"]);
    h.share_all();
    let all = h.json(&["search", "quokka", "--json"]);
    assert_eq!(all["hits"].as_array().unwrap().len(), 4);
    let shared = h.json(&["search", "quokka", "--json", "--shared-only"]);
    let paths: Vec<&str> = shared["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["kept.md"]);
}

#[test]
fn a_shared_only_search_with_no_folder_says_so() {
    let h = Home::new();
    h.init();
    h.put("kept.md", "quokka\n");
    h.run(&["index"]);
    let said = h.run(&["search", "quokka", "--shared-only"]);
    assert!(said.contains("no folder is shared yet"), "{said}");
    assert!(!said.contains("kept.md"), "{said}");
    let json = h.json(&["search", "quokka", "--json", "--shared-only"]);
    assert_eq!(json["hits"].as_array().unwrap().len(), 0);
    assert!(h.run(&["gaps"]).contains("no open gaps"));
}

#[test]
fn terminal_output_strips_control_characters() {
    let h = Home::new();
    h.init();
    h.put(
        "evil.md",
        "---\ntitle: Evil \u{1b}[31mred\u{1b}]0;pwned\u{7}\n---\nwombat \u{1b}[2J\u{9b}31m body\u{7}\ttabbed\n",
    );
    h.run(&["index"]);
    for args in [
        vec!["search", "wombat"],
        vec!["show", "evil.md"],
        vec!["status"],
    ] {
        let out = h.run(&args);
        assert!(
            !out.chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'),
            "{args:?} printed a control character: {out:?}"
        );
    }
    let shown = h.run(&["show", "evil.md"]);
    assert!(shown.contains("wombat"));
    assert!(shown.contains("\ttabbed"));
}

#[test]
fn search_before_init_says_how_to_start() {
    let h = Home::new();
    let out = h.brain().args(["search", "anything"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("brain init --me"), "{err}");
}

#[test]
fn a_usage_error_exits_2() {
    let h = Home::new();
    let out = h.brain().args(["search"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn status_counts_skips_by_reason() {
    let h = Home::new();
    h.init();
    h.put("ok.md", "fine\n");
    fs::write(h.vault.path().join("bin.md"), [0xff, 0xfe]).unwrap();
    h.run(&["index"]);
    let s = h.json(&["status", "--json"]);
    assert_eq!(s["notes"], 1);
    assert_eq!(s["pending"], 1);
    assert_eq!(s["skipped"]["not utf-8"], 1);
    assert_eq!(
        s["unidentified"],
        serde_json::Value::Null,
        "every note has a record id"
    );
}

fn id_in(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("id: "))
        .unwrap()
        .to_string()
}

#[test]
fn inbox_lists_oldest_first_with_facts() {
    let h = Home::new();
    h.init();
    h.run(&[
        "--now",
        "2026-11-20T00:00:00Z",
        "add",
        "older thought [unverified]",
        "--title",
        "Older",
    ]);
    h.run(&[
        "--now",
        "2026-11-24T00:00:00Z",
        "add",
        "newer thought",
        "--title",
        "Newer",
    ]);
    let out = h.run(&["inbox"]);
    let older = out.find("0-inbox/older.md").unwrap();
    let newer = out.find("0-inbox/newer.md").unwrap();
    assert!(older < newer, "{out}");
    assert!(out.contains("[unverified]"), "{out}");
}

#[test]
fn keep_moves_and_keeps_the_id() {
    let h = Home::new();
    h.init();
    h.run(&["add", "a thought worth keeping", "--title", "Keeper"]);
    let before = fs::read(h.vault.path().join("0-inbox/keeper.md")).unwrap();
    let id = id_in(&String::from_utf8_lossy(&before));
    h.run(&["inbox", "keep", &id, "--to", "permanent"]);
    assert!(!h.vault.path().join("0-inbox/keeper.md").exists());
    let after = fs::read(h.vault.path().join("3-permanent/keeper.md")).unwrap();
    assert_eq!(after, before, "keep changes no byte");
    h.run(&["add", "another", "--title", "Second"]);
    h.run(&["inbox", "keep", "0-inbox/second.md"]);
    assert!(h.vault.path().join("1-fleeting/second.md").exists());
}

#[test]
fn an_inbox_note_with_broken_frontmatter_is_listed_kept_and_skipped() {
    let h = Home::new();
    h.init();
    let broken = "---\ntitle: oops\nno closing fence\nwalrus here\n";
    h.put("0-inbox/broken.md", broken);
    h.put("0-inbox/also-broken.md", broken);
    let listed = h.run(&["inbox"]);
    assert!(listed.contains("0-inbox/broken.md"), "{listed}");
    assert!(listed.contains("frontmatter is broken"), "{listed}");
    h.run(&["inbox", "keep", "0-inbox/broken.md"]);
    assert_eq!(
        fs::read_to_string(h.vault.path().join("1-fleeting/broken.md")).unwrap(),
        broken
    );
    h.run(&["inbox", "skip", "0-inbox/also-broken.md"]);
    assert!(!h.vault.path().join("0-inbox/also-broken.md").exists());
}

#[test]
fn a_kept_note_can_be_shared() {
    let h = Home::new();
    h.init();
    h.run(&["add", "the numbat protocol", "--title", "Numbat"]);
    h.run(&["index"]);
    h.share_all();
    let shared = h.json(&["search", "numbat", "--json", "--shared-only"]);
    assert_eq!(
        shared["hits"].as_array().unwrap().len(),
        0,
        "an inbox note is never shared"
    );
    h.run(&["inbox", "keep", "0-inbox/numbat.md", "--to", "permanent"]);
    h.run(&["index"]);
    let shared = h.json(&["search", "numbat", "--json", "--shared-only"]);
    assert_eq!(shared["hits"][0]["path"], "3-permanent/numbat.md");
    assert_eq!(shared["hits"][0]["disclosure"], "shared");
}

#[test]
fn skip_archives_never_deletes() {
    let h = Home::new();
    h.init();
    h.run(&["add", "not worth keeping", "--title", "Skip me"]);
    let before = fs::read(h.vault.path().join("0-inbox/skip-me.md")).unwrap();
    let id = id_in(&String::from_utf8_lossy(&before));
    h.run(&["inbox", "skip", &id]);
    assert!(!h.vault.path().join("0-inbox/skip-me.md").exists());
    assert_eq!(
        fs::read(h.vault.path().join("_archive/0-inbox/skip-me.md")).unwrap(),
        before
    );
    let out = h.brain().args(["inbox", "skip", &id]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "a note no longer in the inbox");
}

/// Stamps `path` as last changed at `at`, and returns the date that is on this machine.
fn set_changed(path: &std::path::Path, at: &str) -> String {
    let at: jiff::Timestamp = at.parse().unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at.into())
        .unwrap();
    at.to_zoned(jiff::tz::TimeZone::system()).date().to_string()
}

/// When `path` was last changed, to the second.
fn changed_at(path: &std::path::Path) -> i64 {
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    jiff::Timestamp::try_from(modified).unwrap().as_second()
}

/// Each record of the note `id` names: its path, whether it is here, and what was kept of it.
fn records_of(h: &Home, id: &str) -> Vec<(String, bool, Option<String>)> {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .prepare("SELECT path, here, kept FROM notes WHERE id = ?1")
        .unwrap()
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn keep_records_kept_and_skip_records_skipped() {
    let h = Home::new();
    h.init();
    let kept = h.run(&["add", "the gate code", "--title", "Gate"]);
    let skipped = h.run(&["add", "the old gate code", "--title", "Old gate"]);
    let id = |rel: &str| id_in(&fs::read_to_string(h.vault.path().join(rel.trim())).unwrap());
    let (kept_id, skipped_id) = (id(&kept), id(&skipped));
    h.run(&["inbox", "keep", kept.trim(), "--to", "permanent"]);
    let archived = h.run(&["inbox", "skip", skipped.trim()]);
    let archived = archived.trim().strip_prefix("archived: ").unwrap();
    h.run(&["index"]);
    assert_eq!(
        records_of(&h, &kept_id),
        [("3-permanent/gate.md".into(), true, Some("kept".into()))]
    );
    // The archive is not walked, so the record is where the note was when it was skipped.
    let skipped: Vec<_> = records_of(&h, &skipped_id)
        .into_iter()
        .map(|r| r.2)
        .collect();
    assert_eq!(skipped, [Some("skipped".to_string())]);
    assert!(h.vault.path().join(archived).exists());
}

#[test]
fn keep_of_a_note_just_renamed_keeps_its_record() {
    let h = Home::new();
    h.init();
    h.run(&["add", "the gate code", "--title", "Gate"]);
    let id = id_in(&fs::read_to_string(h.vault.path().join("0-inbox/gate.md")).unwrap());
    fs::rename(
        h.vault.path().join("0-inbox/gate.md"),
        h.vault.path().join("0-inbox/renamed.md"),
    )
    .unwrap();
    let lock = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::WRITER_LOCK);
    let held = brain_platform::fs::Lock::acquire(&lock).unwrap();
    let out = h
        .brain()
        .env("BRAIN_TEST_SAVE_WAIT_MS", "100")
        .args(["inbox", "keep", "0-inbox/renamed.md"])
        .output()
        .unwrap();
    drop(held);
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.starts_with("1-fleeting/renamed.md was kept, but brain could not record it: "),
        "{err}"
    );
    assert!(h.vault.path().join("1-fleeting/renamed.md").exists());
    h.run(&["index"]);
    assert_eq!(
        records_of(&h, &id),
        [("1-fleeting/renamed.md".into(), true, None)]
    );
}

/// How many times the person has told brain something of the note `id`.
fn told_rows(h: &Home, id: &str) -> i64 {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM history WHERE note = ?1 AND what = 'told'",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn a_keep_that_cannot_move_the_note_records_nothing() {
    let h = Home::new();
    h.init();
    h.run(&["add", "the fence quote", "--title", "Fence quote"]);
    let id = id_in(&fs::read_to_string(h.vault.path().join("0-inbox/fence-quote.md")).unwrap());
    fs::create_dir_all(h.vault.path().join("1-fleeting")).unwrap();
    fs::write(
        h.vault.path().join("1-fleeting/fence-quote.md"),
        "in the way\n",
    )
    .unwrap();
    let told = told_rows(&h, &id);
    let out = h
        .brain()
        .args(["inbox", "keep", "0-inbox/fence-quote.md"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(h.vault.path().join("0-inbox/fence-quote.md").exists());
    assert_eq!(
        records_of(&h, &id),
        [("0-inbox/fence-quote.md".into(), true, None)]
    );
    assert_eq!(told_rows(&h, &id), told);
}

#[cfg(unix)]
#[test]
fn a_skip_that_cannot_archive_the_note_records_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    h.run(&["add", "the old fence quote", "--title", "Old fence"]);
    let id = id_in(&fs::read_to_string(h.vault.path().join("0-inbox/old-fence.md")).unwrap());
    let archive = h.vault.path().join("_archive/0-inbox");
    fs::create_dir_all(&archive).unwrap();
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o555)).unwrap();
    let told = told_rows(&h, &id);
    let out = h
        .brain()
        .args(["inbox", "skip", "0-inbox/old-fence.md"])
        .output()
        .unwrap();
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(h.vault.path().join("0-inbox/old-fence.md").exists());
    assert_eq!(
        records_of(&h, &id),
        [("0-inbox/old-fence.md".into(), true, None)]
    );
    assert_eq!(told_rows(&h, &id), told);
}
