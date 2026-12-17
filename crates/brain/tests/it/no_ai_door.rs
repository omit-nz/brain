//! A note tagged `no-ai` reaches no model: not a tool over MCP whatever its tier, not a hook, a
//! watch or a command with no terminal. The person at a terminal reads it as any other note.

use std::fs;
use std::process::{Output, Stdio};

use serde_json::json;

use super::Home;
use super::callers::{config_folder, firm, folder_of, said, search, seat, server_of, typed};
use super::mcp::Mcp;
use super::room_floor::{agy_prompt, follows, hold};
use super::slips::{ANA_READ, FIRST, SECOND, START, ask, reads, slips_in, slips_room, tick};

const SECRET: &str = "quokkasecret";
const TAGGED: &str = "quokkatag";
const PLAIN: &str = "peonyplain";
const DIARY: &str = "notes/diary.md";
const BY_TAGS: &str = "notes/tagged.md";
const OPEN: &str = "notes/plain.md";
const LATE: &str = "notes/late.md";

/// The firm, with a note tagged in its body, one tagged in its frontmatter and one untagged, the
/// first and last kept, confirmed and due for review.
fn noted() -> Home {
    let h = firm();
    let due = "---\nowner: riley\nconfirmed: 2026-01-01\nreview: 2026-01-02\n---\n";
    h.put(
        DIARY,
        &format!("{due}# Diary\n\nThe {SECRET} stays here. #no-ai\n"),
    );
    h.put(
        BY_TAGS,
        &format!("---\nowner: riley\ntags: [no-ai]\n---\n# Tagged\n\nThe {TAGGED}.\n"),
    );
    h.put(OPEN, &format!("{due}# Plain\n\nThe {PLAIN}.\n"));
    h.run(&["index"]);
    h
}

/// `brain args` with no terminal: a tool's shell, as `caller` where one is given.
fn piped(h: &Home, caller: Option<&str>, args: &[&str]) -> Output {
    let mut c = h.command();
    if let Some(id) = caller {
        c.env("BRAIN_CALLER", id)
            .env("CLAUDE_CONFIG_DIR", folder_of(h, id));
    }
    c.args(args).stdin(Stdio::null()).output().unwrap()
}

