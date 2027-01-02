mod brief;
#[cfg(unix)]
mod callers;
mod calls;
mod capture;
mod clients;
mod confirm;
// The doors run on macOS; their stubs are shell scripts.
#[cfg(unix)]
mod connect;
mod daemon;
mod due;
// Release builds read no stand in browser, so these would reach the real one. `BRAIN_LAUNCHCTL` is
// read in every build.
#[cfg(debug_assertions)]
mod open;
// Extensions in the tests are shell scripts.
#[cfg(unix)]
mod extension;
mod filters;
mod follow;
mod gaps;
mod hook;
mod hours;
mod hours_bridge;
mod import;
mod infer_host;
mod listen;
// strace, which counts what the daemon does, is Linux's.
#[cfg(target_os = "linux")]
mod loop_work;
mod mcp;
#[cfg(unix)]
mod meetings;
mod memory_trim;
mod misses;
mod money;
mod names;
mod newer_record;
mod no_ai_door;
mod offer;
mod people_cli;
mod post_write;
mod provider_import;
mod record;
mod remote;
mod resolve;
mod room;
mod room_guard;
mod room_watch;
mod scheduled;
mod service;
mod sessions;
mod setup;
mod stage_a;
// The windows in the tests are shell scripts.
#[cfg(unix)]
mod setup_window;
mod share;
mod slips;
mod status;
#[cfg(feature = "team-sync")]
mod sync_log;
// launchd and `lsof`, so macOS alone.
#[cfg(target_os = "macos")]
mod take_over;
mod throwaway;
mod tls;
mod tutorial;
mod update;
mod usage;
mod vault;
mod web;
mod work_cmd;
mod work_open;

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

/// The text of each file in `dir`, by name; none when there is no `dir`. A writer's temporary
/// file, named with a leading dot, is passed over as brain's own readers pass it: it is not a post
/// until it is renamed into place. A file gone between the listing and its read is left out,
/// since a running daemon may move it; any other read fails.
pub(crate) fn texts_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<_> = entries
        .map(|e| e.unwrap())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|p| match fs::read_to_string(p) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("{}: {e}", p.display()),
        })
        .collect()
}

/// The binary under test.
pub(crate) fn built() -> PathBuf {
    PathBuf::from(assert_cmd::cargo::cargo_bin!("brain"))
}

