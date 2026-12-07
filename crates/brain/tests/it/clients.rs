//! `brain clients`, the `clients` tool and hours' windows: an agent and the person add and tighten
//! alike, and only the person's yes in a window loosens a no-ai mark or turns hours on.

use std::fs;

use serde_json::json;

use crate::Home;
use crate::mcp::Mcp;

#[test]
fn the_list_round_trips_through_the_command() {
    let h = Home::new();
    h.init();
    h.run(&["clients", "add", "c1", "Acme"]);
    h.run(&["clients", "domain", "c1", "acme.example.test"]);
    h.run(&["clients", "contact", "c1", "ana@acme.example.test"]);
    h.run(&["clients", "project", "p1", "c1", "Acme app"]);
    h.run(&["clients", "sign", "p1", "repo", "git.example.test/acme/app"]);
    h.run(&["clients", "sign", "p1", "app", "com.example.chat"]);
    let list = h.run(&["clients"]);
    assert!(
        list.contains("c1  Acme  acme.example.test  1 contacts"),
        "{list}"
    );
    assert!(
        list.contains("p1  Acme app  app com.example.chat, repo git.example.test/acme/app"),
        "{list}"
    );
    assert!(!list.contains("ana@"), "a contact is never listed: {list}");
    let out = h
        .brain()
        .args(["clients", "sign", "p1", "title", "x"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn an_agent_adds_and_tightens_but_never_loosens_by_adding() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text(
        "clients",
        json!({"action": "add", "client": "c1", "name": "Acme", "no_ai": true}),
    );
    assert!(!err, "{said}");
    let (said, err) = m.text(
        "clients",
        json!({"action": "add", "client": "c1", "name": "Acme Ltd", "no_ai": false}),
    );
    assert!(!err, "{said}");
    assert_eq!(
        said,
        "clients: Acme (c1) is on the list; it is marked no-ai, so it keeps its name"
    );
    let list = h.run(&["clients", "list"]);
    assert!(list.contains("c1  Acme  no-ai"), "{list}");
    // A name is one line: a second line would read as another client's, and text turned
    // around would read as other words.
    let separators = ['\n', '\u{2028}', '\u{2029}'];
    let marks = ['\u{061C}', '\u{200E}', '\u{200F}'];
    let runs = ('\u{202A}'..='\u{202E}').chain('\u{2066}'..='\u{2069}');
    for broken in separators.into_iter().chain(marks).chain(runs) {
        let (said, err) = m.text(
            "clients",
            json!({"action": "add", "client": "c7", "name": format!("Gamma{broken}c1  Acme  no-ai")}),
        );
        assert!(err, "{broken:?}: {said}");
    }
    assert!(!h.run(&["clients", "list"]).contains("Gamma"));
    h.run(&["clients", "add", "c1", "Acme"]);
    assert!(h.run(&["clients"]).contains("no-ai"));
    let (said, err) = m.text("clients", json!({"action": "sign", "project": "p1"}));
    assert!(err, "{said}");
}

#[cfg(unix)]
pub(crate) mod window {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::daemon::{Daemon, until};

    /// A stand-in for the window that notes each text it shows, takes `secs` to answer, and
    /// answers `code`; while it is open a file says so, and a second one open at once is noted.
    pub(crate) fn stub(h: &Home, code: u8, secs: u32) -> String {
        window(h, code, &format!("sleep {secs}"))
    }

    /// A stand-in like `stub` that answers only once `release` is there, and takes it away; it
    /// gives up once the home is gone, so a failed test leaves no window waiting.
    pub(crate) fn held(h: &Home, code: u8) -> (String, PathBuf) {
        let release = h.home.path().join("release");
        let wait = format!(
            "until [ -e '{0}' ] || [ ! -d '{1}' ]; do sleep 0.1; done; rm -f '{0}'",
            release.display(),
            h.home.path().display()
        );
        (window(h, code, &wait), release)
    }

    fn window(h: &Home, code: u8, wait: &str) -> String {
        let path = h.home.path().join(format!("window-{code}"));
        let home = h.home.path().display();
        let script = format!(
            "#!/bin/sh\n[ -e '{home}/open' ] && echo twice >> '{home}/overlap'\ntouch '{home}/open'\n\
             printf '%s\\n---\\n' \"$2\" >> '{home}/shown'\n{wait}\nrm -f '{home}/open'\nexit {code}\n"
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_string()
    }

    pub(crate) fn shown(h: &Home) -> Vec<String> {
        fs::read_to_string(h.home.path().join("shown"))
            .unwrap_or_default()
            .split("\n---\n")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }

    pub(crate) fn daemon(h: &Home, stub: &str) -> Daemon {
        Daemon::start_with(
            h,
            &[
                ("BRAIN_TEST_DIALOG", stub),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
            ],
        )
    }

    /// `brain clients <args>` where a window can open.
    fn clients(h: &Home, stub: &str, args: &[&str]) -> String {
        let out = h
            .brain()
            .arg("clients")
            .args(args)
            .env("BRAIN_TEST_DIALOG", stub)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn loosening_needs_the_window() {
        let h = Home::new();
        h.init();
        let no = stub(&h, 1, 0);
        let yes = stub(&h, 0, 0);
        h.run(&["clients", "add", "c1", "Acme", "--no-ai"]);
        let said = clients(&h, &no, &["unmark", "c1"]);
        assert!(said.contains("a window asks"), "{said}");
        assert!(h.run(&["clients"]).contains("no-ai"));

        assert!(h.run(&["clients"]).contains("unmark waits for your yes"));
        let d = daemon(&h, &no);
        until(
            "the window answered no",
            || !h.run(&["clients"]).contains("waits"),
            || d.stderr(),
        );
        assert_eq!(
            shown(&h)[0],
            "Let an AI model read screens about Acme when it sorts your hours?"
        );
        drop(d);
        assert!(h.run(&["clients"]).contains("no-ai"), "a no keeps the mark");

        // The same request through the tool, answered yes.
        let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_DIALOG", &yes)]);
        let (said, err) = m.text("clients", json!({"action": "unmark", "client": "c1"}));
        assert!(!err && said.contains("a window asks"), "{said}");
        let d = daemon(&h, &yes);
        until(
            "the window answered yes",
            || !h.run(&["clients"]).contains("no-ai"),
            || d.stderr(),
        );
        drop(d);

        h.run(&["clients", "mark", "c1"]);
        clients(&h, &yes, &["remove", "c1"]);
        assert!(h.run(&["clients"]).contains("c1"), "removing waits too");
        let d = daemon(&h, &yes);
        until(
            "the removal answered yes",
            || h.run(&["clients"]).contains("none yet"),
            || d.stderr(),
        );
    }

    #[test]
    fn one_window_at_a_time() {
        let h = Home::new();
        h.init();
        let slow = stub(&h, 1, 2);
        for id in ["c1", "c2"] {
            h.run(&["clients", "add", id, id, "--no-ai"]);
            clients(&h, &slow, &["unmark", id]);
        }
        let d = daemon(&h, &slow);
        until("both windows shown", || shown(&h).len() == 2, || d.stderr());
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn the_switch_asks_once_when_there_is_something_to_count() {
        let h = Home::new();
        h.init();
        let no = stub(&h, 1, 0);
        let d = daemon(&h, &no);
        std::thread::sleep(Duration::from_secs(1));
        assert!(shown(&h).is_empty(), "no source, no question");
        drop(d);

        let old = h.home.path().join("old-screen.db");
        fs::write(&old, "").unwrap();
        let config = h.home.path().join("config/config.toml");
        let mut text = fs::read_to_string(&config).unwrap();
        text.push_str(&format!("\n[hours]\nold_capture = \"{}\"\n", old.display()));
        fs::write(&config, text).unwrap();

        let d = daemon(&h, &no);
        until("the switch asked", || shown(&h).len() == 1, || d.stderr());
        std::thread::sleep(Duration::from_secs(1));
        drop(d);
        assert_eq!(
            shown(&h),
            vec![
                "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week.\n\nReading your Claude Code sessions is off, so terminal work is placed only from your decisions in rooms."
            ],
            "asked once, and a no is not asked again"
        );
        let d = daemon(&h, &no);
        std::thread::sleep(Duration::from_secs(1));
        drop(d);
        assert_eq!(shown(&h).len(), 1);

        let yes = stub(&h, 0, 0);
        let out = h
            .brain()
            .args(["hours", "on"])
            .env("BRAIN_TEST_DIALOG", &yes)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hours: on");
        assert_eq!(
            h.run(&["hours", "off"]).trim(),
            "hours: off; nothing more is counted"
        );
    }
}

/// The old capture's client cache, holding `index` as its match index.
fn old_list(h: &Home, key: &str, index: &serde_json::Value) -> String {
    let path = h.user.path().join("crm.sqlite");
    let _ = fs::remove_file(&path);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE entries (key TEXT PRIMARY KEY, json TEXT NOT NULL,
             dirty INTEGER NOT NULL DEFAULT 0, fetched_at INTEGER NOT NULL);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO entries(key, json, fetched_at) VALUES (?1, ?2, 0)",
        [key, &index.to_string()],
    )
    .unwrap();
    path.to_string_lossy().into_owned()
}

/// Acme, Hush, which is kept from AI under the list's key `marks`, and Capped, which is by its
/// own cap alone.
fn old_index(marks: &str) -> serde_json::Value {
    let overlong = format!("{}.example.test", "d".repeat(200));
    json!({
        "emails": [
            {"email": "ana@acme.example.test", "contactId": "p1", "name": "Ana Example",
             "companyId": "c1", "trackMail": true},
            {"email": "stray@other.example.test", "contactId": "p9", "name": null,
             "companyId": null, "trackMail": false},
        ],
        "domains": [
            {"domain": "Acme.example.test", "companyId": "c1"},
            {"domain": "gone.example.test", "companyId": "c404"},
            {"domain": overlong, "companyId": "c1"},
        ],
        "companies": [
            {"id": "c1", "name": "Acme", "status": "client", "trackMail": true,
             "engagement": null, "aiContextCap": null, "openDeal": false},
            {"id": "c2", "name": "Hush", "status": "client", "trackMail": false,
             "engagement": null, "aiContextCap": null, "openDeal": false},
            {"id": "c3", "name": "", "status": null, "trackMail": false},
            {"id": "c4", "name": "Capped", "aiContextCap": "none"},
        ],
        "contacts": [{"id": "p1", "companyId": "c1", "phone": "+64 20 555 0100"}],
        marks: [
            {"companyId": "c2", "name": "Hush", "domains": ["hush.example.test"],
             "contactNames": ["Quinn Example"], "contactEmails": ["quinn@hush.example.test"]},
        ],
        "optedOut": [],
        "ownDomains": ["own.example.test"],
    })
}

#[test]
fn import_old_clients_round_trip() {
    // The list's key for clients kept from AI, and the name one release gave it.
    for marks in ["noAi", "nda"] {
        let h = Home::new();
        h.init();
        let file = old_list(&h, "match-index:5", &old_index(marks));
        let said = h.run(&["clients", "import-old", &file]);
        assert_eq!(
            said.trim(),
            "clients: 3 added from the old list, 2 of them marked no-ai; 1 left out for its name"
        );
        let list = h.run(&["clients"]);
        let want = "c1  Acme  acme.example.test  3 contacts\n\
                    c2  Hush  no-ai  hush.example.test  2 contacts\n\
                    c4  Capped  no-ai";
        assert_eq!(list.trim(), want);
        // Again, nothing is added twice.
        let said = h.run(&["clients", "import-old", &file]);
        assert_eq!(
            said.trim(),
            "clients: nothing new in the old list; 1 left out for its name"
        );
        assert_eq!(h.run(&["clients"]).trim(), want);
    }
}

#[test]
fn import_old_never_loosens() {
    let h = Home::new();
    h.init();
    // The person's own list: Acme renamed and marked, a client the old list does not know.
    h.run(&["clients", "add", "c1", "Acme Ltd", "--no-ai"]);
    h.run(&["clients", "add", "mine", "Mine"]);
    let file = old_list(&h, "match-index:5", &old_index("noAi"));
    h.run(&["clients", "import-old", &file]);
    let list = h.run(&["clients"]);
    assert!(
        list.contains("c1  Acme Ltd  no-ai  acme.example.test  3 contacts"),
        "{list}"
    );
    assert!(list.lines().any(|l| l == "mine  Mine"), "{list}");
    // A list that no longer marks Hush leaves its mark, and marks what it newly names.
    let mut index = old_index("noAi");
    index["noAi"] = json!([{"companyId": "mine", "name": "Mine", "domains": [],
        "contactNames": [], "contactEmails": []}]);
    index["companies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "c9", "name": "Two\u{2028}lines", "status": "client"}));
    let file = old_list(&h, "match-index:5", &index);
    let said = h.run(&["clients", "import-old", &file]);
    assert_eq!(
        said.trim(),
        "clients: nothing new in the old list; 1 more marked no-ai; 2 left out for its name"
    );
    let list = h.run(&["clients"]);
    assert!(list.contains("c2  Hush  no-ai"), "{list}");
    assert!(list.contains("mine  Mine  no-ai"), "{list}");
}

#[test]
fn import_old_without_no_ai_list_imports_nothing() {
    let h = Home::new();
    h.init();
    let refused = |file: &str| {
        let out = h
            .brain()
            .args(["clients", "import-old", file])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(h.run(&["clients"]).trim(), "clients: none yet");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let mut index = old_index("noAi");
    index.as_object_mut().unwrap().remove("noAi");
    let why = refused(&old_list(&h, "match-index:5", &index));
    assert!(
        why.contains("does not say which clients are kept from AI"),
        "{why}"
    );
    // A list of another shape, text that is not a list, and no file at all.
    let why = refused(&old_list(&h, "match-index:4", &old_index("noAi")));
    assert!(
        why.contains("holds no client list this brain can read"),
        "{why}"
    );
    let why = refused(&old_list(&h, "match-index:5", &json!("words")));
    assert!(
        why.contains("holds no client list this brain can read"),
        "{why}"
    );
    let missing = h.user.path().join("nowhere.sqlite");
    let why = refused(&missing.to_string_lossy());
    assert!(why.contains("there is no file at"), "{why}");
    assert!(!missing.exists());
}
