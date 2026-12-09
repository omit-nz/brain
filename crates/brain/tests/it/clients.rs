//! `brain clients`, the `clients` tool and hours' windows: an agent and the person keep the client
//! list alike, and only the person's yes in a window turns hours on.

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
fn an_agent_adds_a_client_through_the_tool() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text(
        "clients",
        json!({"action": "add", "client": "c1", "name": "Acme"}),
    );
    assert!(!err, "{said}");
    assert_eq!(said, "clients: Acme (c1) is on the list");
    assert_eq!(h.run(&["clients"]).trim(), "c1  Acme");
}

/// A name is one line: a second line would read as another client's, and text turned around
/// would read as other words.
#[test]
fn a_name_is_one_line() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::start(&h);
    let separators = ['\n', '\u{2028}', '\u{2029}'];
    let marks = ['\u{061C}', '\u{200E}', '\u{200F}'];
    let runs = ('\u{202A}'..='\u{202E}').chain('\u{2066}'..='\u{2069}');
    for broken in separators.into_iter().chain(marks).chain(runs) {
        let (said, err) = m.text(
            "clients",
            json!({"action": "add", "client": "c7", "name": format!("Gamma{broken}c1  Acme")}),
        );
        assert!(err, "{broken:?}: {said}");
    }
    assert!(!h.run(&["clients", "list"]).contains("Gamma"));
    let (said, err) = m.text("clients", json!({"action": "sign", "project": "p1"}));
    assert!(err, "{said}");
}

#[test]
fn nothing_marks_a_client() {
    let h = Home::new();
    h.init();
    h.run(&["clients", "add", "c1", "Acme"]);
    for (args, why) in [
        (&["mark", "c1"][..], "unrecognized subcommand 'mark'"),
        (&["unmark", "c1"], "unrecognized subcommand 'unmark'"),
        (
            &["add", "c2", "Bolt", "--no-ai"],
            "unexpected argument '--no-ai'",
        ),
    ] {
        let out = h.brain().arg("clients").args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(why), "{err}");
    }

    let mut m = Mcp::start(&h);
    for action in ["mark", "unmark"] {
        let (said, err) = m.text("clients", json!({"action": action, "client": "c1"}));
        assert!(err, "{said}");
        assert_eq!(
            said,
            format!(
                "{action} is not an action: add, domain, contact, remove, project, sign or list"
            )
        );
    }
    // An agent still asking for a mark is told, not left to believe it was kept.
    let (said, err) = m.text(
        "clients",
        json!({"action": "add", "client": "c2", "name": "Bolt", "no_ai": true}),
    );
    assert!(err && said.contains("unknown field `no_ai`"), "{said}");
    assert_eq!(h.run(&["clients"]).trim(), "c1  Acme");

    let r = m.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["name"] == "clients").unwrap();
    let said = tool.to_string();
    for word in ["mark", "no-ai", "no_ai", "window"] {
        assert!(!said.contains(word), "{word}: {said}");
    }
}

#[cfg(unix)]
pub(crate) mod window {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::daemon::{Daemon, until};

    /// A stand-in for the window that notes each text it shows, takes `secs` to answer, and
    /// answers `code`; while it is open a folder says so, made in one step so that two opened
    /// together cannot both miss it, and a second one open at once is noted.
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
            "#!/bin/sh\nmkdir '{home}/open' 2>/dev/null || echo twice >> '{home}/overlap'\n\
             printf '%s\\n---\\n' \"$2\" >> '{home}/shown'\n{wait}\nrmdir '{home}/open' 2>/dev/null\nexit {code}\n"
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

    /// Names an empty file as the old capture's, which gives hours something to ask about.
    fn name_a_capture(h: &Home) {
        let old = h.home.path().join("old-screen.db");
        fs::write(&old, "").unwrap();
        let config = h.home.path().join("config/config.toml");
        let mut text = fs::read_to_string(&config).unwrap();
        text.push_str(&format!("\n[hours]\nold_capture = \"{}\"\n", old.display()));
        fs::write(&config, text).unwrap();
    }