/// `program` as every test starts brain: `user` as its home folder, brain's folders under it and
/// no launchd, so no run reads or changes anything of whoever runs the tests. Windows finds no
/// data folder under a made-up profile, so `BRAIN_HOME` is always set. Nothing is downloaded: ll-core
/// is given a runtime folder that cannot be made, below a file, and an HTTPS request by a client that
/// reads its proxy from the environment goes to one that is not there. `ALL_PROXY` is taken away
/// because ureq reads it first.
pub(crate) fn confined(program: &Path, user: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.env("HOME", user)
        // The one folder brain may run in.
        .env(
            brain_platform::throwaway::MARK,
            brain_platform::throwaway::temp(),
        )
        // Where the store is on Linux when a test takes BRAIN_HOME away.
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        // Nor the tests' own runtime folder, from .cargo/config.toml, which no install has.
        .env("LL_ORT_DIR", built().join("no-runtime"))
        .env("https_proxy", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env_remove("all_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        // Codex's own folder wins over HOME, so a developer's would take the block a connect writes.
        .env_remove("CODEX_HOME")
        // Nor the seat of a Claude Code that is running the tests: an id is tied to its folder.
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("USERPROFILE", user)
        .env("BRAIN_HOME", user.join("brain-home"))
        .env("BRAIN_LAUNCHCTL", user.join("no-launchctl"))
        // The made-up home is the account's own, or `brain start` would refuse it.
        .env("BRAIN_TEST_ACCOUNT_HOME", user)
        // No test opens an app of whoever runs it.
        .env("BRAIN_OPEN", user.join("no-open"))
        // Nor their clipboard.
        .env("BRAIN_CLIPBOARD", user.join("no-clipboard"))
        // Nor a browser.
        .env("BRAIN_BROWSER", user.join("no-browser"))
        // Nor a real window: a test that asks names its stand-in.
        .env("BRAIN_TEST_DIALOG", "")
        // Nor the `agy` of whoever runs them.
        .env("BRAIN_AGY", user.join("no-agy"))
        // Nor a ChatGPT app installed on this computer.
        .env("BRAIN_APPLICATIONS", user.join("no-apps"))
        // Nor ask a browser of whoever runs them for its address.
        .env("BRAIN_OSASCRIPT", user.join("no-osascript"))
        // Nor the session of a Claude Code that is running the tests.
        .env_remove("CLAUDE_CODE_SESSION_ID");
    c
}

struct Home {
    home: tempfile::TempDir,
    vault: tempfile::TempDir,
    /// The person's home folder, empty.
    user: tempfile::TempDir,
    /// Whether the brains this home runs have the master floors gate on, as no release does.
    floors: bool,
}

/// Writes `text` to `path` whole, under another name first, so a daemon that looks at the config
/// meanwhile never reads it cut short.
fn write_whole(path: &std::path::Path, text: &str) {
    let part = path.with_extension("toml.part");
    fs::write(&part, text).unwrap();
    brain_platform::fs::replace_file(&part, path).unwrap();
}

impl Home {
    fn new() -> Home {
        Home {
            home: tempfile::tempdir().unwrap(),
            vault: tempfile::tempdir().unwrap(),
            user: tempfile::tempdir().unwrap(),
            floors: false,
        }
    }

    /// A home whose brains run with the floors gate on, which only a debug build allows.
    #[cfg(unix)]
    fn with_floors() -> Home {
        Home {
            floors: true,
            ..Home::new()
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

    /// `brain` with the ONNX Runtime at `ort`, and the shared model linked in where this run has
    /// one, since no home fetches it.
    fn brain_with_runtime(&self, ort: impl AsRef<std::ffi::OsStr>) -> Command {
        seed_models_from_env(self.home.path());
        let mut c = self.brain();
        c.env("ORT_DYLIB_PATH", ort);
        c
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
        if self.floors {
            c.env("BRAIN_FLOORS_ON", "1");
        }
        c
    }

    /// A clearing run held once its first records are saved and before it writes a note, or a
    /// provider import held before it reads one. It goes on once the file returned is removed.
    fn held(&self, args: &[&str]) -> (std::process::Child, std::path::PathBuf) {
        let gate = self.home.path().join("gate");
        fs::write(&gate, "").unwrap();
        let waiting = self.home.path().join("gate.waiting");
        let mut child = self
            .command()
            .args(args)
            .env("BRAIN_TEST_CLEAR_GATE", &gate)
            .env("BRAIN_TEST_PROVIDER_GATE", &gate)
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
        write_whole(
            &path,
            &format!("{kept}[setup]\nran = \"2026-01-01\"\n\n{usage}"),
        );
    }

    /// Configured by `brain init`, with setup never run.
    fn init_without_setup(&self) {
        self.init_at(self.vault.path());
    }

    /// `brain init` over `vault`, sending nothing.
    fn init_at(&self, vault: &std::path::Path) {
        self.run(&["init", "--me", "riley", "--vault", vault.to_str().unwrap()]);
        // No test reaches the real endpoint: only the usage tests turn sending on, at their own
        // listener.
        self.usage("send = false");
    }

    /// Replaces the config's `[usage]` table with `table`.
    fn usage(&self, table: &str) {
        let path = self.home.path().join("config/config.toml");
        let config = fs::read_to_string(&path).unwrap();
        let rest = config.split("[usage]").next().unwrap().trim_end();
        write_whole(&path, &format!("{rest}\n\n[usage]\n{table}\n"));
    }

    /// The index brain answers from, in the home's data folder.
    fn index_db(&self) -> std::path::PathBuf {
        self.home
            .path()
            .join("data")
            .join(brain_index::files::CACHE)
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
            .join(brain_index::files::BRAIN)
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

    /// The path in the vault of the post whose id `room post` said on its first line.
    fn post_path(&self, said: &str) -> String {
        let id = format!("id: {}", said.lines().next().unwrap());
        for room in fs::read_dir(self.vault.path().join("rooms")).unwrap() {
            for file in fs::read_dir(room.unwrap().path()).unwrap() {
                let at = file.unwrap().path();
                if fs::read_to_string(&at).unwrap().lines().any(|l| l == id) {
                    let rel = at.strip_prefix(self.vault.path()).unwrap();
                    return rel.to_string_lossy().replace('\\', "/");
                }
            }
        }
        panic!("no post has the id in {said}");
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

/// brain sets ll-core's models folder to its own `data/models` under `home`, so a shared folder
/// named by the test run's `LL_MODELS_DIR` never reaches it, and `confined` lets no test fetch the
/// 33 MB model. The shared copy is linked in instead; where it cannot be linked, copied.
pub(crate) fn seed_models(home: &Path, shared: Option<&Path>) {
    let Some(shared) = shared else { return };
    let (from, to) = (
        shared.join("bge-small-en-v1.5"),
        home.join("data/models/bge-small-en-v1.5"),
    );
    // Only the two files ll-core reads, and only those the shared folder has: a home without one
    // searches by words alone, and says so.
    for name in ["model_quantized.onnx", "tokenizer.json"] {
        let (src, dst) = (from.join(name), to.join(name));
        if !src.is_file() || dst.exists() {
            continue;
        }
        fs::create_dir_all(&to).unwrap();
        if fs::hard_link(&src, &dst).is_err() {
            let _ = copy_in(&src, &dst);
        }
    }
}

/// Copies `src` to `dst` by a file of its own, moved into place whole. Another process seeding the
/// same home may have linked `dst` to `src` meanwhile, and a copy written into that link would empty
/// the shared file.
fn copy_in(src: &Path, dst: &Path) -> std::io::Result<()> {
    let own = tempfile::NamedTempFile::new_in(dst.parent().unwrap())?;
    fs::copy(src, own.path())?;
    own.persist(dst)?;
    Ok(())
}

#[test]
fn a_copy_over_a_link_to_the_shared_model_leaves_it_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (shared, home) = (dir.path().join("shared"), dir.path().join("home"));
    fs::create_dir_all(&home).unwrap();
    fs::write(&shared, "model").unwrap();
    let dst = home.join("model");
    fs::hard_link(&shared, &dst).unwrap();
    copy_in(&shared, &dst).unwrap();
    assert_eq!(fs::read(&shared).unwrap(), b"model");
    assert_eq!(fs::read(&dst).unwrap(), b"model");
    fs::write(&dst, "other").unwrap();
    assert_eq!(fs::read(&shared).unwrap(), b"model");
    assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
}

/// Two processes may seed one home at once. The later one finds the first one's link where it means
/// to put its own, and must not write through it into the shared model.
#[test]
fn a_home_seeded_twice_at_once_leaves_the_shared_model_whole() {
    let shared = tempfile::tempdir().unwrap();
    let model = shared.path().join("bge-small-en-v1.5");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("model_quantized.onnx"), "model").unwrap();
    fs::write(model.join("tokenizer.json"), "tokens").unwrap();
    for round in 0..500 {
        let home = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    start.wait();
                    seed_models(home.path(), Some(shared.path()));
                });
            }
        });
        let seeded = home.path().join("data/models/bge-small-en-v1.5");
        for dir in [&model, &seeded] {
            let read = |name| fs::read_to_string(dir.join(name)).unwrap();
            let got = (read("model_quantized.onnx"), read("tokenizer.json"));
            assert_eq!(got, ("model".into(), "tokens".into()), "round {round}");
        }
    }
}

