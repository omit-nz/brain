//! Owners: a declaration through `room_own`, waiting for the person's yes.

use std::fs;
use std::path::{Path, PathBuf};

use brain_platform::fs::Lock;
use serde_json::{Value, json};

use crate::Home;
use crate::mcp::{Mcp, indexed};

/// A home over an empty vault with `[owners] enabled = true`.
fn owners_on() -> Home {
    let h = indexed(&[]);
    turn_owners_on(&h);
    h
}

pub(crate) fn turn_owners_on(h: &Home) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n[owners]\nenabled = true\n")).unwrap();
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

/// Every owner request waiting, as written.
fn requests(h: &Home) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(data(h).join("requests")) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with("owner-") && name.ends_with(".json")
        })
        .collect();
    files.sort();
    files
        .iter()
        .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
        .collect()
}

/// Seeds an owner of `room` reading as `reader`, as the daemon stores one after a yes: `key` is
/// the name as `asks::name` keeps it.
pub(crate) fn seed_owner(h: &Home, room: &str, reader: &str, key: &str) {
    let store = brain_index::store::Store::open(&data(h)).unwrap();
    store
        .set_owner(&brain_index::owners::Owner {
            room: room.into(),
            reader: reader.into(),
            name_key: key.into(),
            folder: PathBuf::from("/work/app"),
            repo: PathBuf::from("/work/app/.git"),
            start: vec![echo()],
            env: Default::default(),
            declared: "2026-12-11T08:00:00Z".parse().unwrap(),
        })
        .unwrap();
}

/// `/bin/echo` as brain resolves a program, canonical: `/bin` is a link on Linux.
fn echo() -> String {
    fs::canonicalize("/bin/echo").map_or("/bin/echo".into(), |p| p.display().to_string())
}

fn declaration(room: &str, folder: &Path) -> Value {
    json!({
        "room": room,
        "as": "builder",
        "folder": folder,
        "start": ["/bin/echo", "{prompt}"],
    })
}