    #[test]
    fn a_source_window_and_the_switch_take_turns() {
        let h = Home::new();
        h.init();
        name_a_capture(&h);
        crate::feeds::leave_source_request(&h);
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_DIALOG", &stub(&h, 1, 2)),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
            ],
        );
        until("both windows shown", || shown(&h).len() == 2, || d.stderr());
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    /// A source window and a share window each wait for the switch's question to be answered.
    #[test]
    fn a_window_asked_for_waits_for_the_switch() {
        let leaves: [fn(&Home); 2] = [
            crate::feeds::leave_source_request,
            crate::share::leave_whole,
        ];
        for (kind, leave) in ["source", "share"].into_iter().zip(leaves) {
            let h = Home::new();
            h.init();
            name_a_capture(&h);
            crate::feeds::ticking(&h);
            let (stub, release) = held(&h, 1);
            let d = Daemon::start_with(
                &h,
                &[
                    ("BRAIN_TEST_DIALOG", &stub),
                    ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                    ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
                    ("BRAIN_TEST_MINUTE_MS", "20"),
                ],
            );
            until("the switch asked", || shown(&h).len() == 1, || d.stderr());
            leave(&h);
            crate::feeds::turns(&d, 5);
            assert_eq!(
                shown(&h).len(),
                1,
                "the {kind} window opened beside the switch"
            );
            fs::write(&release, "").unwrap();
            until(kind, || shown(&h).len() == 2, || d.stderr());
            fs::write(&release, "").unwrap();
            assert!(
                !h.home.path().join("overlap").exists(),
                "{kind}: two windows were open at once"
            );
        }
    }

    /// A reviewed week asked to be opened again waits beside the switch's own question.
    #[test]
    fn one_window_at_a_time() {
        let h = Home::new();
        h.init();
        name_a_capture(&h);
        let slow = stub(&h, 1, 2);
        h.run(&["clients"]);
        rusqlite::Connection::open(h.home.path().join("data/hours.db"))
            .unwrap()
            .execute(
                "INSERT INTO weeks(monday, locked_at_ms) VALUES ('2026-11-02', 1)",
                [],
            )
            .unwrap();
        let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_DIALOG", &slow)]);
        let (said, err) = m.text("hours", json!({"action": "reopen", "week": "2026-11-02"}));
        assert!(!err && said.contains("a window asks"), "{said}");
        let d = daemon(&h, &slow);
        until("both windows shown", || shown(&h).len() == 2, || d.stderr());
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
        let second = &shown(&h)[1];
        assert!(second.starts_with("Let brain keep track"), "{second}");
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

        name_a_capture(&h);

        let d = daemon(&h, &no);
        until("the switch asked", || shown(&h).len() == 1, || d.stderr());
        std::thread::sleep(Duration::from_secs(1));
        drop(d);
        assert_eq!(
            shown(&h),
            vec![
                "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves?\n\nReading your Claude Code sessions is off, so terminal work is placed only from your decisions in rooms."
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

/// Acme; Hush, whose site and people are listed only among the clients the old app kept from AI,
/// under the list's key `kept`; and Capped, which it kept from AI by its own cap.
fn old_index(kept: &str) -> serde_json::Value {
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
        kept: [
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
    for kept in ["noAi", "nda"] {
        let h = Home::new();
        h.init();
        let file = old_list(&h, "match-index:5", &old_index(kept));
        let said = h.run(&["clients", "import-old", &file]);
        assert_eq!(
            said.trim(),
            "clients: 3 added from the old list; 1 left out for its name"
        );
        let list = h.run(&["clients"]);
        let want = "c1  Acme  acme.example.test  3 contacts\n\
                    c2  Hush  hush.example.test  2 contacts\n\
                    c4  Capped";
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
fn import_old_keeps_the_persons_own_list() {
    let h = Home::new();
    h.init();
    // The person's own list: Acme renamed, and a client the old list does not know.
    h.run(&["clients", "add", "c1", "Acme Ltd"]);
    h.run(&["clients", "add", "mine", "Mine"]);
    let file = old_list(&h, "match-index:5", &old_index("noAi"));
    h.run(&["clients", "import-old", &file]);
    let list = h.run(&["clients"]);
    assert!(
        list.contains("c1  Acme Ltd  acme.example.test  3 contacts"),
        "{list}"
    );
    assert!(list.lines().any(|l| l == "mine  Mine"), "{list}");
    // A client already here gains what is listed only among those kept from AI; one listed there
    // and among no companies is not a client to add.
    let mut index = old_index("noAi");
    index["noAi"] = json!([
        {"companyId": "mine", "name": "Mine", "domains": ["mine.example.test"],
         "contactNames": ["Robin Example"], "contactEmails": []},
        {"companyId": "c8", "name": "Elsewhere", "domains": ["elsewhere.example.test"],
         "contactNames": [], "contactEmails": []},
    ]);
    index["companies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "c9", "name": "Two\u{2028}lines", "status": "client"}));
    let file = old_list(&h, "match-index:5", &index);
    let said = h.run(&["clients", "import-old", &file]);
    assert_eq!(
        said.trim(),
        "clients: nothing new in the old list; 2 left out for its name"
    );
    let list = h.run(&["clients"]);
    assert!(
        list.lines()
            .any(|l| l == "mine  Mine  mine.example.test  1 contacts"),
        "{list}"
    );
    assert!(
        !list.contains("Elsewhere") && !list.contains("lines"),
        "{list}"
    );
}

#[test]
fn import_old_needs_no_list_of_clients_kept_from_ai() {
    // The old app writes the key with nothing in it when its server sent no such list.
    let h = Home::new();
    h.init();
    let mut index = old_index("noAi");
    index["noAi"] = json!(null);
    let file = old_list(&h, "match-index:5", &index);
    let said = h.run(&["clients", "import-old", &file]);
    assert_eq!(
        said.trim(),
        "clients: 3 added from the old list; 1 left out for its name"
    );
    assert_eq!(
        h.run(&["clients"]).trim(),
        "c1  Acme  acme.example.test  3 contacts\nc2  Hush\nc4  Capped"
    );
}

#[test]
fn import_old_refuses_what_it_cannot_read() {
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
    let unreadable = |key: &str, index: &serde_json::Value| {
        let why = refused(&old_list(&h, key, index));
        assert!(
            why.contains("holds no client list this brain can read"),
            "{why}"
        );
    };
    // A list of another version, text that is not a list, a list laid out with no companies or
    // with no key for the clients kept from AI (its sites and people would be lost), and no file
    // at all.
    unreadable("match-index:4", &old_index("noAi"));
    unreadable("match-index:5", &json!("words"));
    let mut index = old_index("noAi");
    index.as_object_mut().unwrap().remove("companies");
    unreadable("match-index:5", &index);
    let mut index = old_index("noAi");
    index.as_object_mut().unwrap().remove("noAi");
    unreadable("match-index:5", &index);
    let missing = h.user.path().join("nowhere.sqlite");
    let why = refused(&missing.to_string_lossy());
    assert!(why.contains("there is no file at"), "{why}");
    assert!(!missing.exists());
}

#[test]
fn a_client_kept_from_ai_before_is_renamed_like_any_other() {
    let h = Home::new();
    h.init();
    let file = old_list(&h, "match-index:5", &old_index("noAi"));
    h.run(&["clients", "import-old", &file]);
    assert_eq!(
        h.run(&["clients", "add", "c2", "Hush Ltd"]).trim(),
        "clients: Hush Ltd (c2) is on the list"
    );
    assert!(
        h.run(&["clients"])
            .contains("c2  Hush Ltd  hush.example.test")
    );
}

#[test]
fn a_client_is_removed_at_once() {
    let h = Home::new();
    h.init();
    // Hush and Capped are the two the old app kept from AI.
    let file = old_list(&h, "match-index:5", &old_index("noAi"));
    h.run(&["clients", "import-old", &file]);
    assert_eq!(
        h.run(&["clients", "remove", "c2"]).trim(),
        "clients: Hush is off the list"
    );
    let mut m = Mcp::start(&h);
    let remove = json!({"action": "remove", "client": "c4"});
    let (said, err) = m.text("clients", remove.clone());
    assert_eq!(
        (said.as_str(), err),
        ("clients: Capped is off the list", false)
    );
    assert_eq!(
        h.run(&["clients"]).trim(),
        "c1  Acme  acme.example.test  3 contacts"
    );
    let (said, err) = m.text("clients", remove);
    assert_eq!((said.as_str(), err), ("no client c4", true));
}