/// `seed_models` from the folder this test run was given.
pub(crate) fn seed_models_from_env(home: &Path) {
    seed_models(
        home,
        named_folder(std::env::var_os("LL_MODELS_DIR")).as_deref(),
    );
}

/// The folder a variable names, and none when it is set to nothing.
fn named_folder(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// What a search says, on stderr, when it could not load a model and matched words only.
pub(crate) const WORDS_ONLY: &str = "could not use its models";

/// The stdout of a run that needs the models. A search or an index that could not load the
/// embedder still exits zero: the search says so on stderr, the index on stdout.
pub(crate) fn modelled(out: std::process::Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && !err.contains(WORDS_ONLY) && !said.contains("embeddings skipped"),
        "{}: {err}{said}",
        out.status
    );
    said.into_owned()
}

/// `seed_models_from_env` for a process started with `env`, only when that gives it the runtime.
pub(crate) fn seed_models_for_runtime(home: &Path, env: &[(&str, &str)]) {
    if env.iter().any(|(k, _)| *k == "ORT_DYLIB_PATH") {
        seed_models_from_env(home);
    }
}

/// Set to nothing is not set: the empty path would be read as the folder the tests run in.
#[test]
fn a_models_variable_set_to_nothing_names_no_folder() {
    assert_eq!(named_folder(Some("".into())), None);
    assert_eq!(named_folder(Some("a".into())), Some(PathBuf::from("a")));
    assert_eq!(named_folder(None), None);
}