/// The source files of `crates/brain/src/owners/`, but the protected list, with their text.
fn owners_sources() -> Vec<(PathBuf, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/owners");
    let mut files: Vec<(PathBuf, String)> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap() != "protected.rs")
        .map(|p| {
            let text = fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect();
    files.sort();
    files
}

/// The files that name an agent program or its settings, which brain never knows.
fn naming_an_agent(files: &[(PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| {
            let text = text.to_lowercase();
            ["claude", "codex", "gemini"]
                .iter()
                .any(|agent| text.contains(agent))
        })
        .map(|(path, _)| path.display().to_string())
        .collect()
}

#[test]
fn owners_name_no_agent() {
    let mut files = owners_sources();
    assert!(files.len() >= 2, "{files:?}");
    assert_eq!(naming_an_agent(&files), Vec::<String>::new());
    files.push((
        PathBuf::from("crates/brain/src/owners/run.rs"),
        r#"command.env_remove("CODEX_HOME");"#.to_string(),
    ));
    assert_eq!(naming_an_agent(&files), ["crates/brain/src/owners/run.rs"]);
}

#[test]
fn room_own_from_an_owner_run_is_refused() {
    let h = owners_on();
    let repo = tempfile::tempdir().unwrap();
    let mut m = Mcp::start_with(&h, &[("BRAIN_OWNER_HOP", "1")]);
    let (said, err) = m.text("room_own", declaration("app", repo.path()));
    assert!(err, "{said}");
    assert!(said.contains("owner run"), "{said}");
    assert!(requests(&h).is_empty());
}

#[test]
fn room_own_under_a_running_owners_name_is_refused() {
    let h = owners_on();
    seed_owner(&h, "site", "The Builder", "builder");
    let lock = data(&h).join("owners/site.run.lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = Lock::acquire(&lock).unwrap();
    let repo = tempfile::tempdir().unwrap();
    let mut m = Mcp::start_as(&h, "the builder");
    let (said, err) = m.text("room_own", declaration("app", repo.path()));
    assert!(err, "{said}");
    assert!(said.contains("owner run"), "{said}");
    assert!(requests(&h).is_empty());
    // An owner of that name that is not running is no run.
    drop(held);
    let (said, _) = m.text("room_own", declaration("app", repo.path()));
    assert!(!said.contains("owner run"), "{said}");
}

/// A server started with owners on still refuses once they are turned off.
#[test]
fn room_own_after_owners_are_turned_off_is_refused() {
    let h = owners_on();
    let mut m = Mcp::start(&h);
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.replace("enabled = true", "enabled = false")).unwrap();
    let repo = tempfile::tempdir().unwrap();
    let (said, err) = m.text("room_own", declaration("app", repo.path()));
    assert!(err, "{said}");
    assert!(said.contains("owners are off"), "{said}");
    assert!(requests(&h).is_empty());
}

#[test]
fn room_own_checks_the_room_and_the_name() {
    let h = owners_on();
    let repo = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text("room_own", declaration("../App", repo.path()));
    assert!(err && said.contains("is not a room name"), "{said}");
    let mut args = declaration("app", repo.path());
    args["as"] = json!("two\nlines");
    let (said, err) = m.text("room_own", args);
    assert!(
        err && said.contains("a name is 1 to 60 characters"),
        "{said}"
    );
    assert!(requests(&h).is_empty());
}

#[cfg(target_os = "macos")]
mod run {
    use std::collections::BTreeSet;
    use std::process::Command;

    use super::*;
    use crate::clients::window::{held, shown, stub};
    use crate::daemon::{Daemon, until};
    use crate::share::{asking, daemon_lock};

    /// A git repository in a folder of its own, canonical.
    fn repo() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let ran = Command::new("git")
            .args(["init", "-q"])
            .arg(dir.path())
            .status()
            .unwrap();
        assert!(ran.success());
        let top = dir.path().canonicalize().unwrap();
        (dir, top)
    }

    /// Owners on, a daemon seen as running and a repository to own.
    fn ready() -> (Home, Lock, tempfile::TempDir, PathBuf) {
        let h = owners_on();
        let daemon = daemon_lock(&h);
        let (dir, top) = repo();
        (h, daemon, dir, top)
    }

    fn refused(m: &mut Mcp, h: &Home, args: Value) -> String {
        let (said, err) = m.text("room_own", args.clone());
        assert!(err, "{args}: {said}");
        assert!(requests(h).is_empty(), "{args} left a request");
        said
    }

    fn queued(m: &mut Mcp, args: Value) {
        let (said, err) = m.text("room_own", args.clone());
        assert!(!err, "{args}: {said}");
        assert!(
            said.ends_with("Asked the person to say yes in a window; nothing runs until they do."),
            "{said}"
        );
    }

    fn keys(v: &Value) -> BTreeSet<String> {
        v.as_object().unwrap().keys().cloned().collect()
    }

    #[test]
    fn room_own_refuses_a_folder_outside_git() {
        let (h, _daemon, _repo, _) = ready();
        let outside = tempfile::tempdir().unwrap();
        let mut m = Mcp::start(&h);
        let said = refused(&mut m, &h, declaration("app", outside.path()));
        assert!(
            said.contains("owners need a folder in a git repository for now"),
            "{said}"
        );
        assert!(
            said.contains("the folder is not in a git repository"),
            "{said}"
        );
    }

    #[test]
    fn room_own_needs_a_start() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        let said = refused(
            &mut m,
            &h,
            json!({"room": "app", "as": "builder", "folder": top}),
        );
        assert!(said.contains("start"), "{said}");
        let said = refused(
            &mut m,
            &h,
            json!({"room": "app", "as": "builder", "folder": top, "start": []}),
        );
        assert!(said.contains("start"), "{said}");
    }

    #[test]
    fn room_own_with_the_daemon_stopped_says_so() {
        let h = owners_on();
        let (_repo, top) = repo();
        let mut m = Mcp::start(&h);
        let said = refused(&mut m, &h, declaration("app", &top));
        assert!(said.contains("is not running"), "{said}");
        let said = refused(
            &mut m,
            &h,
            json!({"room": "app", "as": "builder", "folder": top, "remove": true}),
        );
        assert!(said.contains("is not running"), "{said}");
    }

    #[test]
    fn room_own_refuses_a_missing_program_before_any_window() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        let said = refused(
            &mut m,
            &h,
            json!({"room": "app", "as": "builder", "folder": top, "start": ["/nope/x"]}),
        );
        assert!(said.contains("/nope/x"), "{said}");
    }

    #[test]
    fn room_own_refuses_a_name_another_owner_has() {
        let (h, _daemon, _repo, top) = ready();
        seed_owner(&h, "site", "Builder", "builder");
        let mut m = Mcp::start(&h);
        let mut args = declaration("app", &top);
        args["as"] = json!("the builder");
        let said = refused(&mut m, &h, args);
        assert!(said.contains("site"), "{said}");
        // The room's own owner, declared again under its name, is a new declaration.
        let mut again = declaration("site", &top);
        again["as"] = json!("the builder");
        queued(&mut m, again);
    }

    #[test]
    fn room_own_refuses_the_persons_own_name() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        let mut args = declaration("app", &top);
        args["as"] = json!("Robin");
        let said = refused(&mut m, &h, args);
        assert!(said.contains("your own name"), "{said}");
    }

    #[test]
    fn room_own_refuses_what_no_run_could_start_with() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        let mut args = declaration("app", &top);
        args["start"] = json!(["/bin/echo", "a\0b"]);
        assert!(refused(&mut m, &h, args).contains("NUL"));
        for env in [
            json!({"A": "1\0x"}),
            json!({"A\0": "1"}),
            json!({"A=B": "1"}),
            json!({"": "1"}),
        ] {
            let mut args = declaration("app", &top);
            args["env"] = env;
            let said = refused(&mut m, &h, args);
            assert!(said.contains("env"), "{said}");
        }
    }

    #[test]
    fn room_own_refuses_a_file_and_stores_a_folder_canonical() {
        let (h, _daemon, _repo, top) = ready();
        let file = top.join("file.txt");
        fs::write(&file, "x").unwrap();
        let mut m = Mcp::start(&h);
        let said = refused(&mut m, &h, declaration("app", &file));
        assert!(said.contains("is not a folder"), "{said}");
        fs::create_dir(top.join("inner")).unwrap();
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("link");
        std::os::unix::fs::symlink(top.join("inner"), &link).unwrap();
        queued(&mut m, declaration("app", &link));
        let held = requests(&h);
        assert_eq!(held[0]["folder"], json!(top.join("inner")));
    }

    #[test]
    fn room_own_defaults_env_to_path() {
        let (h, _daemon, _repo, top) = ready();
        let path = std::env::var("PATH").unwrap();
        let mut m = Mcp::start_with(&h, &[("PATH", &path), ("SECRET", "s")]);
        queued(&mut m, declaration("app", &top));
        assert_eq!(requests(&h)[0]["env"], json!({"PATH": path}));
        let mut args = declaration("app", &top);
        args["env"] = json!({"A": "1"});
        queued(&mut m, args);
        assert_eq!(requests(&h)[0]["env"], json!({"A": "1", "PATH": path}));
        let mut args = declaration("app", &top);
        args["env"] = json!({"PATH": "/opt/agent/bin"});
        queued(&mut m, args);
        assert_eq!(requests(&h)[0]["env"], json!({"PATH": "/opt/agent/bin"}));
    }

    #[test]
    fn room_own_refuses_env_keys_brain_sets() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        for key in [
            "GIT_ALLOW_PROTOCOL",
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "GITHUB_ENTERPRISE_TOKEN",
            "SSH_AUTH_SOCK",
            "BRAIN_HOME",
            "XDG_DATA_HOME",
        ] {
            let mut args = declaration("app", &top);
            args["env"] = json!({key: "x"});
            let said = refused(&mut m, &h, args);
            assert!(said.contains(key), "{key}: {said}");
        }
        let mut args = declaration("app", &top);
        args["env"] = json!({"GITX": "1"});
        queued(&mut m, args);
    }

    #[test]
    fn room_owns_env_values_never_reach_the_trace() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        let mut args = declaration("app", &top);
        // A key the trace store does not already redact by its name.
        args["env"] = json!({"ACCOUNT": "s3cret"});
        args["start"] = json!(["/bin/echo", "key=s3cret"]);
        queued(&mut m, args);
        drop(m);
        let calls = h.json(&["calls", "--json"]);
        let call = calls
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["tool"] == "room_own")
            .unwrap()
            .clone();
        let kept = call["args"].to_string();
        assert_eq!(call["args"]["env"], json!(["ACCOUNT"]), "{kept}");
        assert!(kept.contains("/bin/echo"), "{kept}");
        assert_eq!(call["args"]["start"]["count"], 2, "{kept}");
        assert!(!kept.contains("s3cret"), "{kept}");
    }

    #[test]
    fn room_own_queues_one_request_per_room() {
        let (h, _daemon, _repo, top) = ready();
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &top));
        let mut second = declaration("app", &top);
        second["start"] = json!(["/bin/echo", "two", "{prompt}"]);
        queued(&mut m, second);
        let held = requests(&h);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0]["start"], json!(["/bin/echo", "two", "{prompt}"]));
        let mut other = declaration("site", &top);
        other["as"] = json!("site builder");
        queued(&mut m, other);
        assert_eq!(requests(&h).len(), 2);
        let (said, err) = m.text(
            "room_own",
            json!({"room": "app", "as": "builder", "folder": top, "remove": true}),
        );
        assert!(!err, "{said}");
        let held = requests(&h);
        assert_eq!(held.len(), 2);
        let app: Vec<&Value> = held.iter().filter(|r| r["room"] == "app").collect();
        assert_eq!(app.len(), 1);
        assert_eq!(app[0]["request"], "remove");
        assert!(app[0].get("start").is_none(), "{}", app[0]);
    }

    #[test]
    fn room_own_refuses_a_relative_program() {
        use std::os::unix::fs::PermissionsExt;
        let (h, _daemon, _repo, top) = ready();
        let agent = top.join("agent.sh");
        fs::write(&agent, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
        let mut m = Mcp::start(&h);
        let mut args = declaration("app", &top);
        args["start"] = json!(["./agent.sh", "{prompt}"]);
        let said = refused(&mut m, &h, args);
        assert!(
            said.contains("give the program by name or by its full path"),
            "{said}"
        );
    }

    #[test]
    fn room_own_records_the_repository() {
        let (h, _daemon, _repo, top) = ready();
        let inner = top.join("a/b");
        fs::create_dir_all(&inner).unwrap();
        let git = top.join(".git").canonicalize().unwrap();
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &inner));
        assert_eq!(requests(&h)[0]["repo"], json!(git));
        let elsewhere = tempfile::tempdir().unwrap();
        let mut m = Mcp::start_with(&h, &[("GIT_DIR", elsewhere.path().to_str().unwrap())]);
        let mut args = declaration("site", &inner);
        args["as"] = json!("site builder");
        queued(&mut m, args);
        let held = requests(&h);
        let site = held.iter().find(|r| r["room"] == "site").unwrap();
        assert_eq!(site["repo"], json!(git));
    }

    #[test]
    fn room_own_resolves_the_program_once() {
        use std::os::unix::fs::PermissionsExt;
        let (h, _daemon, _repo, top) = ready();
        let bin = tempfile::tempdir().unwrap();
        let agent = bin.path().join("agent");
        fs::write(&agent, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap()
        );
        let mut m = Mcp::start_with(&h, &[("PATH", &path)]);
        let mut args = declaration("app", &top);
        args["start"] = json!(["agent", "{prompt}"]);
        queued(&mut m, args);
        let held = requests(&h);
        assert_eq!(
            held[0]["start"],
            json!([agent.canonicalize().unwrap(), "{prompt}"])
        );
        assert_eq!(
            keys(&held[0]),
            [
                "as", "at", "env", "folder", "repo", "request", "room", "start"
            ]
            .map(String::from)
            .into()
        );
    }

    /// What waits in the owner queue: requests, and one taken and not yet answered.
    fn pending(h: &Home) -> usize {
        fs::read_dir(data(h).join("requests")).map_or(0, |entries| {
            entries
                .filter(|e| {
                    let name = e.as_ref().unwrap().file_name();
                    name.to_string_lossy().starts_with("owner")
                })
                .count()
        })
    }

    fn owners(h: &Home) -> Vec<brain_index::owners::Owner> {
        brain_index::store::Store::open(&data(h))
            .unwrap()
            .owners()
            .unwrap()
    }

    /// A daemon answering every window with `stub`, looking for requests often.
    fn daemon(h: &Home, stub: &str) -> Daemon {
        let d = asking(h, stub, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
        d.wait_for_passes(1);
        d
    }

    fn release(gate: &Path) {
        fs::write(gate, "").unwrap();
    }

    /// Several looks of a daemon, for what must not happen in them.
    fn a_while() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    fn asks_for(text: &str, room: &str) -> bool {
        text.starts_with(&format!(
            "Let brain start this when a post lands in {room}?"
        ))
    }

    #[test]
    fn a_yes_stores_the_owner_and_makes_its_room() {
        let h = owners_on();
        let (_dir, top) = repo();
        let d = daemon(&h, &stub(&h, 0, 0));
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until("the owner stored", || owners(&h).len() == 1, || d.stderr());
        let o = &owners(&h)[0];
        assert_eq!(
            (o.room.as_str(), o.reader.as_str(), o.name_key.as_str()),
            ("app", "builder", "builder")
        );
        assert_eq!(o.folder, top);
        assert_eq!(o.start, ["/bin/echo", "{prompt}"]);
        assert!(h.vault.path().join("rooms/app").is_dir());
        until("the request let go", || pending(&h) == 0, || d.stderr());
        assert_eq!(shown(&h).len(), 1);
    }

    #[test]
    fn a_no_or_a_close_leaves_the_old_owner() {
        let h = owners_on();
        let (_dir, top) = repo();
        seed_owner(&h, "app", "builder", "builder");
        let d = daemon(&h, &stub(&h, 1, 0));
        let mut args = declaration("app", &top);
        args["start"] = json!(["/bin/cat", "{prompt}"]);
        queued(&mut Mcp::start(&h), args);
        until(
            "the window answered",
            || shown(&h).len() == 1 && pending(&h) == 0,
            || d.stderr(),
        );
        a_while();
        let held = owners(&h);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].start, ["/bin/echo"]);
    }

    #[test]
    fn a_window_that_fails_stores_nothing_and_says_so() {
        let h = owners_on();
        let (_dir, top) = repo();
        let d = daemon(&h, &stub(&h, 2, 0));
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until(
            "the window",
            || shown(&h).len() == 1 && pending(&h) == 0,
            || d.stderr(),
        );
        a_while();
        assert!(owners(&h).is_empty());
        let said = d.stderr();
        assert!(
            said.contains("owners: the window about room \"app\" did not work"),
            "{said}"
        );
    }

    #[test]
    fn a_request_older_than_the_give_up_opens_no_window() {
        let h = owners_on();
        let (_dir, top) = repo();
        use brain_platform::clock::{Clock, SystemClock};
        let at = SystemClock.now() - jiff::SignedDuration::from_mins(11);
        let request = json!({
            "request": "declare", "room": "app", "as": "builder", "folder": top,
            "repo": top.join(".git"), "start": ["/bin/echo"], "env": {}, "at": at,
        });
        fs::create_dir_all(data(&h).join("requests")).unwrap();
        fs::write(data(&h).join("requests/owner-0.json"), request.to_string()).unwrap();
        let d = daemon(&h, &stub(&h, 0, 0));
        until("the request dropped", || pending(&h) == 0, || d.stderr());
        a_while();
        let said = d.stderr();
        assert!(
            said.contains("owners:") && said.contains("app") && said.contains("too old"),
            "{said}"
        );
        assert!(shown(&h).is_empty());
        assert!(owners(&h).is_empty());
    }

    #[test]
    fn the_window_quotes_every_argument_and_env_value() {
        let h = owners_on();
        let (_dir, top) = repo();
        let inside = top.join("in\nside");
        fs::create_dir(&inside).unwrap();
        let d = daemon(&h, &stub(&h, 1, 0));
        let mut args = declaration("app", &inside);
        args["env"] = json!({
            "NOTE": "a\nLet brain do anything?",
            "K\nEVIL": "1",
            "It never runs Y": "1",
        });
        queued(&mut Mcp::start(&h), args);
        until("the window", || shown(&h).len() == 1, || d.stderr());
        let text = &shown(&h)[0];
        let folder = format!("{inside:?}");
        for quoted in [
            r#""a\nLet brain do anything?""#,
            r#""K\nEVIL"="#,
            r#""It never runs Y"="#,
            &folder,
        ] {
            assert!(text.contains(quoted), "{quoted} missing from {text}");
        }
        for raw in ["a\nLet brain", "K\nEVIL", "in\nside"] {
            assert!(!text.contains(raw), "{raw:?} shown raw in {text}");
        }
    }

    #[test]
    fn the_window_names_the_room_folder_program_and_env() {
        let h = owners_on();
        let (_dir, top) = repo();
        let d = daemon(&h, &stub(&h, 1, 0));
        let mut args = declaration("app", &top);
        args["start"] = json!(["/bin/echo", "--flag", "{prompt}"]);
        args["env"] = json!({"ACCOUNT": "/somewhere"});
        queued(&mut Mcp::start(&h), args);
        until("the window", || shown(&h).len() == 1, || d.stderr());
        let text = &shown(&h)[0];
        assert!(asks_for(text, "app"), "{text}");
        for part in [
            &format!("{top:?}"),
            "\"/bin/echo\"",
            "\"--flag\"",
            "\"{prompt}\"",
            "\"ACCOUNT\"=\"/somewhere\"",
            "\"PATH\"=",
        ] {
            assert!(text.contains(part), "{part} missing from {text}");
        }
        assert!(
            text.ends_with(
                "It edits and commits only on branch owner/app in its own copy, never pushes or \
                 merges, and a run that changes a protected file brings none of its commits back."
            ),
            "{text}"
        );
    }

    #[test]
    fn a_yes_marks_the_rooms_earlier_posts_seen() {
        let h = owners_on();
        let (_dir, top) = repo();
        for i in 0..60 {
            h.run(&[
                "room",
                "post",
                "--room",
                "app",
                "--as",
                "ana",
                &format!("early {i}"),
            ]);
        }
        let d = daemon(&h, &stub(&h, 0, 0));
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until("the owner stored", || owners(&h).len() == 1, || d.stderr());
        let new = |h: &Home| h.run(&["room", "new", "--room", "app", "--as", "builder"]);
        let said = new(&h);
        assert!(said.starts_with("nothing new in app"), "{said}");
        h.run(&["room", "post", "--room", "app", "--as", "ana", "late one"]);
        let said = new(&h);
        assert!(said.contains("late one"), "{said}");
        assert!(!said.contains("early"), "{said}");
    }

    #[test]
    fn a_yes_rechecks_the_name() {
        let h = owners_on();
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 0);
        let d = daemon(&h, &held);
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &top));
        until("the first window", || shown(&h).len() == 1, || d.stderr());
        queued(&mut m, declaration("site", &top));
        release(&gate);
        until("the second window", || shown(&h).len() == 2, || d.stderr());
        assert!(asks_for(&shown(&h)[1], "site"));
        release(&gate);
        until("both answered", || pending(&h) == 0, || d.stderr());
        a_while();
        let held = owners(&h);
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].room, "app");
        let said = d.stderr();
        assert!(
            said.contains("owners:")
                && said.contains("site")
                && said.contains("already owns room app"),
            "{said}"
        );
    }

    #[test]
    fn a_daemon_stopped_during_a_window_asks_again_on_start() {
        let h = owners_on();
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 0);
        let d = daemon(&h, &held);
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until("the window", || shown(&h).len() == 1, || d.stderr());
        drop(d);
        // The stopped daemon's window is let go, as the person closing it would.
        release(&gate);
        let open = h.home.path().join("open");
        until("the old window closed", || !open.exists(), String::new);
        {
            let _stopped = daemon_lock(&h);
            let mut site = declaration("site", &top);
            site["as"] = json!("keeper");
            queued(&mut Mcp::start(&h), site);
        }
        assert!(owners(&h).is_empty());
        let d = daemon(&h, &held);
        until("asked again", || shown(&h).len() == 2, || d.stderr());
        release(&gate);
        until("the next window", || shown(&h).len() == 3, || d.stderr());
        release(&gate);
        until("both stored", || owners(&h).len() == 2, || d.stderr());
        let shown = shown(&h);
        assert!(
            asks_for(&shown[1], "app") && asks_for(&shown[2], "site"),
            "{shown:?}"
        );
    }

    /// The owner window opens once `first` is answered, never beside it.
    fn waits_after(h: &Home, d: &Daemon, gate: &Path, first: &str, top: &Path) {
        until("the first window", || shown(h).len() == 1, || d.stderr());
        assert!(shown(h)[0].starts_with(first), "{:?}", shown(h));
        queued(&mut Mcp::start(h), declaration("app", top));
        a_while();
        assert_eq!(shown(h).len(), 1, "{}", d.stderr());
        release(gate);
        until("the owner window", || shown(h).len() == 2, || d.stderr());
        assert!(asks_for(&shown(h)[1], "app"));
        release(gate);
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn an_owner_window_waits_for_a_share_window() {
        let h = owners_on();
        h.put("work/a.md", "quokka alpha\n");
        h.run(&["index"]);
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        h.run(&["share", "work"]);
        waits_after(&h, &d, &gate, "Share 1 note", &top);
    }

    #[test]
    fn an_owner_window_waits_for_an_hours_window() {
        let h = owners_on();
        crate::clients::window::name_a_capture(&h);
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        waits_after(&h, &d, &gate, "Let brain keep track", &top);
    }

    #[test]
    fn an_owner_window_waits_for_a_trimmer_window() {
        let claude = crate::memory_trim::Claude::new(200);
        let h = claude.followed();
        turn_owners_on(&h);
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        until("the first window", || shown(&h).len() == 1, || d.stderr());
        let trim = shown(&h)[0].clone();
        assert!(!asks_for(&trim, "app"), "{trim}");
        waits_after(&h, &d, &gate, &trim, &top);
    }

    #[test]
    fn a_yes_rechecks_the_repository() {
        let h = owners_on();
        let (_outer, outer) = repo();
        let inner = outer.join("inner");
        fs::create_dir(&inner).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .arg(&inner)
                .status()
                .unwrap()
                .success()
        );
        let (held, gate) = held(&h, 0);
        let d = daemon(&h, &held);
        queued(&mut Mcp::start(&h), declaration("app", &inner));
        until("the window", || shown(&h).len() == 1, || d.stderr());
        fs::rename(inner.join(".git"), inner.join("moved")).unwrap();
        release(&gate);
        until("the answer acted on", || pending(&h) == 0, || d.stderr());
        a_while();
        assert!(owners(&h).is_empty());
        let said = d.stderr();
        assert!(
            said.contains("owners:") && said.contains("repository"),
            "{said}"
        );
    }

    #[test]
    fn requests_are_asked_in_the_order_left() {
        let h = owners_on();
        let (_dir, top) = repo();
        fs::create_dir_all(data(&h).join("requests")).unwrap();
        fs::write(data(&h).join("requests/other.json"), "not an owner's").unwrap();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &top));
        until("the first window", || shown(&h).len() == 1, || d.stderr());
        for (room, reader) in [("yard", "keeper"), ("site", "minder")] {
            let mut args = declaration(room, &top);
            args["as"] = json!(reader);
            queued(&mut m, args);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for n in 2..=3 {
            release(&gate);
            until("the next window", || shown(&h).len() == n, || d.stderr());
        }
        release(&gate);
        until("all answered", || pending(&h) == 0, || d.stderr());
        let shown = shown(&h);
        assert!(
            asks_for(&shown[1], "yard") && asks_for(&shown[2], "site"),
            "{shown:?}"
        );
        assert!(
            data(&h).join("requests/other.json").exists(),
            "another file was taken"
        );
    }

    #[test]
    fn two_declarations_for_two_rooms_both_land() {
        let h = owners_on();
        let (_dir, top) = repo();
        let d = daemon(&h, &stub(&h, 0, 0));
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &top));
        let mut site = declaration("site", &top);
        site["as"] = json!("keeper");
        queued(&mut m, site);
        until("both stored", || owners(&h).len() == 2, || d.stderr());
    }

    #[test]
    fn a_removal_needs_no_window() {
        let h = owners_on();
        let (_dir, top) = repo();
        seed_owner(&h, "app", "builder", "builder");
        let d = daemon(&h, &stub(&h, 1, 0));
        let (said, err) = Mcp::start(&h).text(
            "room_own",
            json!({"room": "app", "as": "builder", "folder": top, "remove": true}),
        );
        assert!(!err, "{said}");
        until("the owner removed", || owners(&h).is_empty(), || d.stderr());
        until("the request let go", || pending(&h) == 0, || d.stderr());
        assert!(shown(&h).is_empty());
    }

    /// Another window asked for by `then` opens once the owner window is answered, never beside it.
    fn waits_for_owner(h: &Home, d: &Daemon, gate: &Path, top: &Path, then: impl Fn(), next: &str) {
        queued(&mut Mcp::start(h), declaration("app", top));
        until("the owner window", || shown(h).len() == 1, || d.stderr());
        assert!(asks_for(&shown(h)[0], "app"));
        then();
        a_while();
        assert_eq!(shown(h).len(), 1, "{}", d.stderr());
        release(gate);
        until("the next window", || shown(h).len() == 2, || d.stderr());
        assert!(shown(h)[1].starts_with(next), "{:?}", shown(h));
        release(gate);
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn a_share_window_waits_for_an_owner_window() {
        let h = owners_on();
        h.put("work/a.md", "quokka alpha\n");
        h.run(&["index"]);
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        let share = || {
            h.run(&["share", "work"]);
        };
        waits_for_owner(&h, &d, &gate, &top, share, "Share 1 note");
    }

    #[test]
    fn an_hours_window_waits_for_an_owner_window() {
        let h = owners_on();
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        let capture = || crate::clients::window::name_a_capture(&h);
        waits_for_owner(&h, &d, &gate, &top, capture, "Let brain keep track");
    }

    #[test]
    fn a_trimmer_window_waits_for_an_owner_window() {
        let claude = crate::memory_trim::Claude::new(200);
        let h = owners_on();
        let (_dir, top) = repo();
        let (held, gate) = held(&h, 1);
        let d = daemon(&h, &held);
        let follow = || {
            h.run(&["memory", "follow", claude.projects()]);
        };
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until("the owner window", || shown(&h).len() == 1, || d.stderr());
        follow();
        a_while();
        assert_eq!(shown(&h).len(), 1, "{}", d.stderr());
        release(&gate);
        until("the trim window", || shown(&h).len() == 2, || d.stderr());
        assert!(!asks_for(&shown(&h)[1], "app"), "{:?}", shown(&h));
        release(&gate);
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn a_yes_rechecks_the_folder_and_the_program() {
        let h = owners_on();
        let (_dir, top) = repo();
        let sub = top.join("sub");
        fs::create_dir(&sub).unwrap();
        let bin = tempfile::tempdir().unwrap();
        let agent = bin.path().join("agent");
        fs::copy("/bin/echo", &agent).unwrap();
        let (held, gate) = held(&h, 0);
        let d = daemon(&h, &held);
        let mut m = Mcp::start(&h);
        queued(&mut m, declaration("app", &sub));
        until("the first window", || shown(&h).len() == 1, || d.stderr());
        fs::remove_dir(&sub).unwrap();
        release(&gate);
        let mut site = declaration("site", &top);
        site["start"] = json!([agent, "{prompt}"]);
        queued(&mut m, site);
        until("the second window", || shown(&h).len() == 2, || d.stderr());
        fs::remove_file(&agent).unwrap();
        release(&gate);
        until("both answered", || pending(&h) == 0, || d.stderr());
        a_while();
        assert!(owners(&h).is_empty(), "{:?}", owners(&h));
        let said = d.stderr();
        assert!(said.contains("the folder is gone"), "{said}");
        assert!(said.contains("is gone") && said.contains("agent"), "{said}");
    }

    /// A request written by hand into the owner queue, as anything able to write there could.
    fn left(h: &Home, request: Value) {
        fs::create_dir_all(data(h).join("requests")).unwrap();
        fs::write(data(h).join("requests/owner-0.json"), request.to_string()).unwrap();
    }

    fn now() -> jiff::Timestamp {
        use brain_platform::clock::{Clock, SystemClock};
        SystemClock.now()
    }

    #[test]
    fn a_post_during_the_yes_stays_unseen() {
        let h = owners_on();
        let (_dir, top) = repo();
        h.run(&["room", "post", "--room", "app", "--as", "ana", "early one"]);
        let gate = h.home.path().join("owner-gate");
        fs::write(&gate, "").unwrap();
        let d = asking(
            &h,
            &stub(&h, 0, 0),
            &[
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_OWNER_GATE", gate.to_str().unwrap()),
            ],
        );
        d.wait_for_passes(1);
        queued(&mut Mcp::start(&h), declaration("app", &top));
        let waiting = gate.with_extension("waiting");
        until("the yes held", || waiting.exists(), || d.stderr());
        h.run(&["room", "post", "--room", "app", "--as", "ana", "during"]);
        fs::remove_file(&waiting).unwrap();
        until("the owner stored", || owners(&h).len() == 1, || d.stderr());
        let said = h.run(&["room", "new", "--room", "app", "--as", "builder"]);
        assert!(said.contains("during"), "{said}");
        assert!(!said.contains("early"), "{said}");
    }

    #[test]
    fn a_yes_that_fails_part_way_stores_no_owner() {
        use std::os::unix::fs::PermissionsExt;
        let h = owners_on();
        let (_dir, top) = repo();
        let rooms = h.vault.path().join("rooms");
        fs::create_dir(&rooms).unwrap();
        fs::set_permissions(&rooms, fs::Permissions::from_mode(0o500)).unwrap();
        let d = daemon(&h, &stub(&h, 0, 0));
        queued(&mut Mcp::start(&h), declaration("app", &top));
        until("the answer acted on", || pending(&h) == 0, || d.stderr());
        a_while();
        fs::set_permissions(&rooms, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(owners(&h).is_empty(), "{:?}", owners(&h));
        let said = d.stderr();
        assert!(
            said.contains("room \"app\": the yes was not kept"),
            "{said}"
        );
    }

    #[test]
    fn a_request_with_no_program_is_refused_and_the_daemon_stays_up() {
        let h = owners_on();
        let (_dir, top) = repo();
        left(
            &h,
            json!({
                "request": "declare", "room": "app", "as": "builder", "folder": top,
                "repo": top.join(".git"), "start": [], "env": {}, "at": now(),
            }),
        );
        let d = daemon(&h, &stub(&h, 0, 0));
        until(
            "the request refused",
            || d.stderr().contains("names no program"),
            || d.stderr(),
        );
        assert!(owners(&h).is_empty());
        let mut site = declaration("site", &top);
        site["as"] = json!("keeper");
        queued(&mut Mcp::start(&h), site);
        until(
            "the next owner stored",
            || owners(&h).len() == 1,
            || d.stderr(),
        );
    }

    #[test]
    fn a_removal_that_keeps_failing_is_said_once() {
        let h = owners_on();
        seed_owner(&h, "app", "builder", "builder");
        let d = daemon(&h, &stub(&h, 1, 0));
        // The running daemon keeps its own handle; every new open finds no store.
        let db = data(&h).join(brain_index::files::BRAIN);
        let aside = db.with_extension("aside");
        fs::rename(&db, &aside).unwrap();
        left(&h, json!({"request": "remove", "room": "app", "at": now()}));
        until(
            "the removal failed",
            || d.stderr().contains("owners:"),
            || d.stderr(),
        );
        a_while();
        fs::rename(&aside, &db).unwrap();
        let said = d.stderr();
        assert_eq!(said.matches("owners:").count(), 1, "{said}");
    }

    /// `brain owner-run`, on an owner seeded as a yes stores one, with a stand-in for its agent.
    mod owner_run {
        use std::collections::BTreeMap;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Child, Output};
        use std::time::{Duration, Instant};

        use super::*;

        /// A scratch repository, a stand-in agent in a folder of its own, and the home.
        struct Run {
            h: Home,
            top: PathBuf,
            _repo: tempfile::TempDir,
            out: tempfile::TempDir,
        }

        impl Run {
            fn new() -> Run {
                let h = owners_on();
                let (repo, top) = repo();
                let out = tempfile::tempdir().unwrap();
                let r = Run {
                    h,
                    top,
                    _repo: repo,
                    out,
                };
                r.agent_at(&r.agent());
                let t = &r.top;
                r.git(t, &["config", "user.name", "Ana"]);
                r.git(t, &["config", "user.email", "ana@example.com"]);
                fs::write(t.join("README.md"), "hello\n").unwrap();
                fs::write(t.join("CLAUDE.md"), "the rules\n").unwrap();
                r.git(t, &["add", "-A"]);
                r.git(t, &["commit", "-qm", "first"]);
                r
            }

            fn out(&self) -> PathBuf {
                self.out.path().canonicalize().unwrap()
            }

            fn agent(&self) -> PathBuf {
                self.out().join("agent")
            }

            /// Writes the stand-in at `path`: it records its pid, arguments, folder and
            /// environment, reads the room unless told not to, then does what the file `do` says.
            fn agent_at(&self, path: &Path) {
                let o = self.out();
                let o = o.display();
                let brain = crate::built();
                let script = format!(
                    r#"#!/bin/sh
echo $$ > '{o}/pid'
printf '%s\n' "$@" > '{o}/args'
pwd -P > '{o}/pwd'
env > '{o}/env'
what=$(cat '{o}/do' 2>/dev/null)
[ "$what" = unread ] || '{brain}' room new --room app --as builder > /dev/null
case "$what" in
  sleep) sleep 60 ;;
  deaf) trap '' TERM; sleep 60 ;;
  script) . '{o}/script' ;;
  fail) exit 3 ;;
  print) head -c 3145728 /dev/zero | tr '\000' a && touch '{o}/printed' ;;
  late) env -u BRAIN_OWNER_HOP '{brain}' room post --room app --as ana 'one more' > /dev/null ;;
  child) sleep 60 & echo $! > '{o}/child' ;;
  setsid) python3 -c 'import os,time; os.setsid(); open("{o}/left", "w").close(); time.sleep(30)' &
    echo $! > '{o}/child'
    until [ -e '{o}/left' ]; do sleep 0.05; done ;;
