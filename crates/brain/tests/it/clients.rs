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
    let list = h.run(&["clients"]);
    assert!(
        list.contains("c1  Acme  acme.example.test  1 contacts"),
        "{list}"
    );
    assert!(
        list.contains("p1  Acme app  repo git.example.test/acme/app"),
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
    let list = h.run(&["clients", "list"]);
    assert!(list.contains("c1  Acme Ltd  no-ai"), "{list}");
    h.run(&["clients", "add", "c1", "Acme"]);
    assert!(h.run(&["clients"]).contains("no-ai"));
    let (said, err) = m.text("clients", json!({"action": "sign", "project": "p1"}));
    assert!(err, "{said}");
}

#[cfg(unix)]
mod window {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use super::*;
    use crate::daemon::{Daemon, until};

    /// A stand-in for the window that notes each text it shows, takes `secs` to answer, and
    /// answers `code`; while it is open a file says so, and a second one open at once is noted.
    fn stub(h: &Home, code: u8, secs: u32) -> String {
        let path = h.home.path().join(format!("window-{code}"));
        let home = h.home.path().display();
        let script = format!(
            "#!/bin/sh\n[ -e '{home}/open' ] && echo twice >> '{home}/overlap'\ntouch '{home}/open'\n\
             printf '%s\\n---\\n' \"$2\" >> '{home}/shown'\nsleep {secs}\nrm -f '{home}/open'\nexit {code}\n"
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_string()
    }

    fn shown(h: &Home) -> Vec<String> {
        fs::read_to_string(h.home.path().join("shown"))
            .unwrap_or_default()
            .split("\n---\n")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }

    fn daemon(h: &Home, stub: &str) -> Daemon {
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