#[test]
fn a_shared_models_folder_is_linked_into_a_home() {
    let shared = tempfile::tempdir().unwrap();
    let model = shared.path().join("bge-small-en-v1.5");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("model_quantized.onnx"), "model").unwrap();
    fs::write(model.join("tokenizer.json"), "tokens").unwrap();
    let home = tempfile::tempdir().unwrap();
    seed_models(home.path(), Some(shared.path()));
    seed_models(home.path(), Some(shared.path()));
    let seeded = home.path().join("data/models/bge-small-en-v1.5");
    assert_eq!(
        fs::read(seeded.join("model_quantized.onnx")).unwrap(),
        b"model"
    );
    assert_eq!(fs::read(seeded.join("tokenizer.json")).unwrap(), b"tokens");
}

/// The script CI stages the model with fetches the revision ll-core reads: with another, every home
/// finds the wrong bytes, can fetch no others and searches by words only.
#[test]
fn the_staged_model_is_the_one_ll_core_reads() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fetch-models.sh");
    let script = fs::read_to_string(script).unwrap();
    let pinned = script.lines().find_map(|l| l.strip_prefix("revision="));
    assert_eq!(pinned, Some(ll_core::models::bge_small::BGE_SMALL_REVISION));
}

#[test]
fn a_cold_shared_models_folder_seeds_only_what_it_has() {
    let shared = tempfile::tempdir().unwrap();
    let model = shared.path().join("bge-small-en-v1.5");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("tokenizer.json"), "tokens").unwrap();
    fs::write(model.join("model_quantized.tmp.4242"), "half").unwrap();
    let home = tempfile::tempdir().unwrap();
    seed_models(home.path(), Some(shared.path()));
    let seeded = home.path().join("data/models/bge-small-en-v1.5");
    let mut names: Vec<_> = fs::read_dir(&seeded)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["tokenizer.json"]);
}

#[test]
fn a_home_with_no_shared_models_folder_stays_empty() {
    let home = tempfile::tempdir().unwrap();
    seed_models(home.path(), None);
    let nowhere = home.path().join("nowhere");
    seed_models(home.path(), Some(&nowhere));
    assert!(!home.path().join("data").exists());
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
        let mut args = vec!["init", "--me", "riley"];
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
            "riley",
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
    h.run(&["init", "--me", "riley", "--vault", vault]);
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
    h.run(&["init", "--me", "riley", "--vault", vault]);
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
    assert!(text.contains("owner: riley\n"), "{text}");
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

#[test]
fn index_with_no_runtime_downloads_none() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    let staged = h.home.path().join("ort");
    let out = h
        .brain()
        .arg("index")
        .env("LL_ORT_DIR", &staged)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(!said.contains("Downloading"), "{said}");
    assert!(!staged.exists(), "it made a folder for a runtime: {said}");
}