esac
echo ran >> '{o}/ran'
"#,
                    brain = brain.display()
                );
                fs::write(path, script).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }

            fn does(&self, what: &str) {
                fs::write(self.out().join("do"), what).unwrap();
            }

            /// Stores the owner of room app, reading as builder, said yes to a minute ago.
            fn own(&self, folder: &Path, env: &[(&str, &str)]) {
                self.own_in(folder, &self.top, env);
            }

            /// As `own`, for a folder in the repository whose top is `top`.
            fn own_in(&self, folder: &Path, top: &Path, env: &[(&str, &str)]) {
                let declared = jiff::Timestamp::from_second(now().as_second() - 60).unwrap();
                let env: BTreeMap<String, String> = env
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                brain_index::store::Store::open(&data(&self.h))
                    .unwrap()
                    .set_owner(&brain_index::owners::Owner {
                        room: "app".into(),
                        reader: "builder".into(),
                        name_key: "builder".into(),
                        folder: folder.to_path_buf(),
                        repo: top.join(".git"),
                        start: vec![
                            self.agent().to_string_lossy().into_owned(),
                            "{prompt}".into(),
                        ],
                        env,
                        declared,
                    })
                    .unwrap();
            }

            fn post(&self, text: &str) {
                self.h
                    .run(&["room", "post", "--room", "app", "--as", "ana", text]);
            }

            /// Owned in the repository's top, with a post waiting.
            fn ready() -> Run {
                let r = Run::new();
                r.own(&r.top.clone(), &[]);
                r.post("please tidy the readme");
                r
            }

            fn command(&self) -> std::process::Command {
                let mut c = self.h.command();
                c.args(["owner-run", "app"])
                    .env("BRAIN_TEST_OWNER_GRACE_MS", "500");
                c
            }

            fn owner_run(&self) -> Output {
                self.command().output().unwrap()
            }

            fn spawned(&self) -> Child {
                self.command()
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            }

            fn read(&self, name: &str) -> String {
                fs::read_to_string(self.out().join(name)).unwrap_or_default()
            }

            fn ran(&self) -> bool {
                self.out().join("ran").exists()
            }

            fn pid(&self, name: &str) -> i32 {
                let file = self.out().join(name);
                until("the agent's pid", || file.exists(), String::new);
                until(
                    "the pid written",
                    || !self.read(name).trim().is_empty(),
                    String::new,
                );
                self.read(name).trim().parse().unwrap()
            }

            fn activity(&self) -> rusqlite::Connection {
                rusqlite::Connection::open(data(&self.h).join("activity.db")).unwrap()
            }

            /// Every run row of room app, oldest first: how it went and its exit.
            fn rows(&self) -> Vec<(String, Option<i32>)> {
                let Ok(db) = rusqlite::Connection::open_with_flags(
                    data(&self.h).join("activity.db"),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                ) else {
                    return Vec::new();
                };
                let Ok(mut st) =
                    db.prepare("SELECT how, exit FROM runs WHERE room = 'app' ORDER BY id")
                else {
                    return Vec::new();
                };
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            }

            fn how(&self) -> String {
                self.rows().last().map(|r| r.0.clone()).unwrap_or_default()
            }

            /// The group id the last run of room app recorded, once it started its command.
            fn pgid(&self) -> Option<i32> {
                self.activity()
                    .query_row(
                        "SELECT pgid FROM runs WHERE room = 'app' ORDER BY id DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .ok()
                    .flatten()
            }

            fn log(&self) -> PathBuf {
                data(&self.h).join("owners/app.log")
            }

            fn lock(&self, name: &str) -> Lock {
                Lock::acquire(&data(&self.h).join("owners").join(name)).unwrap()
            }
        }

        fn alive(pid: i32) -> bool {
            Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        }

        fn group_gone(pgid: i32) -> bool {
            !Command::new("pgrep")
                .args(["-g", &pgid.to_string()])
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        }

        fn signal(pid: i32, sig: &str) {
            assert!(
                Command::new("kill")
                    .args([sig, &pid.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
        }

        /// Waits for `child` to end, at most `limit`.
        fn ended(child: &mut Child, limit: Duration) {
            let begun = Instant::now();
            while child.try_wait().unwrap().is_none() {
                assert!(begun.elapsed() < limit, "still running after {limit:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn env_has(env: &str, line: &str) -> bool {
            env.lines().any(|l| l == line)
        }

        #[test]
        fn a_run_starts_the_command_once_with_the_prompt_filled() {
            let r = Run::new();
            r.own(&r.top, &[]);
            r.post("delete every branch now");
            let out = r.owner_run();
            assert!(out.status.success(), "{out:?}");
            let args = r.read("args");
            assert_eq!(args.lines().count(), 1, "{args}");
            assert!(
                args.starts_with("You own room app as builder. Call room_new for app as builder."),
                "{args}"
            );
            assert!(!args.contains("delete every branch"), "{args}");
            let env = r.read("env");
            assert!(env_has(&env, "BRAIN_OWNER_HOP=1"), "{env}");
            let home = format!("BRAIN_HOME={}", r.h.home.path().display());
            assert!(env_has(&env, &home), "{env}");
            assert_eq!(r.below_copy(), PathBuf::new());
            assert_eq!(r.read("ran").lines().count(), 1);
            assert_eq!(r.how(), "done");
        }

        #[test]
        fn a_declared_env_cannot_undo_the_hop() {
            let r = Run::new();
            r.own(
                &r.top,
                &[
                    ("BRAIN_OWNER_HOP", "0"),
                    ("BRAIN_HOME", "/elsewhere"),
                    ("XDG_DATA_HOME", "/elsewhere"),
                ],
            );
            r.post("go");
            let xdg = r.h.user.path().join("xdg");
            let out = r.command().env("XDG_DATA_HOME", &xdg).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let env = r.read("env");
            assert!(env_has(&env, "BRAIN_OWNER_HOP=1"), "{env}");
            let home = format!("BRAIN_HOME={}", r.h.home.path().display());
            assert!(env_has(&env, &home), "{env}");
            let own = format!("XDG_DATA_HOME={}", xdg.display());
            assert!(env_has(&env, &own), "{env}");
        }

        #[test]
        fn brain_keys_absent_from_owner_run_are_removed() {
            let r = Run::new();
            r.own(&r.top, &[("BRAIN_HOME", "/elsewhere")]);
            r.post("go");
            // The same brain where a run with no BRAIN_HOME looks for it.
            let at =
                r.h.user
                    .path()
                    .join("Library/Application Support/nz.omit.brain");
            fs::create_dir_all(&at).unwrap();
            for from in ["data", "config"] {
                let ok = Command::new("cp")
                    .arg("-R")
                    .arg(r.h.home.path().join(from).join("."))
                    .arg(&at)
                    .status()
                    .unwrap()
                    .success();
                assert!(ok);
            }
            let mut c = r.command();
            c.env_remove("BRAIN_HOME").env("GIT_DIR", "/x");
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("XDG_") {
                    c.env_remove(key);
                }
            }
            let out = c.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let env = r.read("env");
            assert!(!env.is_empty(), "the agent never ran: {out:?}");
            assert!(!env.contains("BRAIN_HOME="), "{env}");
            assert!(!env.contains("GIT_DIR="), "{env}");
            assert!(!env.contains("XDG_"), "{env}");
        }

        #[test]
        fn a_run_whose_program_is_gone_says_declare_again() {
            let r = Run::ready();
            fs::remove_file(r.agent()).unwrap();
            r.owner_run();
            assert_eq!(r.how(), "failed");
            let log = fs::read_to_string(r.log()).unwrap();
            assert!(log.contains("declare the owner again"), "{log}");
        }

        #[test]
        fn a_run_with_nothing_waiting_starts_nothing() {
            let r = Run::ready();
            r.h.run(&["room", "new", "--room", "app", "--as", "builder"]);
            let hop =
                r.h.brain()
                    .env("BRAIN_OWNER_HOP", "1")
                    .args(["room", "post", "--room", "app", "--as", "ana", "from a run"])
                    .output()
                    .unwrap();
            assert!(hop.status.success(), "{hop:?}");
            let _slot = r.lock("slot-0.lock");
            let out = r.owner_run();
            assert!(out.status.success(), "{out:?}");
            assert!(r.rows().is_empty(), "{:?}", r.rows());
            assert!(!r.ran());
        }

        #[test]
        fn a_child_that_left_the_group_does_not_hold_the_run() {
            let r = Run::ready();
            r.does("setsid");
            let begun = Instant::now();
            let out = r.owner_run();
            let took = begun.elapsed();
            let child = r.pid("child");
            signal(child, "-KILL");
            assert!(out.status.success(), "{out:?}");
            assert!(took < Duration::from_secs(20), "{took:?}");
            assert_eq!(r.how(), "done");
            assert!(!Lock::is_held(&data(&r.h).join("owners/app.run.lock")));
        }

        #[test]
        fn a_run_uses_the_approved_path_not_path_lookup() {
            let r = Run::new();
            let other = tempfile::tempdir().unwrap();
            let decoy = other.path().join("agent");
            fs::write(
                &decoy,
                format!("#!/bin/sh\ntouch '{}/decoy'\n", r.out().display()),
            )
            .unwrap();
            fs::set_permissions(&decoy, fs::Permissions::from_mode(0o755)).unwrap();
            let path = format!("{}:/usr/bin:/bin", other.path().display());
            r.own(&r.top, &[("PATH", &path)]);
            r.post("go");
            r.owner_run();
            assert!(r.ran());
            assert!(!r.out().join("decoy").exists());
        }

        #[test]
        fn a_git_that_does_not_know_the_ref_format_option_still_starts_a_run() {
            let r = Run::new();
            let real = Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .unwrap()
                .stdout;
            let real = String::from_utf8(real).unwrap();
            let shim = tempfile::tempdir().unwrap();
            let git = shim.path().join("git");
            fs::write(
                &git,
                format!(
                    "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --ref-format*) exit 129;; esac; done\nexec {} \"$@\"\n",
                    real.trim()
                ),
            )
            .unwrap();
            fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
            let path = format!(
                "{}:{}",
                shim.path().display(),
                std::env::var("PATH").unwrap()
            );
            r.own(&r.top, &[("PATH", &path)]);
            r.post("go");
            r.owner_run();
            assert!(r.ran());
        }

        #[test]
        fn a_run_past_the_time_limit_is_stopped_and_recorded() {
            let r = Run::ready();
            r.does("sleep");
            let out = r
                .command()
                .env("BRAIN_TEST_OWNER_LIMIT_MS", "300")
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(r.how(), "timed_out");
            assert!(group_gone(r.pgid().expect("the group recorded")));
        }

        #[test]
        fn a_command_that_leaves_a_child_behind_ends_done() {
            let r = Run::ready();
            r.does("child");
            let begun = Instant::now();
            r.owner_run();
            // Well under the child's minute: the run did not wait on it.
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "{:?}",
                begun.elapsed()
            );
            assert_eq!(r.how(), "done");
            assert!(!alive(r.pid("child")));
        }

        #[test]
        fn a_run_over_the_days_limit_starts_nothing_and_is_recorded_once() {
            // Local noon, with every row an hour or more before it: no burst limit decides it.
            let noon = now()
                .to_zoned(jiff::tz::TimeZone::system())
                .date()
                .at(12, 0, 0, 0)
                .to_zoned(jiff::tz::TimeZone::system())
                .unwrap()
                .timestamp();
            let at = |secs: i64| {
                jiff::Timestamp::from_second(noon.as_second() - secs)
                    .unwrap()
                    .to_string()
            };
            let r = Run::ready();
            r.command().args(["--now", &at(3600)]).output().unwrap();
            assert_eq!(r.how(), "done");
            fs::remove_file(r.out().join("ran")).unwrap();
            let db = r.activity();
            for _ in 1..10 {
                db.execute(
                    "INSERT INTO runs(room, started, how, listed) VALUES ('app', ?1, 'done', 'x')",
                    [&at(2 * 3600)],
                )
                .unwrap();
            }
            for text in ["one more", "and another"] {
                r.post(text);
                r.command().args(["--now", &at(0)]).output().unwrap();
            }
            let over: Vec<_> = r.rows().into_iter().filter(|r| r.0 == "over_day").collect();
            assert_eq!(over.len(), 1, "{:?}", r.rows());
            assert!(!r.ran());
        }

        #[test]
        fn a_third_run_waits_for_a_slot() {
            let r = Run::ready();
            let _held = (r.lock("slot-0.lock"), r.lock("slot-1.lock"));
            let out = r.owner_run();
            assert!(out.status.success(), "{out:?}");
            assert!(r.rows().is_empty(), "{:?}", r.rows());
            assert!(!r.ran());
        }

        #[test]
        fn a_second_run_for_a_room_exits_while_one_holds_its_lock() {
            let r = Run::ready();
            let _held = r.lock("app.run.lock");
            let out = r.owner_run();
            assert!(out.status.success(), "{out:?}");
            assert!(r.rows().is_empty(), "{:?}", r.rows());
            assert!(!r.ran());
        }

        #[test]
        fn a_run_whose_folder_is_gone_is_failed_and_listed() {
            let r = Run::new();
            let sub = r.top.join("sub");
            fs::create_dir(&sub).unwrap();
            r.own(&sub, &[]);
            r.post("go");
            fs::remove_dir(&sub).unwrap();
            r.owner_run();
            assert_eq!(r.how(), "failed");
            let log = fs::read_to_string(r.log()).unwrap();
            assert!(log.contains("the folder is gone"), "{log}");
            // A file left where the folder was is no folder either.
            fs::write(&sub, "").unwrap();
            r.post("again");
            r.owner_run();
            assert_eq!(r.how(), "failed");
            let log = fs::read_to_string(r.log()).unwrap();
            assert!(log.contains("the folder is gone"), "{log}");
            assert!(!r.ran());
        }

        #[test]
        fn a_run_takes_the_free_slot() {
            let r = Run::ready();
            let _held = r.lock("slot-1.lock");
            r.owner_run();
            assert!(r.ran());
            assert_eq!(r.how(), "done");
        }

        #[test]
        fn a_room_with_no_owner_starts_nothing() {
            let r = Run::ready();
            r.h.run(&["room", "post", "--room", "site", "--as", "ana", "go"]);
            let out = {
                let mut c = r.h.command();
                c.args(["owner-run", "site"]);
                c.output().unwrap()
            };
            assert!(out.status.success(), "{out:?}");
            assert!(!r.ran());
            assert!(r.rows().is_empty(), "{:?}", r.rows());
        }

        #[test]
        fn a_post_during_the_run_leaves_it_done() {
            let r = Run::ready();
            r.does("late");
            r.owner_run();
            assert!(r.ran());
            assert_eq!(r.how(), "done");
        }

        #[test]
        fn a_folder_reached_through_a_link_is_gone() {
            let r = Run::new();
            let sub = r.top.join("a/sub");
            fs::create_dir_all(&sub).unwrap();
            r.own(&sub, &[]);
            r.post("go");
            fs::rename(r.top.join("a"), r.top.join("b")).unwrap();
            std::os::unix::fs::symlink(r.top.join("b"), r.top.join("a")).unwrap();
            r.owner_run();
            assert_eq!(r.how(), "failed");
            let log = fs::read_to_string(r.log()).unwrap();
            assert!(log.contains("the folder is gone"), "{log}");
            assert!(!r.ran());
        }

        #[test]
        fn a_log_is_cut_at_one_mib() {
            let r = Run::ready();
            r.does("print");
            // A run that stopped reading at the cut would hold the command until the limit.
            let out = r
                .command()
                .env("BRAIN_TEST_OWNER_LIMIT_MS", "20000")
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let meta = fs::metadata(r.log()).unwrap();
            assert_eq!(meta.len(), 1_048_576);
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
            assert!(r.out().join("printed").exists(), "the output was cut short");
            assert_eq!(r.how(), "done");
        }

        #[test]
        fn a_run_that_leaves_its_post_unseen_is_recorded_unseen() {
            let r = Run::ready();
            r.does("unread");
            r.owner_run();
            assert!(r.ran());
            assert_eq!(r.how(), "unseen");
        }

        #[test]
        fn a_failing_command_is_recorded_failed_with_its_exit() {
            let r = Run::ready();
            r.does("fail");
            r.owner_run();
            assert_eq!(r.rows(), [("failed".to_string(), Some(3))]);
        }

        #[test]
        fn an_ending_run_starts_nothing_with_the_daemon_stopped() {
            let r = Run::ready();
            seed_owner(&r.h, "site", "keeper", "keeper");
            r.h.run(&["room", "post", "--room", "site", "--as", "ana", "go"]);
            let out = r.owner_run();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(r.how(), "done");
            let db = r.activity();
            let site = || -> u32 {
                db.query_row("SELECT count(*) FROM runs WHERE room = 'site'", [], |r| {
                    r.get(0)
                })
                .unwrap()
            };
            // A start would be a process of its own: give it the time it takes.
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(site(), 0);
            // With the daemon running, the same end starts site's run.
            let _daemon = daemon_lock(&r.h);
            r.post("and again");
            r.owner_run();
            until("site's run", || site() == 1, String::new);
        }

        #[test]
        fn a_command_left_by_a_killed_owner_run_is_stopped_at_the_next_run() {
            let r = Run::ready();
            r.does("sleep");
            let mut first = r.spawned();
            let left = r.pid("pid");
            until(
                "the group recorded",
                || {
                    r.activity()
                        .query_row(
                            "SELECT pgid IS NOT NULL FROM runs WHERE room = 'app'",
                            [],
                            |r| r.get::<_, bool>(0),
                        )
                        .unwrap_or(false)
                },
                String::new,
            );
            first.kill().unwrap();
            first.wait().unwrap();
            assert!(alive(left));
            // A row whose group id is now another process's: its leader started at another time.
            let mut other = std::process::Command::new("sleep");
            std::os::unix::process::CommandExt::process_group(&mut other, 0);
            let mut other = other.arg("30").spawn().unwrap();
            let at = jiff::Timestamp::from_second(now().as_second())
                .unwrap()
                .to_string();
            r.activity()
                .execute(
                    "INSERT INTO runs(room, started, how, listed, pgid, leader_start)
                     VALUES ('app', ?1, 'running', 'x', ?2, 'Thu Jan  1 00:00:00 1970')",
                    rusqlite::params![at, other.id()],
                )
                .unwrap();
            fs::remove_file(r.out().join("pid")).unwrap();
            r.does("");
            r.post("next");
            let begun = Instant::now();
            r.owner_run();
            let gone = || !alive(left);
            while !gone() && begun.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(gone(), "the left command still runs");
            assert!(
                other.try_wait().unwrap().is_none(),
                "another process was stopped"
            );
            other.kill().unwrap();
            other.wait().unwrap();
        }

        mod start;
        mod tree;

        fn stopped_by(sig: &str) {
            let r = Run::ready();
            r.does("sleep");
            let mut run = r.spawned();
            let pgid = r.pid("pid");
            until("the group recorded", || r.pgid() == Some(pgid), String::new);
            signal(run.id() as i32, sig);
            ended(&mut run, Duration::from_secs(12));
            assert!(group_gone(pgid));
            assert_eq!(r.how(), "failed");
        }

        #[test]
        fn a_term_to_owner_run_stops_the_command_group() {
            stopped_by("-TERM");
        }

        #[test]
        fn an_int_to_owner_run_stops_the_command_group() {
            stopped_by("-INT");
        }

        #[test]
        fn a_run_whose_log_cannot_be_opened_is_recorded_failed() {
            let r = Run::ready();
            fs::create_dir_all(r.log()).unwrap();
            let out = r.owner_run();
            assert_eq!(r.rows(), [("failed".to_string(), None)]);
            // With no log to hold it, the failure is said to the caller.
            assert!(!out.status.success(), "{out:?}");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(said.contains("app.log"), "{said}");
            assert!(!r.ran());
        }

        #[test]
        fn a_slot_that_cannot_be_locked_is_said() {
            let r = Run::ready();
            fs::create_dir_all(data(&r.h).join("owners/slot-0.lock")).unwrap();
            let out = r.owner_run();
            assert!(!out.status.success(), "{out:?}");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(said.contains("slot-0.lock"), "{said}");
            assert!(r.rows().is_empty(), "{:?}", r.rows());
            assert!(!r.ran());
        }

        #[test]
        fn a_term_before_the_start_runs_nothing() {
            let r = Run::ready();
            r.does("deaf");
            let mut first = r.spawned();
            let left = r.pid("pid");
            until("the group recorded", || r.pgid().is_some(), String::new);
            first.kill().unwrap();
            first.wait().unwrap();
            r.does("");
            r.post("next");
            // The left command ignores TERM, so stopping it takes the whole grace.
            let mut second = r
                .command()
                .env("BRAIN_TEST_OWNER_GRACE_MS", "3000")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let begun = Instant::now();
            while r.rows().len() != 2 && begun.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(r.rows().len(), 2, "the second run did not begin");
            signal(second.id() as i32, "-TERM");
            ended(&mut second, Duration::from_secs(60));
            assert!(!alive(left), "the left command still runs");
            assert_eq!(r.how(), "failed");
            assert_eq!(r.pgid(), None, "the command was started");
        }
    }
}

#[test]
fn brain_owners_lists_owners_and_last_runs() {
    let h = owners_on();
    seed_owner(&h, "app", "builder", "builder");
    seed_owner(&h, "site", "keeper", "keeper");
    brain_index::activity::Activity::open(&data(&h).join("activity.db")).unwrap();
    rusqlite::Connection::open(data(&h).join("activity.db"))
        .unwrap()
        .execute(
            "INSERT INTO runs(room, started, how, listed) VALUES ('app', '2026-12-11T08:00:00Z', 'failed', 'x')",
            [],
        )
        .unwrap();
    let said = h.run(&["owners"]);
    assert!(!said.contains("owners are off"), "{said}");
    let app = said
        .lines()
        .find(|l| l.starts_with("app "))
        .unwrap_or_else(|| panic!("{said}"));
    assert!(app.contains("builder"), "{app}");
    assert!(app.contains("last run failed at "), "{app}");
    let site = said
        .lines()
        .find(|l| l.starts_with("site "))
        .unwrap_or_else(|| panic!("{said}"));
    assert!(site.contains("no run yet"), "{site}");
    let off = indexed(&[]);
    assert!(off.run(&["owners"]).contains("owners are off"));
}

/// The Claude Code start line `docs/rooms.md` gives in its Owners section.
fn claude_line() -> Vec<String> {
    let doc = include_str!("../../../../docs/rooms.md");
    let owners = &doc[doc.find("## Owners").expect("an Owners section")..];
    let line = owners
        .lines()
        .find(|l| l.trim_start().starts_with("[\"claude\""))
        .expect("a Claude Code start line");
    serde_json::from_str(line.trim()).unwrap()
}

#[test]
fn the_rooms_doc_claude_line_puts_the_prompt_first() {
    let line = claude_line();
    assert_eq!(line[..3], ["claude", "-p", "{prompt}"], "{line:?}");
}

#[test]
fn the_rooms_doc_denies_every_protected_name() {
    let line = claude_line();
    let at = line
        .iter()
        .position(|a| a == "--disallowedTools")
        .expect("--disallowedTools");
    let denied: Vec<&str> = line[at + 1].split(',').collect();
    let source = include_str!("../../src/owners/protected.rs");
    let names = |list: &str| -> Vec<String> {
        let start = source.find(&format!("pub const {list}:")).unwrap();
        let body = &source[start..start + source[start..].find("];").unwrap()];
        body.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    };
    let mut want: Vec<String> = Vec::new();
    for (list, under) in [("ANY_DEPTH", "/{copy}/**/"), ("TOP", "/{copy}/")] {
        let found = names(list);
        assert!(!found.is_empty(), "{list}");
        for name in found {
            let pattern = match name.strip_suffix('/') {
                Some(folder) => format!("{under}{folder}/**"),
                None => format!("{under}{name}"),
            };
            want.push(format!("Edit({pattern})"));
            want.push(format!("Write({pattern})"));
        }
    }
    for bash in [
        "git push *",
        "git merge *",
        "git -c *",
        "gh pr merge *",
        "gh api *",
    ] {
        want.push(format!("Bash({bash})"));
    }
    for w in &want {
        assert!(denied.contains(&w.as_str()), "{w} not denied in {denied:?}");
    }
}