/// What `brain args` prints for the person at a terminal.
fn person(h: &Home, args: &[&str]) -> String {
    let mut c = h.command();
    c.args(args);
    let out = typed(c, "");
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn serving(h: &Home, caller: Option<&str>) -> Mcp {
    match caller {
        Some(id) => server_of(h, id),
        None => Mcp::spawn(h, &[], &[]),
    }
}

fn session_start(h: &Home, caller: Option<&str>) -> String {
    let mut args = vec!["hook", "session-start"];
    let folder = caller.map(|id| folder_of(h, id)).unwrap_or_default();
    if let Some(id) = caller {
        args.extend_from_slice(&["--caller", id]);
    }
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", folder)
        .args(args)
        .write_stdin(r#"{"source":"startup"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `reply` with the id it was asked about made alike.
fn alike(reply: (String, bool), id: &str) -> (String, bool) {
    (reply.0.replace(id, "ID"), reply.1)
}

#[test]
fn a_no_ai_note_is_found_by_the_person_at_a_terminal_and_by_no_mcp_hook_watch_or_non_terminal_cli_caller()
 {
    let h = noted();
    let folders = ["noai-con", "noai-com", "noai-own"].map(config_folder);
    let ids: Vec<String> = ["consumer", "commercial", "owner"]
        .iter()
        .zip(&folders)
        .map(|(tier, folder)| seat(&h, tier, folder.path()))
        .collect();
    let callers: Vec<Option<&str>> = ids
        .iter()
        .map(|id| Some(id.as_str()))
        .chain([None])
        .collect();
    let found = h.json(&["search", SECRET, "--json"]).to_string();
    assert!(found.contains(DIARY), "{found}");
    let found = found
        .split("\"id\":\"")
        .nth(1)
        .map(|rest| rest[..36].to_string())
        .expect("the person's search names the note's id");
    let random = uuid::Uuid::new_v4().to_string();
    for &caller in &callers {
        let mut m = serving(&h, caller);
        for (word, path) in [(SECRET, DIARY), (TAGGED, BY_TAGS)] {
            let told = search(&mut m, word);
            assert!(!told.contains(path), "{caller:?}: {told}");
        }
        // The positive control: an untagged note is found, so the filter is the tag's.
        let told = search(&mut m, PLAIN);
        assert!(told.contains(OPEN), "{caller:?}: {told}");
        let (due, _) = m.text("due", json!({}));
        assert!(
            due.contains(OPEN) && !due.contains(DIARY),
            "{caller:?}: {due}"
        );
        for tool in ["confirm", "correct"] {
            let args = |id: &str| match tool {
                "confirm" => json!({"target": id}),
                _ => json!({"target": id, "correction": "it moved"}),
            };
            let hidden = m.text(tool, args(&found));
            let missing = m.text(tool, args(&random));
            assert_eq!(
                alike(hidden, &found),
                alike(missing, &random),
                "{caller:?} {tool}"
            );
        }
        let brief = session_start(&h, caller);
        assert!(
            brief.contains("Plain") && !brief.contains("Diary"),
            "{caller:?}: {brief}"
        );
        for args in [
            vec!["search", SECRET, "--json"],
            vec!["show", DIARY],
            vec!["show", &found],
            vec!["due"],
        ] {
            let out = piped(&h, caller, &args);
            // A refusal names what was asked for, and nothing the note holds.
            let text = said(&out);
            assert!(
                !text.contains("stays here") && !text.contains("Diary"),
                "{caller:?} {args:?}: {text}"
            );
            if args[0] != "show" {
                assert!(!text.contains(DIARY), "{caller:?} {args:?}: {text}");
            } else {
                assert!(!out.status.success(), "{caller:?} {args:?}: {text}");
            }
        }
    }
    assert!(person(&h, &["search", SECRET]).contains(DIARY));
    assert!(person(&h, &["show", DIARY]).contains(SECRET));
    assert!(person(&h, &["due"]).contains(DIARY));

    // Nor is it the company's, though everything is shared.
    h.share_all();
    let mut owner = serving(&h, Some(&ids[2]));
    let (told, err) = owner.text("search_company", json!({"query": SECRET}));
    assert!(!err && !told.contains(DIARY), "{told}");
    let (told, err) = owner.text("search_company", json!({"query": PLAIN}));
    assert!(!err && told.contains(OPEN), "{told}");

    // The tag taken off gives the note back.
    h.put(
        DIARY,
        &format!("---\nowner: riley\n---\n# Diary\n\nThe {SECRET}.\n"),
    );
    h.run(&["index"]);
    let told = search(&mut owner, SECRET);
    assert!(told.contains(DIARY), "{told}");
}

#[test]
fn a_no_ai_post_is_in_no_room_read_of_a_tool_before_or_after_a_pass() {
    let h = firm();
    let post = |text: &str| h.run(&["room", "post", "--room", "squads", "--as", "riley", text]);
    post(&format!("The {PLAIN} order is due."));
    post(&format!("The {SECRET} is due. #no-ai"));
    let folder = config_folder("noai-room");
    let id = seat(&h, "consumer", folder.path());
    let mut m = serving(&h, Some(&id));
    for pass in ["before", "after"] {
        if pass == "after" {
            h.run(&["index"]);
        }
        let (read, err) = m.text("room_read", json!({"room": "squads"}));
        assert!(
            !err && read.contains(PLAIN) && !read.contains(SECRET),
            "{pass}: {read}"
        );
        let (list, _) = m.text("room_list", json!({}));
        assert!(list.contains("squads: 1 post"), "{pass}: {list}");
        let watched = said(&piped(
            &h,
            Some(&id),
            &["room", "watch", "--room", "squads", "--as", pass, "--once"],
        ));
        assert!(
            watched.contains(PLAIN) && !watched.contains(SECRET),
            "{pass}: {watched}"
        );
        let conversation = uuid::Uuid::new_v4().to_string();
        let reader = format!("{pass}-hooked");
        follows(&h, &conversation, Some(&id), &[("squads", &reader)]);
        hold(&h, "squads", &reader, &conversation);
        let heard = agy_prompt(&h, &id, &conversation);
        assert!(
            heard.contains(PLAIN) && !heard.contains(SECRET),
            "{pass}: {heard}"
        );
        assert!(person(&h, &["room", "read", "--room", "squads"]).contains(SECRET));
    }
}

#[test]
fn a_tag_written_since_the_last_pass_is_met_by_every_door_that_reads_the_disk() {
    let h = firm();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n[guards]\ndashes = true\n")).unwrap();
    h.put("notes/later.md", "# Later\n\nwords\n");
    h.put("0-inbox/later.md", "# Held later\n\nwords\n");
    h.run(&["index"]);
    let inbox = || said(&piped(&h, None, &["inbox"]));
    // The positive controls, before the tag.
    assert!(
        piped(&h, None, &["show", "notes/later.md"])
            .status
            .success()
    );
    assert!(inbox().contains("Held later"), "{}", inbox());
    let tagged = format!("# Later\n\nThe {SECRET} \u{2014} #no-ai\n");
    h.put("notes/later.md", &tagged);
    h.put(
        "0-inbox/later.md",
        &format!("# Held later\n\n{SECRET} #no-ai\n"),
    );
    let out = piped(&h, None, &["show", "notes/later.md"]);
    assert!(
        !out.status.success() && !said(&out).contains(SECRET),
        "{}",
        said(&out)
    );
    assert!(!inbox().contains("Held later"), "{}", inbox());
    let hook = |rel: &str| {
        let payload = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": h.vault.path().join(rel) },
            "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
        });
        let out = h
            .brain()
            .args(["hook", "post-write"])
            .write_stdin(payload.to_string())
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(hook("notes/later.md"), "");
    // The positive control: the same mistake in an untagged note is quoted back.
    h.put("notes/dashed.md", "# Dashed\n\none \u{2014} two\n");
    assert!(hook("notes/dashed.md").contains("notes/dashed.md"));
    assert!(person(&h, &["show", "notes/later.md"]).contains(SECRET));
}

#[test]
fn a_deleted_no_ai_note_is_named_to_the_person_alone() {
    let h = noted();
    // One tagged only after the pass that first read it.
    h.put(LATE, "---\nowner: riley\n---\n# Late\n\nwords\n");
    h.run(&["index"]);
    h.put(LATE, "---\nowner: riley\n---\n# Late\n\nwords #no-ai\n");
    h.run(&["index"]);
    for rel in [DIARY, OPEN, LATE] {
        fs::remove_file(h.vault.path().join(rel)).unwrap();
    }
    h.run(&["index"]);
    h.run(&["index"]);
    let told = person(&h, &["due"]);
    for rel in [DIARY, OPEN, LATE] {
        assert!(told.contains(rel), "{told}");
    }
    let folder = config_folder("noai-lost");
    let id = seat(&h, "owner", folder.path());
    let (due, err) = serving(&h, Some(&id)).text("due", json!({}));
    assert!(!err && due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
    let due = said(&piped(&h, None, &["due"]));
    assert!(due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
}

#[test]
fn a_slip_about_a_no_ai_post_is_written_into_no_room() {
    let h = Home::new();
    h.init();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    ask(
        &h,
        FIRST,
        &format!("For ana, from bo: the {SECRET} is in. #no-ai"),
    );
    ask(&h, SECOND, &format!("For ana, from bo: the {PLAIN} is in."));
    tick(&h, "2026-12-06T07:24:36Z");
    let slips = slips_in(&h, "slips-inbox");
    assert_eq!(slips.len(), 1, "{slips:?}");
    assert!(
        slips[0].contains(PLAIN) && !slips[0].contains(SECRET),
        "{slips:?}"
    );
    let listed = said(&piped(&h, None, &["unread-asks"]));
    assert!(!listed.contains(SECRET), "{listed}");
    assert!(person(&h, &["unread-asks"]).contains(SECRET));
}