/// ll-core makes its runtime folder before it asks for anything, so one that cannot be made ends a
/// fetch before it starts.
#[test]
fn a_confined_brain_can_fetch_no_runtime() {
    let user = tempfile::tempdir().unwrap();
    let c = confined(Path::new("brain"), user.path());
    let told = c.get_envs().find(|(k, _)| *k == "LL_ORT_DIR");
    let dir = told.and_then(|(_, v)| v).expect("no LL_ORT_DIR is set");
    assert!(fs::create_dir_all(dir).is_err(), "{dir:?} can be made");
}

/// The value `confined` gives brain for `name`: `Some(None)` is a variable it takes away, and `None`
/// one it leaves as it finds it. Windows takes both cases of a name for one variable, and lists it as
/// it was first set.
fn confined_env(name: &str) -> Option<Option<std::ffi::OsString>> {
    let user = tempfile::tempdir().unwrap();
    let c = confined(Path::new("brain"), user.path());
    c.get_envs()
        .find(|(k, _)| *k == name || (cfg!(windows) && k.eq_ignore_ascii_case(name)))
        .map(|(_, v)| v.map(Into::into))
}

/// ureq reads `ALL_PROXY` before `https_proxy`, so one set by whoever runs the tests would carry a
/// request of its out.
#[test]
fn a_confined_brain_is_given_no_proxy_for_everything() {
    for name in ["all_proxy", "ALL_PROXY"] {
        assert_eq!(confined_env(name), Some(None), "{name} is left as it is");
    }
}

