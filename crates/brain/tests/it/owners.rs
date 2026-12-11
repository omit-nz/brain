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
fn seed_owner(h: &Home, room: &str, reader: &str, key: &str) {
    let store = brain_index::store::Store::open(&data(h)).unwrap();
    store
        .set_owner(&brain_index::owners::Owner {
            room: room.into(),
            reader: reader.into(),
            name_key: key.into(),
            folder: PathBuf::from("/work/app"),
            repo: PathBuf::from("/work/app/.git"),
            start: vec!["/bin/echo".into()],
            env: Default::default(),
            declared: "2026-12-11T08:00:00Z".parse().unwrap(),
        })
        .unwrap();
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
    use crate::share::daemon_lock;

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
}
