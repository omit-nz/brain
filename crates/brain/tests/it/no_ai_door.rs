//! A note tagged `no-ai` reaches no model: not a tool over MCP whatever its tier, not a hook, a
//! watch or a command with no terminal, and with the floors gate on or off. The person at a
//! terminal reads it as any other note. The vault is a law firm's: `retainers/` is floored at
//! `commercial` where floors are on.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use super::Home;
// Seats are pinned through `brain connect`, whose stubs are shell scripts.
#[cfg(unix)]
use super::callers::{config_folder, firm, seat};
use super::hook::{plugin_on, step};
use super::mcp::Mcp;
use super::slips::{ANA_READ, FIRST, SECOND, START, ask, reads, slips_in, slips_room, tick};

const SECRET: &str = "quokkasecret";
const TAGGED: &str = "quokkatag";
const PLAIN: &str = "peonyplain";
const DIARY: &str = "retainers/diary.md";
const BY_TAGS: &str = "retainers/tagged.md";
const OPEN: &str = "retainers/plain.md";
const LATE: &str = "retainers/late.md";

/// A note tagged in its body, one tagged in its frontmatter and one untagged, the first and last
/// kept, confirmed and due for review, all indexed.
fn noted(h: &Home) {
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
}

/// A set up home with the floors gate off, as every release has it.
fn released() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// `command` with a person at a terminal who types `typed`.
fn typed(mut command: std::process::Command, typed: &str) -> Output {
    let mut child = command
        .env("BRAIN_TEST_TERMINAL", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(typed.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// What `out` printed, out and errors.
fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn search(m: &mut Mcp, word: &str) -> String {
    let (text, err) = m.text("search_my_brain", json!({"query": word}));
    assert!(!err, "{text}");
    text
}

/// A seat's id and the config folder its tool runs on; none for a tool brain has no id for.
type Seat<'a> = Option<(&'a str, &'a Path)>;

/// `brain args` with no terminal: a tool's shell, as `seat` where one is given.
fn piped(h: &Home, seat: Seat, args: &[&str]) -> Output {
    let mut c = h.command();
    if let Some((id, config)) = seat {
        c.env("BRAIN_CALLER", id).env("CLAUDE_CONFIG_DIR", config);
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

fn serving(h: &Home, seat: Seat) -> Mcp {
    match seat {
        Some((id, config)) => Mcp::spawn(
            h,
            &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())],
            &["--caller", id],
        ),
        None => Mcp::spawn(h, &[], &[]),
    }
}

fn session_start(h: &Home, seat: Seat) -> String {
    let mut c = h.brain();
    c.args(["hook", "session-start"]);
    if let Some((id, config)) = seat {
        c.args(["--caller", id]).env("CLAUDE_CONFIG_DIR", config);
    }
    let out = c.write_stdin(r#"{"source":"startup"}"#).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `reply` with the id it was asked about made alike.
fn alike(reply: (String, bool), id: &str) -> (String, bool) {
    (reply.0.replace(id, "ID"), reply.1)
}

/// The id of the note at `rel`, as the person's search names it.
fn id_of(h: &Home, word: &str, rel: &str) -> String {
    let found: Value = serde_json::from_str(&person(h, &["search", word, "--json"])).unwrap();
    found["results"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(found["hits"].as_array().into_iter().flatten())
        .find(|hit| hit["path"] == rel)
        .and_then(|hit| hit["id"].as_str())
        .unwrap_or_else(|| panic!("the person's search names no id for {rel}: {found}"))
        .to_string()
}

/// Every door `noted` notes are asked through, by each of `callers`: none of them is told of a
/// tagged note, and each is told of the untagged one.
fn no_door_tells(h: &Home, callers: &[Seat]) {
    let found = id_of(h, SECRET, DIARY);
    let random = uuid::Uuid::new_v4().to_string();
    for &caller in callers {
        let mut m = serving(h, caller);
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
        let brief = session_start(h, caller);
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
            let out = piped(h, caller, &args);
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
    assert!(person(h, &["search", SECRET]).contains(DIARY));
    assert!(person(h, &["show", DIARY]).contains(SECRET));
    assert!(person(h, &["due"]).contains(DIARY));
}

/// The floors gate is off in every release build, and with it every asker reads as the person
/// for floors: a tagged note is kept from a model all the same.
#[test]
fn with_the_floors_gate_off_a_no_ai_note_reaches_no_mcp_hook_or_non_terminal_cli_caller() {
    let h = released();
    noted(&h);
    no_door_tells(&h, &[None]);
    let mut agy = Mcp::through(&h, "antigravity", &[], &[]);
    let told = search(&mut agy, SECRET);
    assert!(!told.contains(DIARY), "{told}");

    h.share_all();
    let mut m = serving(&h, None);
    let (told, err) = m.text("search_company", json!({"query": SECRET}));
    assert!(!err && !told.contains(DIARY), "{told}");
    let (told, err) = m.text("search_company", json!({"query": PLAIN}));
    assert!(!err && told.contains(OPEN), "{told}");
}

#[cfg(unix)]
#[test]
fn a_no_ai_note_is_found_by_the_person_at_a_terminal_and_by_no_caller_of_any_tier() {
    let h = firm();
    noted(&h);
    let folders = ["noai-con", "noai-com", "noai-own"].map(config_folder);
    let ids: Vec<String> = ["consumer", "commercial", "owner"]
        .iter()
        .zip(&folders)
        .map(|(tier, folder)| seat(&h, tier, folder.path()))
        .collect();
    // A consumer seat is below the retainers' floor and sees none of them; the others meet it.
    let seats: Vec<Seat> = ids
        .iter()
        .zip(&folders)
        .map(|(id, folder)| Some((id.as_str(), folder.path())))
        .collect();
    no_door_tells(&h, &seats[1..]);
    let mut consumer = serving(&h, seats[0]);
    assert!(!search(&mut consumer, SECRET).contains(DIARY));

    // Nor is it the company's, though everything is shared.
    h.share_all();
    let mut owner = serving(&h, seats[2]);
    let (told, err) = owner.text("search_company", json!({"query": SECRET}));
    assert!(!err && !told.contains(DIARY), "{told}");

    // The tag taken off gives the note back.
    h.put(
        DIARY,
        &format!("---\nowner: riley\n---\n# Diary\n\nThe {SECRET}.\n"),
    );
    h.run(&["index"]);
    let told = search(&mut owner, SECRET);
    assert!(told.contains(DIARY), "{told}");
}

/// What a hook sends into an Antigravity conversation that follows `room` as `reader`.
fn heard(h: &Home, m: &mut Mcp, room: &str, reader: &str, conversation: &str) -> String {
    let start = json!({"conversationId": conversation, "hookEventName": "SessionStart"});
    hook(
        h,
        &["--door", "antigravity", "session-start"],
        &start.to_string(),
    );
    let (joined, err) = m.text(
        "room_join",
        json!({"room": room, "as": reader, "session": conversation}),
    );
    assert!(!err, "{joined}");
    let out = hook(
        h,
        &["--door", "antigravity", "prompt"],
        &step(conversation, 3),
    );
    let said: Value = serde_json::from_str(out.trim()).unwrap();
    format!("{joined}\n{said}")
}

fn hook(h: &Home, args: &[&str], payload: &str) -> String {
    let out = h
        .brain()
        .arg("hook")
        .args(args)
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_no_ai_post_is_in_no_room_read_of_a_model_before_or_after_a_pass() {
    for h in [released(), Home::with_floors()] {
        h.init();
        plugin_on(&h);
        let post = |text: &str| h.run(&["room", "post", "--room", "squads", "--as", "bo", text]);
        post(&format!("The {PLAIN} order is due."));
        post(&format!("The {SECRET} is due. #no-ai"));
        let mut m = Mcp::through(&h, "antigravity", &[], &[]);
        for pass in ["before", "after"] {
            if pass == "after" {
                h.run(&["index"]);
            }
            let (read, err) = m.text("room_read", json!({"room": "squads"}));
            assert!(
                !err && read.contains(PLAIN) && !read.contains(SECRET),
                "{pass}: {read}"
            );
            let (new, err) = m.text("room_new", json!({"room": "squads", "as": pass}));
            assert!(
                !err && new.contains(PLAIN) && !new.contains(SECRET),
                "{pass}: {new}"
            );
            let (list, _) = m.text("room_list", json!({}));
            assert!(list.contains("squads: 1 post"), "{pass}: {list}");
            let watched = said(&piped(
                &h,
                None,
                &[
                    "room",
                    "watch",
                    "--room",
                    "squads",
                    "--as",
                    &format!("{pass}-watch"),
                    "--once",
                ],
            ));
            assert!(
                watched.contains(PLAIN) && !watched.contains(SECRET),
                "{pass}: {watched}"
            );
            for args in [
                vec!["room", "read", "--room", "squads"],
                vec!["room", "list"],
            ] {
                let out = said(&piped(&h, None, &args));
                assert!(!out.contains(SECRET) && !out.contains("2 posts"), "{out}");
            }
            let conversation = uuid::Uuid::new_v4().to_string();
            let heard = heard(
                &h,
                &mut m,
                "squads",
                &format!("{pass}-hooked"),
                &conversation,
            );
            assert!(
                heard.contains(PLAIN) && !heard.contains(SECRET),
                "{pass}: {heard}"
            );
            assert!(person(&h, &["room", "read", "--room", "squads"]).contains(SECRET));
        }
    }
}

#[test]
fn a_tag_written_since_the_last_pass_is_met_by_every_door_that_reads_the_disk() {
    let h = released();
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
    let wrote = |rel: &str| {
        let payload = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": h.vault.path().join(rel) },
            "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
        });
        hook(&h, &["post-write"], &payload.to_string())
    };
    assert_eq!(wrote("notes/later.md"), "");
    // The positive control: the same mistake in an untagged note is quoted back.
    h.put("notes/dashed.md", "# Dashed\n\none \u{2014} two\n");
    assert!(wrote("notes/dashed.md").contains("notes/dashed.md"));
    assert!(person(&h, &["show", "notes/later.md"]).contains(SECRET));
}

#[test]
fn a_deleted_no_ai_note_is_named_to_the_person_alone() {
    let h = released();
    noted(&h);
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
    let (due, err) = serving(&h, None).text("due", json!({}));
    assert!(!err && due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
    let due = said(&piped(&h, None, &["due"]));
    assert!(due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
}

#[test]
fn a_slip_about_a_no_ai_post_is_written_into_no_room() {
    let h = released();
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

/// The files in the room `room` whose name holds `word`.
fn named_with(h: &Home, room: &str, word: &str) -> Vec<std::path::PathBuf> {
    let dir = h.vault.path().join("rooms").join(room);
    let mut found: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().contains(word))
        .collect();
    found.sort();
    found
}

/// Two asks of ana's, the first saying `first`, raised as slips once a tick finds them unshown.
fn two_slips(h: &Home, first: &str) {
    slips_room(h, "slips-inbox");
    tick(h, START);
    reads(h, "lane-ana", "ana", ANA_READ);
    ask(
        h,
        FIRST,
        &format!("For ana, from bo: the {SECRET} is in.{first}"),
    );
    ask(h, SECOND, &format!("For ana, from bo: the {PLAIN} is in."));
    // Asks no one, and is in the window of the second ask's case.
    ask(
        h,
        "2026-12-06T05:20:00Z",
        &format!("The {TAGGED} is out. #no-ai"),
    );
    tick(h, "2026-12-06T07:24:36Z");
}

#[test]
fn a_slip_about_a_no_ai_post_is_in_no_case_or_list_of_a_model_even_once_its_post_is_gone() {
    let h = released();
    two_slips(&h, " #no-ai");
    let cases = said(&piped(&h, None, &["unread-asks", "cases"]));
    assert!(cases.contains(PLAIN) && !cases.contains(SECRET), "{cases}");
    assert!(!cases.contains(TAGGED), "{cases}");
    assert!(person(&h, &["unread-asks", "cases"]).contains(TAGGED));
    let into = h.home.path().join("cases.jsonl");
    let out = piped(
        &h,
        None,
        &["unread-asks", "cases", "--into", into.to_str().unwrap()],
    );
    assert!(out.status.success(), "{}", said(&out));
    let kept = fs::read_to_string(&into).unwrap();
    assert!(kept.contains(PLAIN) && !kept.contains(SECRET), "{kept}");
    assert!(person(&h, &["unread-asks", "cases"]).contains(SECRET));
    // The ask and its copy taken away: the slip still holds its title.
    for room in ["lane-bo", "lane-ana"] {
        for file in named_with(&h, room, SECRET) {
            fs::remove_file(file).unwrap();
        }
    }
    for args in [
        vec!["unread-asks"],
        vec!["unread-asks", "--json"],
        vec!["unread-asks", "cases"],
    ] {
        let told = said(&piped(&h, None, &args));
        assert!(!told.contains(SECRET), "{args:?}: {told}");
    }
    let listed = said(&piped(&h, None, &["unread-asks"]));
    assert!(listed.contains(PLAIN), "{listed}");
    assert!(person(&h, &["unread-asks"]).contains(SECRET));
}

#[test]
fn a_slip_or_copy_made_before_its_post_was_tagged_is_read_by_no_model() {
    let h = released();
    two_slips(&h, "");
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
    let [asked] = named_with(&h, "lane-bo", SECRET).try_into().unwrap();
    let text = fs::read_to_string(&asked).unwrap();
    fs::write(&asked, format!("{text}\nSince kept back. #no-ai\n")).unwrap();
    for room in ["slips-inbox", "lane-ana"] {
        let read = said(&piped(&h, None, &["room", "read", "--room", room]));
        assert!(
            read.contains(PLAIN) && !read.contains(SECRET),
            "{room}: {read}"
        );
        assert!(person(&h, &["room", "read", "--room", room]).contains(SECRET));
    }
}

#[test]
fn a_post_that_cannot_be_read_is_named_to_no_model() {
    let h = released();
    plugin_on(&h);
    h.run(&[
        "room",
        "post",
        "--room",
        "squads",
        "--as",
        "bo",
        &format!("The {PLAIN} order is due."),
    ]);
    h.put(
        &format!("rooms/squads/20261201T000000Z-{SECRET}.md"),
        "---\ntitle: never closed #no-ai\n",
    );
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    let (read, _) = m.text("room_read", json!({"room": "squads"}));
    let (new, _) = m.text("room_new", json!({"room": "squads", "as": "cy"}));
    let (list, _) = m.text("room_list", json!({}));
    for told in [&read, &new] {
        assert!(told.contains(PLAIN) && !told.contains(SECRET), "{told}");
    }
    assert!(list.contains("squads: 1 post"), "{list}");
    for args in [
        vec!["room", "read", "--room", "squads"],
        vec!["room", "list"],
    ] {
        let out = said(&piped(&h, None, &args));
        assert!(!out.contains(SECRET) && !out.contains("2 posts"), "{out}");
    }
    assert!(person(&h, &["room", "read", "--room", "squads"]).contains(SECRET));
}

#[test]
fn a_memory_index_tagged_no_ai_is_in_no_brief() {
    let claude = super::brief::Claude::new();
    let held = claude.memory(
        "-held",
        &format!("- [diary](diary.md): the {SECRET}\n\n#no-ai\n"),
    );
    let open = claude.memory("-open", &format!("- [plain](plain.md): the {PLAIN}\n"));
    let h = super::brief::brain(&[&held, &open]);
    let brief = session_start(&h, None);
    assert!(brief.contains(PLAIN) && !brief.contains(SECRET), "{brief}");
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    let told = search(&mut m, PLAIN);
    assert!(told.contains(PLAIN) && !told.contains(SECRET), "{told}");
}

#[test]
fn a_gap_is_never_filled_from_a_no_ai_note() {
    let h = released();
    h.put("notes/a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    for word in [SECRET, PLAIN] {
        assert!(piped(&h, None, &["search", word]).status.success());
    }
    let open = || -> Vec<String> {
        let gaps: Value = serde_json::from_str(&person(&h, &["gaps", "--json"])).unwrap();
        let open = gaps["open"].as_array().unwrap().iter();
        let mut open: Vec<String> = open.map(|g| g["query"].as_str().unwrap().into()).collect();
        open.sort();
        open
    };
    assert_eq!(open(), [PLAIN, SECRET]);
    h.put(
        "notes/held.md",
        &format!("The {SECRET} is moored. #no-ai\n"),
    );
    h.put("notes/open.md", &format!("The {PLAIN} is moored.\n"));
    h.run(&["index"]);
    assert_eq!(open(), [SECRET]);
}

#[test]
fn a_miss_is_read_out_to_the_person_alone() {
    let h = released();
    noted(&h);
    person(
        &h,
        &[
            "misses",
            "report",
            "--query",
            "where it stays",
            "--kind",
            "missing",
            "--expected",
            &format!("the {SECRET}"),
            "--truth",
            "in the diary",
            "--source",
            DIARY,
        ],
    );
    for args in [
        vec!["misses"],
        vec!["misses", "--json"],
        vec!["misses", "cases"],
    ] {
        let out = piped(&h, None, &args);
        let told = said(&out);
        assert!(out.status.success(), "{args:?}: {told}");
        assert!(
            !told.contains(SECRET) && !told.contains(DIARY),
            "{args:?}: {told}"
        );
    }
    assert!(person(&h, &["misses", "--json"]).contains(SECRET));
}

/// A folder of notes to import: one tagged `no-ai` and one not, each with no source and a link
/// to a note that is not there.
fn to_import() -> tempfile::TempDir {
    let src = tempfile::tempdir().unwrap();
    fs::write(
        src.path().join(format!("{SECRET}.md")),
        "# Held\n\nwords [[nowhere-held]] #no-ai\n",
    )
    .unwrap();
    fs::write(
        src.path().join(format!("{PLAIN}.md")),
        "# Plain\n\nwords [[nowhere-plain]]\n",
    )
    .unwrap();
    src
}

#[test]
fn an_import_report_names_no_no_ai_note_to_a_model() {
    let src = to_import();
    let from = src.path().to_str().unwrap();
    let args = ["import", "learning-loop", "--from", from];
    let h = released();
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert!(told.contains("nowhere-plain"), "{told}");
    assert!(
        !told.contains(SECRET) && !told.contains("nowhere-held"),
        "{told}"
    );
    // Both copies changed on both sides: a conflict each, named for the untagged one alone.
    for name in [SECRET, PLAIN] {
        let rel = format!("{name}.md");
        let mine = fs::read_to_string(h.vault.path().join(&rel)).unwrap();
        h.put(&rel, &format!("{mine}\nmine\n"));
        let theirs = fs::read_to_string(src.path().join(&rel)).unwrap();
        fs::write(src.path().join(&rel), format!("{theirs}\ntheirs\n")).unwrap();
    }
    let told = said(&piped(&h, None, &args));
    assert!(told.contains(&format!("  {PLAIN}.md")), "{told}");
    assert!(!told.contains(SECRET), "{told}");
    let told = person(&h, &args);
    assert!(told.contains(&format!("  {SECRET}.md")), "{told}");
    let h = released();
    let told = person(&h, &args);
    assert!(told.contains("nowhere-held"), "{told}");
}

#[test]
fn a_reply_is_copied_to_no_asker_whose_ask_is_no_ai() {
    let h = released();
    for room in ["lane-bo", "lane-cy"] {
        h.run(&["room", "post", "--room", room, "--as", "dee", "up"]);
    }
    let asked = |from: &str, text: String| {
        h.run(&["room", "post", "--room", "lane-ana", "--as", from, &text]);
    };
    asked(
        "bo",
        format!("For ana, from bo: is the {SECRET} in? #no-ai"),
    );
    asked("cy", format!("For ana, from cy: is the {PLAIN} in?"));
    let out = said(&piped(
        &h,
        None,
        &[
            "room",
            "post",
            "--room",
            "lane-ana",
            "--as",
            "ana",
            "It is in.",
        ],
    ));
    assert!(out.contains("lane-cy") && !out.contains("lane-bo"), "{out}");
}

#[test]
fn an_earlier_reply_names_no_note_tagged_since_to_a_model() {
    let h = released();
    noted(&h);
    let id = id_of(&h, PLAIN, OPEN);
    let mut m = serving(&h, None);
    assert!(search(&mut m, PLAIN).contains(&id));
    drop(m);
    super::calls::written(&h, 1);
    h.put(
        OPEN,
        &format!("---\nowner: riley\n---\n# Plain\n\nThe {PLAIN}. #no-ai\n"),
    );
    h.run(&["index"]);
    let told = said(&piped(&h, None, &["calls", "--json"]));
    assert!(
        told.contains("search_my_brain") && !told.contains(&id),
        "{told}"
    );
    assert!(person(&h, &["calls", "--json"]).contains(&id));
    // Nor once the note is gone.
    fs::remove_file(h.vault.path().join(OPEN)).unwrap();
    h.run(&["index"]);
    h.run(&["index"]);
    let told = said(&piped(&h, None, &["calls", "--json"]));
    assert!(!told.contains(&id), "{told}");
}

#[test]
fn a_model_is_told_neither_what_a_pass_counted_nor_a_tagged_notes_key() {
    let h = released();
    let key = format!("ghp_{}", "a1B2".repeat(9));
    // A memory copy holding a key is withheld, and status names it.
    h.put(
        &format!("working-memory/{SECRET}.md"),
        &format!("# Held\n\n{key} #no-ai\n"),
    );
    h.put(
        &format!("working-memory/{PLAIN}.md"),
        &format!("# Open\n\n{key}\n"),
    );
    h.put(OPEN, "# Plain\n\nwords\n");
    let out = piped(&h, None, &["index"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "the index pass ran\n");
    let status = said(&piped(&h, None, &["status"]));
    assert!(
        status.contains(PLAIN) && !status.contains(SECRET),
        "{status}"
    );
    assert!(person(&h, &["status"]).contains(SECRET));
    h.put(LATE, "# Late\n\nwords\n");
    assert!(person(&h, &["index"]).contains("1 added"));
}