/// A home the shared model was not put in says it has none, rather than fetch 33 MB of its own.
#[test]
fn a_test_home_with_no_model_downloads_none() {
    // A machine with no network fetches none either, so the run below does not show this.
    for name in ["https_proxy", "HTTPS_PROXY"] {
        let proxy = confined_env(name).flatten();
        assert_eq!(
            proxy.as_deref(),
            Some("http://127.0.0.1:9".as_ref()),
            "{name}"
        );
    }
    let ort = std::env::var_os("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    let out = h
        .brain()
        .env("ORT_DYLIB_PATH", ort)
        .args(["search", "orchard"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    let model = "data/models/bge-small-en-v1.5/model_quantized.onnx";
    assert!(
        !h.home.path().join(model).exists(),
        "it fetched one: {said}"
    );
    assert!(said.contains(WORDS_ONLY), "{said}");
}

/// A pass whose scrub of the copies fails leaves the purge of a gone note owed.
#[cfg(unix)]
#[test]
fn a_gone_note_is_not_marked_purged_while_a_copy_refuses_its_scrub() {
    let home = Home::new();
    home.init();
    let note = home.vault.path().join("a.md");
    std::fs::write(&note, "a note\n").unwrap();
    home.run(&["index"]);
    let copies = home
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_COPIES);
    std::fs::create_dir_all(&copies).unwrap();
    let link = copies.join("1.2026-01-01.db");
    std::os::unix::fs::symlink(&note, &link).unwrap();
    std::fs::remove_file(&note).unwrap();
    home.run(&["index"]);
    home.run(&["index"]);
    let owed = || -> i64 {
        rusqlite::Connection::open(home.store_db())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM notes WHERE purge_owed_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(owed(), 1);
    std::fs::remove_file(&link).unwrap();
    home.run(&["index"]);
    assert_eq!(owed(), 0);
}

/// Posts with `post` and gives the line holding `want`, for a watch with no timed re-read to fall
/// back on and one reader that prints. A post made while the watch is being armed has no event, so
/// each two quiet seconds another post is made: its event reads both. Once the line is heard no
/// more are made, and each nudge still owed has `OWED` to come, so a slow runner does not pile them
/// up. Every nudge is heard before this returns, so none is left to break a quiet check after it.
/// No two nudges of a run share a name, in one call or over several: a room made again can take a
/// file name its reader has seen, and that post is never printed. A watch that hears no event gives
/// nothing.
fn woken(
    next: &dyn Fn(std::time::Duration) -> Option<String>,
    post: &dyn Fn(&str),
    text: &str,
    want: &str,
) -> String {
    /// What a loaded CI runner may take to print a nudge already made.
    const OWED: std::time::Duration = std::time::Duration::from_secs(20);
    static NUDGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut owed = std::collections::BTreeSet::new();
    post(text);
    for _ in 0..10 {
        let mut heard: Option<String> = None;
        while heard.is_none() || !owed.is_empty() {
            let wait = heard
                .as_ref()
                .map_or(std::time::Duration::from_secs(2), |_| OWED);
            let Some(line) = next(wait) else {
                break;
            };
            owed.retain(|nudge: &String| !line.contains(nudge.as_str()));
            if heard.is_none() && line.contains(want) {
                heard = Some(line);
            }
        }
        if let Some(line) = heard {
            assert!(owed.is_empty(), "heard {line}, but not the nudges {owed:?}");
            return line;
        }
        let n = NUDGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        post(&format!("nudge {n}"));
        owed.insert(format!(">nudge {n}</post>"));
    }
    panic!("no event woke the watch for {want}: nudges not heard {owed:?}");
}

/// A nudge printed well after the post it was made for is heard before `woken` returns, and no more
/// are made while it is on its way.
#[test]
fn a_slow_nudge_is_waited_for_and_not_added_to() {
    use std::time::Duration;
    // Each line to come, with how long after the one before it.
    let coming = std::cell::RefCell::new(std::collections::VecDeque::new());
    let posts = std::cell::Cell::new(0);
    let post = |text: &str| {
        posts.set(posts.get() + 1);
        let own = (Duration::from_secs(5), format!("<post>{text}</post>"));
        match posts.get() {
            // The first post has no event.
            1 => {}
            // The first nudge's event prints that post, and the nudge itself five seconds later.
            2 => coming
                .borrow_mut()
                .extend([(Duration::ZERO, "<post>wanted</post>".to_string()), own]),
            _ => coming.borrow_mut().push_back(own),
        }
    };
    let next = |within: Duration| {
        let mut coming = coming.borrow_mut();
        let (after, _) = coming.front_mut()?;
        if *after > within {
            *after -= within;
            return None;
        }
        coming.pop_front().map(|(_, line)| line)
    };
    assert_eq!(
        woken(&next, &post, "wanted", ">wanted</post>"),
        "<post>wanted</post>"
    );
    assert_eq!(posts.get(), 2, "a nudge was made while one was on its way");
    assert_eq!(*coming.borrow(), [], "lines left for the next check");
}

/// A room made again can hold a post under a file name its reader has seen, which is never
/// printed: a nudge of a later call is not one of those.
#[test]
fn a_nudge_is_never_named_as_one_of_an_earlier_call() {
    let lines = std::cell::RefCell::new(std::collections::VecDeque::new());
    let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
    for text in ["one", "two"] {
        // The room is made again for each call, and what its reader has seen stays.
        let room = std::cell::RefCell::new(Vec::new());
        let post = |text: &str| {
            room.borrow_mut().push(text.to_string());
            // The first post has no event. Each later one's event prints every post not seen.
            if room.borrow().len() > 1 {
                for name in room.borrow().iter() {
                    if seen.borrow_mut().insert(name.clone()) {
                        lines.borrow_mut().push_back(format!("<post>{name}</post>"));
                    }
                }
            }
        };
        let next = |_| lines.borrow_mut().pop_front();
        let want = format!("<post>{text}</post>");
        assert_eq!(woken(&next, &post, text, &want), want);
    }
}
