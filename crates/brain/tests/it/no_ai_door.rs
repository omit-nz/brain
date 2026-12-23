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
    asking(h, seat, args).output().unwrap()
}

/// `piped`, not run yet.
fn asking(h: &Home, seat: Seat, args: &[&str]) -> std::process::Command {
    let mut c = h.command();
    if let Some((id, config)) = seat {
        c.env("BRAIN_CALLER", id).env("CLAUDE_CONFIG_DIR", config);
    }
    c.args(args).stdin(Stdio::null());
    c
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
        // `brain confirm` and the resolver it names a note through: by path, id, title or near
        // words, a tagged note is neither confirmed nor named.
        let read = |rel: &str| fs::read_to_string(h.vault.path().join(rel)).unwrap();
        let before = [DIARY, BY_TAGS].map(read);
        for target in [
            DIARY,
            found.as_str(),
            BY_TAGS,
            "Diary",
            "Tagged",
            "diary tagged",
        ] {
            let out = piped(h, caller, &["confirm", target]);
            // What was asked for is said back; nothing else names a tagged note.
            let text = said(&out).replace(target, "TARGET");
            assert!(!out.status.success(), "{caller:?} {target}: {text}");
            assert!(
                !text.contains("Confirmed") && !text.contains(DIARY) && !text.contains(BY_TAGS),
                "{caller:?} {target}: {text}"
            );
        }
        // Each beside a name of its shape that no note has: a title, and a path in the folder.
        for (target, missing) in [("Diary", "Kumquat"), (BY_TAGS, "retainers/nothing-here.md")] {
            let hidden = m.text("confirm", json!({"target": target}));
            let none = m.text("confirm", json!({"target": missing}));
            assert_eq!(
                alike(hidden, target),
                alike(none, missing),
                "{caller:?} confirm {target}"
            );
        }
        assert_eq!([DIARY, BY_TAGS].map(read), before, "{caller:?}");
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
        // A tagged file that is there answers `show` as a path with no file does.
        let missing = "retainers/nothing-here.md";
        for rel in [DIARY, BY_TAGS] {
            let hidden = said(&piped(h, caller, &["show", rel])).replace(rel, "TARGET");
            let none = said(&piped(h, caller, &["show", missing])).replace(missing, "TARGET");
            assert_eq!(hidden, none, "{caller:?} show {rel}");
        }
    }
    // A tag written since the pass, at the same size and time, so the index still names the note
    // and the file alone says it: `show` by its title or id answers as the miss too.
    let late = h.vault.path().join(LATE);
    h.put(LATE, "# Late\n\nquiet words.\n");
    h.run(&["index"]);
    let id = id_of(h, "quiet", LATE);
    let at = fs::metadata(&late).unwrap().modified().unwrap();
    h.put(LATE, "# Late\n\nquiet #no-ai\n");
    fs::File::options()
        .write(true)
        .open(&late)
        .unwrap()
        .set_modified(at)
        .unwrap();
    let random = uuid::Uuid::new_v4().to_string();
    for &caller in callers {
        for (hidden, missing) in [("Late", "Kumquat"), (id.as_str(), random.as_str())] {
            let a = said(&piped(h, caller, &["show", hidden])).replace(hidden, "NAME");
            let b = said(&piped(h, caller, &["show", missing])).replace(missing, "NAME");
            assert_eq!(a, b, "{caller:?} show {hidden}");
        }
    }
    assert!(person(h, &["show", LATE]).contains("#no-ai"));
    assert!(person(h, &["search", SECRET]).contains(DIARY));
    assert!(person(h, &["show", DIARY]).contains(SECRET));
    assert!(person(h, &["due"]).contains(DIARY));
    let theirs = person(h, &["confirm", "Diary"]);
    assert!(theirs.contains(&format!("Confirmed: {DIARY}.")), "{theirs}");
    // An index that is updating or busy is a state to try again in, not a miss: a model asking
    // for an existing note by its id is told what the person is told.
    let open = id_of(h, PLAIN, OPEN);
    let miss = said(&piped(h, callers[0], &["show", "Kumquat"])).replace("Kumquat", "NAME");
    let theirs = || {
        let mut c = h.command();
        c.args(["show", &open]);
        said(&typed(c, ""))
    };
    let conn = rusqlite::Connection::open(h.index_db()).unwrap();
    conn.execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    drop(conn);
    let updating = theirs();
    assert!(updating.contains("update its record"), "{updating}");
    for &caller in callers {
        let told = said(&piped(h, caller, &["show", &open]));
        assert_ne!(told.replace(&open, "NAME"), miss, "{caller:?} updating");
        assert_eq!(told, updating, "{caller:?} updating");
    }
    h.run(&["index"]);
    let holder = rusqlite::Connection::open(h.index_db()).unwrap();
    holder
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; INSERT INTO meta(key, value) VALUES ('held', '1');",
        )
        .unwrap();
    // Held for as long as this looks, so nobody waits out the whole of what brain gives a lock.
    let wait = ("BRAIN_TEST_BUSY_MS", "200");
    let mut c = h.command();
    c.args(["show", &open]).env(wait.0, wait.1);
    let busy = said(&typed(c, ""));
    assert!(busy.contains("locked"), "{busy}");
    for &caller in callers {
        let mut c = asking(h, caller, &["show", &open]);
        let told = said(&c.env(wait.0, wait.1).output().unwrap());
        assert_ne!(told.replace(&open, "NAME"), miss, "{caller:?} busy");
        assert_eq!(told, busy, "{caller:?} busy");
    }
    drop(holder);
    // With no index to read, `show` tells a model nothing new: a tagged file and a name no note
    // has both answer as a plain miss does, which names no near note, and no index is read.
    let plain: Vec<String> = callers
        .iter()
        .map(|&caller| said(&piped(h, caller, &["show", "Kumquat"])).replace("Kumquat", "NAME"))
        .collect();
    fs::remove_file(h.index_db()).unwrap();
    for (&caller, plain) in callers.iter().zip(&plain) {
        for name in [DIARY, "Kumquat"] {
            let told = said(&piped(h, caller, &["show", name])).replace(name, "NAME");
            assert_eq!(&told, plain, "{caller:?} show {name} with no index");
            // The plain miss with nothing after it: no near note is listed.
            assert!(
                !told.contains("Near notes") && told.lines().count() == 1,
                "{told}"
            );
        }
    }
    assert!(person(h, &["show", DIARY]).contains(SECRET));
    // The person is told the record is missing in one sentence, said once.
    let theirs = said(&{
        let mut c = h.command();
        c.args(["show", "Kumquat"]);
        typed(c, "")
    });
    assert_eq!(
        theirs.matches("its record of your notes").count(),
        1,
        "{theirs}"
    );
    // An index file that is there and empty is one a writer is still making: a model is told
    // what the person is told, not a miss.
    fs::write(h.index_db(), "").unwrap();
    let making = said(&{
        let mut c = h.command();
        c.args(["show", &open]);
        typed(c, "")
    });
    assert!(making.contains("update its record"), "{making}");
    for &caller in callers {
        let told = said(&piped(h, caller, &["show", &open]));
        assert_ne!(told.replace(&open, "NAME"), miss, "{caller:?} empty index");
        assert_eq!(told, making, "{caller:?} empty index");
    }
    fs::remove_file(h.index_db()).unwrap();
    h.run(&["index"]);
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

/// A folder whose mode a test took away, given back when the test ends, however it ends.
#[cfg(unix)]
struct Shut(std::path::PathBuf);

#[cfg(unix)]
impl Shut {
    /// `dir` with `mode`; none where that keeps nobody out, as for root, who a test of it can say
    /// nothing of.
    fn new(dir: &Path, mode: u32) -> Option<Shut> {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        let shut = Shut(dir.to_path_buf());
        let kept_out = if mode & 0o400 == 0 {
            fs::read_dir(dir).is_err()
        } else {
            tempfile::tempfile_in(dir).is_err()
        };
        kept_out.then_some(shut)
    }
}

#[cfg(unix)]
impl Drop for Shut {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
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
    // A file no pass has read yet is judged by its bytes: shown untagged, held back tagged.
    h.put("notes/unread.md", "# Unread\n\nplain words\n");
    h.put(
        "notes/unread-tagged.md",
        &format!("# Unread\n\n{SECRET} #no-ai\n"),
    );
    let out = piped(&h, None, &["show", "notes/unread.md"]);
    assert!(said(&out).contains("plain words"), "{}", said(&out));
    let out = piped(&h, None, &["show", "notes/unread-tagged.md"]);
    assert!(
        !out.status.success() && !said(&out).contains(SECRET),
        "{}",
        said(&out)
    );
    assert!(person(&h, &["show", "notes/unread-tagged.md"]).contains(SECRET));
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

/// What `brain args` prints for the person at a terminal, with `env` set.
fn person_with(h: &Home, env: &[(&str, &str)], args: &[&str]) -> String {
    let mut c = h.command();
    c.envs(env.iter().copied()).args(args);
    let out = typed(c, "");
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The `id:` line of the post at `path`.
fn post_id(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    let line = text.lines().find(|l| l.starts_with("id: ")).unwrap();
    line["id: ".len()..].trim().to_string()
}

#[test]
fn a_review_date_clearing_tells_a_model_nothing_of_a_tagged_note() {
    let h = released();
    noted(&h);
    let clear = [
        "import",
        "clear-review-dates",
        "--imported-on",
        "2026-11-25",
    ];
    let with = said(&piped(&h, None, &clear));
    assert!(person(&h, &clear).contains("2 set some other way"));
    fs::remove_file(h.vault.path().join(DIARY)).unwrap();
    h.run(&["index"]);
    let without = said(&piped(&h, None, &clear));
    assert_eq!(with, without);
}

#[test]
fn a_provider_import_names_and_counts_no_tagged_note_to_a_model() {
    let src = tempfile::tempdir().unwrap();
    let held =
        super::provider_import::export_about(src.path(), "claude", "the quokkasecret #no-ai");
    let h = released();
    let told = said(&piped(
        &h,
        None,
        &["import", "claude", held.to_str().unwrap()],
    ));
    assert!(told.contains("0 new, 0 updated, 0 unchanged"), "{told}");
    let src = tempfile::tempdir().unwrap();
    let open = super::provider_import::export_about(src.path(), "chatgpt", PLAIN);
    let args = ["import", "chatgpt", open.to_str().unwrap()];
    let told = said(&piped(&h, None, &args));
    assert!(told.contains("1 new"), "{told}");
    // The person writes the tag into the copy, which is theirs now.
    let dir = h.vault.path().join("ai-history/chatgpt");
    let [copy] = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let text = fs::read_to_string(&copy).unwrap();
    fs::write(&copy, format!("{text}\nmine #no-ai\n")).unwrap();
    let told = said(&piped(&h, None, &args));
    assert!(
        !told.contains("left as you changed") && !told.contains("ai-history/"),
        "{told}"
    );
    assert!(person(&h, &args).contains("left as you changed"));
}

#[test]
fn an_import_counts_no_no_ai_note_to_a_model() {
    let src = to_import();
    let from = src.path().to_str().unwrap();
    let args = ["import", "learning-loop", "--from", from];
    let h = released();
    let told = said(&piped(&h, None, &args));
    assert!(
        told.contains("1 new, 0 updated, 0 unchanged, 0 conflicts, 0 skipped"),
        "{told}"
    );
    let told = said(&piped(&h, None, &args));
    assert!(told.contains("0 new, 0 updated, 1 unchanged"), "{told}");
    assert!(person(&h, &args).contains("2 unchanged"));
    for name in [SECRET, PLAIN] {
        let rel = format!("{name}.md");
        let mine = fs::read_to_string(h.vault.path().join(&rel)).unwrap();
        h.put(&rel, &format!("{mine}\nmine\n"));
        let theirs = fs::read_to_string(src.path().join(&rel)).unwrap();
        fs::write(src.path().join(&rel), format!("{theirs}\ntheirs\n")).unwrap();
    }
    let told = said(&piped(&h, None, &args));
    assert!(told.contains("1 conflict,"), "{told}");
}

#[test]
fn a_link_to_a_no_ai_note_reads_to_a_model_as_a_link_to_no_note() {
    let src = tempfile::tempdir().unwrap();
    fs::write(
        src.path().join(format!("{PLAIN}.md")),
        format!("# Plain\n\nwords [[{SECRET}]]\n"),
    )
    .unwrap();
    let from = src.path().to_str().unwrap();
    let args = ["import", "learning-loop", "--from", from];
    let h = released();
    h.put(
        &format!("retainers/{SECRET}.md"),
        "# Held\n\nwords #no-ai\n",
    );
    let broken = format!("-> [[{SECRET}]]");
    let told = said(&piped(&h, None, &args));
    assert!(told.contains(&broken), "{told}");
    assert!(!person(&h, &args).contains(&broken));
}

/// A followed auto-memory whose one memory's copy the person tagged, and whose source then went:
/// what two passes after that say, each run by `run`.
fn tagged_copy_kept(run: impl Fn(&Home, &[&str]) -> String) -> (Home, tempfile::TempDir, String) {
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    let source = memory.join(format!("{SECRET}.md"));
    for path in [source.clone(), memory.join(format!("{PLAIN}.md"))] {
        fs::write(
            path,
            "---\nname: held\ndescription: kept\ntype: project\n---\n",
        )
        .unwrap();
    }
    let h = released();
    person(&h, &["memory", "follow", projects.path().to_str().unwrap()]);
    let copy = h
        .vault
        .path()
        .join(format!("working-memory/-proj/{SECRET}.md"));
    let text = fs::read_to_string(&copy).unwrap();
    fs::write(&copy, format!("{text}\nmine #no-ai\n")).unwrap();
    fs::remove_file(&source).unwrap();
    let told = run(&h, &["memory", "run"]) + &run(&h, &["memory", "run"]);
    (h, projects, told)
}

#[test]
fn a_memory_pass_or_trim_names_no_tagged_copy_to_a_model() {
    let (_, _, told) = tagged_copy_kept(person);
    assert!(
        told.contains(&format!("kept as it is: working-memory/-proj/{SECRET}.md")),
        "{told}"
    );
    let (h, projects, told) = tagged_copy_kept(|h, args| said(&piped(h, None, args)));
    assert!(!told.contains(SECRET), "{told}");
    // A long index tagged `no-ai` is left as it is, and that is told to the person alone.
    let mut index = String::new();
    for i in 0..220 {
        index.push_str(&format!("- [n{i}](n{i}.md): rule {i}\n"));
    }
    let memory = projects.path().join("-proj/memory");
    fs::write(memory.join("MEMORY.md"), format!("{index}#no-ai\n")).unwrap();
    let told = said(&piped(&h, None, &["memory", "trim", "on"]));
    assert!(
        !told.contains("-proj") && !told.contains("moved,"),
        "{told}"
    );
}

#[test]
fn a_slip_reported_on_a_copy_of_a_post_tagged_since_names_no_original_to_a_model() {
    let h = released();
    two_slips(&h, "");
    let [asked] = named_with(&h, "lane-bo", SECRET).try_into().unwrap();
    let original = post_id(&asked);
    let text = fs::read_to_string(&asked).unwrap();
    fs::write(&asked, format!("{text}\nSince kept back. #no-ai\n")).unwrap();
    let [copy] = named_with(&h, "lane-ana", SECRET).try_into().unwrap();
    let rel = format!(
        "rooms/lane-ana/{}",
        copy.file_name().unwrap().to_string_lossy()
    );
    let report = [
        "unread-asks",
        "report",
        "--room",
        "lane-ana",
        "--post",
        &rel,
        "--owes",
        "ana",
    ];
    let out = piped(&h, None, &report);
    let told = said(&out);
    assert!(!out.status.success(), "{told}");
    assert!(
        !told.contains("lane-bo") && !told.contains(&original),
        "{told}"
    );
    let (told, _) = serving(&h, None).text(
        "report_slip",
        json!({"room": "lane-ana", "post": rel, "owes": "ana"}),
    );
    assert!(
        !told.contains("lane-bo") && !told.contains(&original),
        "{told}"
    );
    // Nor is a slip of that post, which a room read would not show it, there to report.
    let [slip] = named_with(&h, "slips-inbox", "unread-ask")
        .into_iter()
        .filter(|p| fs::read_to_string(p).unwrap().contains(SECRET))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let rel = format!(
        "rooms/slips-inbox/{}",
        slip.file_name().unwrap().to_string_lossy()
    );
    let out = piped(
        &h,
        None,
        &[
            "unread-asks",
            "report",
            "--room",
            "slips-inbox",
            "--post",
            &rel,
            "--owes",
            "ana",
        ],
    );
    assert!(!out.status.success(), "{}", said(&out));
    assert!(person(&h, &report).contains("unread ask"));
}

#[test]
fn status_counts_no_copy_behind_a_tagged_source_to_a_model() {
    let src = to_import();
    let from = src.path().to_str().unwrap();
    let h = released();
    person(&h, &["import", "learning-loop", "--from", from]);
    let rel = format!("{SECRET}.md");
    let theirs = fs::read_to_string(src.path().join(&rel)).unwrap();
    fs::write(src.path().join(&rel), format!("{theirs}\nmore\n")).unwrap();
    let status = said(&piped(&h, None, &["status"]));
    assert!(!status.contains("behind"), "{status}");
    let status: Value =
        serde_json::from_str(&said(&piped(&h, None, &["status", "--json"]))).unwrap();
    assert!(status["behind_source"].is_null(), "{status}");
    assert!(person(&h, &["status"]).contains("1 copy is behind its source"));
}

#[test]
fn status_counts_no_copy_or_slip_of_a_post_tagged_since_to_a_model() {
    let h = released();
    two_slips(&h, "");
    let [asked] = named_with(&h, "lane-bo", SECRET).try_into().unwrap();
    let text = fs::read_to_string(&asked).unwrap();
    fs::write(&asked, format!("{text}\nSince kept back. #no-ai\n")).unwrap();
    h.run(&["index"]);
    let copies = |status: &str| -> u64 {
        let v: Value = serde_json::from_str(status).unwrap();
        let skipped = v["skipped"].as_object().unwrap();
        (skipped.iter())
            .filter(|(why, _)| why.starts_with("room copy"))
            .map(|(_, n)| n.as_u64().unwrap())
            .sum()
    };
    let theirs = copies(&person(&h, &["status", "--json"]));
    let told = copies(&said(&piped(&h, None, &["status", "--json"])));
    assert!(told < theirs, "{told} of {theirs}");
}

#[test]
fn status_names_no_withheld_file_tagged_and_gone_since_the_last_pass_to_a_model() {
    let h = released();
    let key = format!("ghp_{}", "a1B2".repeat(9));
    let held = format!("working-memory/{SECRET}.md");
    h.put(&held, &format!("# Held\n\n{key} #no-ai\n"));
    h.run(&["index"]);
    assert!(person(&h, &["status"]).contains(SECRET));
    fs::remove_file(h.vault.path().join(&held)).unwrap();
    let status = said(&piped(&h, None, &["status"]));
    assert!(!status.contains(SECRET), "{status}");
}

/// A file larger than a note may be is not read to learn its tag: held back as one that may say
/// it, from a model's status counts after a pass and from an import's report. The person sees it.
#[test]
fn a_file_too_large_to_read_is_named_to_no_model() {
    // Sparse, with no tag in it: only reading it all would say it is untagged.
    let huge = |dir: &Path| {
        let file = fs::File::create(dir.join("quokkahuge.md")).unwrap();
        file.set_len(brain_note::MAX_NOTE_BYTES + 1).unwrap();
    };
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    huge(h.vault.path());
    h.run(&["index"]);
    // Status counts a skipped file by its reason, to the person alone here.
    let status = said(&piped(&h, None, &["status"]));
    assert!(!status.contains("too large"), "{status}");
    let theirs = person(&h, &["status"]);
    assert!(theirs.contains("skipped, too large: 1"), "{theirs}");

    let src = tempfile::tempdir().unwrap();
    huge(src.path());
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--dry-run",
    ];
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert!(
        !told.contains("quokkahuge") && told.contains(" 0 skipped"),
        "{told}"
    );
    assert!(person(&h, &args).contains("quokkahuge"));
}

/// Holds a post as the person at a terminal, and gives the held post's id.
fn hold(h: &Home, text: &str) -> String {
    hold_with(h, text, &[])
}

/// `hold`, with `extra` arguments to `room post`.
fn hold_with(h: &Home, text: &str, extra: &[&str]) -> String {
    let mut args = vec![
        "room",
        "post",
        text,
        "--as",
        "ana",
        "--at",
        "2099-01-01T09:00:00Z",
    ];
    args.extend_from_slice(extra);
    let said = person(h, &args);
    let id = said
        .strip_prefix("held ")
        .unwrap_or_else(|| panic!("{said}"));
    id.split_whitespace().next().unwrap().to_string()
}

/// A home with an indexed note, so the vault has its mark and a post can be held in it.
fn holding() -> Home {
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    h.run(&["index"]);
    h
}

/// A post held for a time that says `no-ai` is a post like any other: a model's list of held
/// posts names nothing of it, not its words, its id or a count with it in, and nothing of an
/// entry brain cannot read. The person sees both.
#[test]
fn a_held_post_tagged_no_ai_is_in_no_list_of_a_model() {
    let h = holding();
    let tagged = hold(&h, &format!("For bo: the {SECRET} order #no-ai"));
    let plain = hold(&h, &format!("For bo: the {PLAIN} order"));
    let held = h.home.path().join("data/room-scheduled");
    fs::write(held.join("quokkajunk.json"), "not json").unwrap();
    let out = piped(&h, None, &["room", "scheduled"]);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert_eq!(told.lines().count(), 1, "{told}");
    assert!(told.contains(PLAIN) && told.contains(&plain), "{told}");
    let out = piped(&h, None, &["room", "scheduled", "--json"]);
    let json = String::from_utf8_lossy(&out.stdout).into_owned();
    let listed: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{json}");
    for told in [told, json] {
        assert!(
            !told.contains(SECRET) && !told.contains(&tagged) && !told.contains("quokkajunk"),
            "{told}"
        );
    }
    let theirs = person(&h, &["room", "scheduled"]);
    for word in [SECRET, tagged.as_str(), PLAIN, "quokkajunk"] {
        assert!(theirs.contains(word), "{word}: {theirs}");
    }
}

/// A model cancelling a tagged held post is answered as for an id that is not held, and nothing
/// is cancelled. The person at a terminal cancels it.
#[test]
fn a_held_post_tagged_no_ai_is_cancelled_by_no_model() {
    let h = holding();
    let tagged = hold(&h, &format!("For bo: the {SECRET} order #no-ai"));
    let file = h
        .home
        .path()
        .join(format!("data/room-scheduled/{tagged}.json"));
    let missing = uuid::Uuid::new_v4().to_string();
    let hidden = said(&piped(&h, None, &["room", "cancel", &tagged])).replace(&tagged, "ID");
    let none = said(&piped(&h, None, &["room", "cancel", &missing])).replace(&missing, "ID");
    assert_eq!(hidden, none);
    assert!(file.is_file());
    assert!(person(&h, &["room", "cancel", &tagged]).contains("cancelled"));
    assert!(!file.exists());
}

/// A held post whose title alone says `no-ai` is held back as one whose text says it: a model's
/// list names nothing of it and its cancel answers as for an id not held. The person sees it.
#[test]
fn a_held_post_titled_no_ai_is_listed_and_cancelled_by_no_model() {
    let h = holding();
    let title = format!("the {SECRET} order #no-ai");
    let tagged = hold_with(&h, "For bo: the kumquat crates", &["--title", &title]);
    let plain = hold(&h, &format!("For bo: the {PLAIN} order"));
    let file = h
        .home
        .path()
        .join(format!("data/room-scheduled/{tagged}.json"));
    let out = piped(&h, None, &["room", "scheduled"]);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert_eq!(told.lines().count(), 1, "{told}");
    assert!(told.contains(&plain), "{told}");
    let out = piped(&h, None, &["room", "scheduled", "--json"]);
    let json = String::from_utf8_lossy(&out.stdout).into_owned();
    let listed: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{json}");
    for told in [told, json] {
        assert!(
            !told.contains(SECRET) && !told.contains(&tagged) && !told.contains("kumquat"),
            "{told}"
        );
    }
    let missing = uuid::Uuid::new_v4().to_string();
    assert_eq!(cancelled(&h, &tagged), cancelled(&h, &missing));
    let out = piped(&h, None, &["room", "cancel", &tagged]);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(file.is_file());
    let theirs = person(&h, &["room", "scheduled"]);
    assert!(
        theirs.contains(SECRET) && theirs.contains(&tagged),
        "{theirs}"
    );
    assert!(person(&h, &["room", "cancel", &tagged]).contains("cancelled"));
    assert!(!file.exists());
}

#[test]
fn a_gap_the_person_logged_near_a_no_ai_note_names_no_area_to_a_model() {
    let h = released();
    h.put(
        "retainers/acme.md",
        "the acme account renews in march #no-ai\n",
    );
    let embed = [("BRAIN_TEST_EMBEDDER", "1")];
    person_with(&h, &embed, &["index"]);
    person_with(&h, &embed, &["search", "what is the wifi password"]);
    assert!(person(&h, &["gaps", "--json"]).contains("retainers"));
    let told = said(&piped(&h, None, &["gaps", "--json"]));
    assert!(
        told.contains("wifi") && !told.contains("retainers"),
        "{told}"
    );
    let told = said(&piped(&h, None, &["gaps"]));
    assert!(
        told.contains("wifi") && !told.contains("retainers"),
        "{told}"
    );
}

#[test]
fn an_earlier_reply_names_no_post_tagged_since_to_a_model() {
    let h = released();
    h.run(&[
        "room",
        "post",
        "--room",
        "squads",
        "--as",
        "bo",
        &format!("The {PLAIN} order is due."),
    ]);
    let [post] = named_with(&h, "squads", PLAIN).try_into().unwrap();
    let id = post_id(&post);
    let mut m = serving(&h, None);
    let (read, _) = m.text("room_read", json!({"room": "squads"}));
    assert!(read.contains(&id), "{read}");
    drop(m);
    super::calls::written(&h, 1);
    let text = fs::read_to_string(&post).unwrap();
    fs::write(&post, format!("{text}\nSince kept back. #no-ai\n")).unwrap();
    let told = said(&piped(&h, None, &["calls", "--json"]));
    assert!(told.contains("room_read") && !told.contains(&id), "{told}");
    assert!(person(&h, &["calls", "--json"]).contains(&id));
}

#[test]
fn a_room_list_counts_a_copy_of_an_untagged_post_for_a_model() {
    let h = released();
    two_slips(&h, "");
    // How many posts the list gives lane-ana.
    let count = |list: &str| -> String {
        let line = list.lines().find(|l| l.contains("lane-ana"));
        let line = line.unwrap_or_else(|| panic!("{list}"));
        let words: Vec<&str> = line.split_whitespace().collect();
        let at = words.iter().position(|w| w.starts_with("post"));
        words[at.unwrap_or_else(|| panic!("{line}")) - 1].to_string()
    };
    let theirs = count(&person(&h, &["room", "list"]));
    assert_eq!(theirs, "3");
    assert_eq!(count(&said(&piped(&h, None, &["room", "list"]))), theirs);
    let (list, _) = serving(&h, None).text("room_list", json!({}));
    assert_eq!(count(&list), theirs);
}

/// A followed auto-memory whose `held` memory is tagged in its frontmatter, whose `odd` one has
/// frontmatter that closes and YAML cannot read, and whose `quokkastub` one is tagged and holds a
/// key; `plain` is tagged nowhere.
fn memories_tagged_at_the_top() -> tempfile::TempDir {
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    let put = |name: &str, text: &str| fs::write(memory.join(format!("{name}.md")), text).unwrap();
    put(
        "held",
        &format!(
            "---\nname: held\ndescription: {SECRET}\ntype: project\ntags: [no-ai]\n---\nbody\n"
        ),
    );
    put(
        "odd",
        "---\nname: odd\ndescription: quokkaodd\ntype: project\ntags: [#a, #b]\n---\nbody\n",
    );
    put(
        "quokkastub",
        &format!(
            "---\nname: stub\ntype: project\ntags: [no-ai]\n---\nkept by the door, DB_PASSWORD={}\n",
            "q7".repeat(6)
        ),
    );
    put(
        "plain",
        &format!("---\nname: plain\ndescription: {PLAIN}\ntype: project\n---\nbody\n"),
    );
    projects
}

fn memory_copy(name: &str) -> String {
    format!("working-memory/-proj/{name}.md")
}

#[test]
fn a_memory_tagged_in_its_frontmatter_is_found_by_no_model() {
    let projects = memories_tagged_at_the_top();
    let h = released();
    person(&h, &["memory", "follow", projects.path().to_str().unwrap()]);
    h.run(&["index"]);
    for (word, name) in [(SECRET, "held"), ("quokkaodd", "odd")] {
        let told = said(&piped(&h, None, &["search", word, "--json"]));
        assert!(!told.contains(&memory_copy(name)), "{word}: {told}");
        let theirs = person(&h, &["search", word]);
        assert!(theirs.contains(&memory_copy(name)), "{word}: {theirs}");
    }
    let told = said(&piped(&h, None, &["search", PLAIN, "--json"]));
    assert!(told.contains(&memory_copy("plain")), "{told}");
    // The stub of a tagged memory names its file, so it is held back with it.
    let stub = memory_copy("quokkastub");
    let out = piped(&h, None, &["show", &stub]);
    let told = said(&out);
    assert!(!out.status.success(), "{told}");
    assert!(!told.contains("brain did not copy"), "{told}");
    assert!(person(&h, &["show", &stub]).contains("brain did not copy"));
}

#[test]
fn a_copy_written_without_its_memorys_tag_gets_it_on_the_next_pass() {
    let projects = memories_tagged_at_the_top();
    let h = released();
    person(&h, &["memory", "follow", projects.path().to_str().unwrap()]);
    // As an earlier release wrote it: no tag, and the ledger says brain wrote it so.
    let at = h.vault.path().join(memory_copy("held"));
    let bare: String = fs::read_to_string(&at)
        .unwrap()
        .lines()
        .filter(|l| !l.contains("no-ai"))
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(&at, &bare).unwrap();
    super::follow::record(&h, "held", "dst_hash", &bare);
    h.run(&["index"]);
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(told.contains(&memory_copy("held")), "{told}");
    person(&h, &["memory", "run"]);
    h.run(&["index"]);
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(!told.contains(&memory_copy("held")), "{told}");
    assert!(person(&h, &["search", SECRET]).contains(&memory_copy("held")));
}

/// `memory_copy("held")` as an earlier release wrote it, with no tag, after a follow of
/// `memories_tagged_at_the_top`, and recorded as brain's.
fn held_copy_untagged(h: &Home) -> (std::path::PathBuf, String) {
    let at = h.vault.path().join(memory_copy("held"));
    let bare: String = fs::read_to_string(&at)
        .unwrap()
        .lines()
        .filter(|l| !l.contains("no-ai"))
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(&at, &bare).unwrap();
    super::follow::record(h, "held", "dst_hash", &bare);
    (at, bare)
}

/// A copy that only lacks its memory's tag gets the tag and keeps the dates a confirm wrote.
#[test]
fn a_confirmed_copy_without_its_memorys_tag_keeps_its_dates_when_tagged() {
    let projects = memories_tagged_at_the_top();
    let h = released();
    person(&h, &["memory", "follow", projects.path().to_str().unwrap()]);
    let (at, _) = held_copy_untagged(&h);
    h.run(&["index"]);
    let theirs = person(&h, &["confirm", &memory_copy("held")]);
    assert!(theirs.contains("Confirmed"), "{theirs}");
    let confirmed = fs::read_to_string(&at).unwrap();
    let dates: Vec<&str> = confirmed
        .lines()
        .filter(|l| l.starts_with("confirmed:") || l.starts_with("review:"))
        .collect();
    assert_eq!(dates.len(), 2, "{confirmed}");
    person(&h, &["memory", "run"]);
    let after = fs::read_to_string(&at).unwrap();
    assert!(after.lines().any(|l| l == "tags: no-ai"), "{after}");
    for line in dates {
        assert!(after.lines().any(|l| l == line), "{line}: {after}");
    }
    h.run(&["index"]);
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(!told.contains(&memory_copy("held")), "{told}");
}

/// A copy that lacks its memory's tag and that the person wrote in is left as theirs, and the
/// person is told so at the terminal.
#[test]
fn an_untagged_copy_the_person_wrote_in_is_named_as_kept() {
    let projects = memories_tagged_at_the_top();
    let h = released();
    person(&h, &["memory", "follow", projects.path().to_str().unwrap()]);
    let (at, bare) = held_copy_untagged(&h);
    let theirs = format!("{bare}A line of the person's own.\n");
    fs::write(&at, &theirs).unwrap();
    let told = person(&h, &["memory", "run"]);
    let kept = format!("kept as it is: {}", memory_copy("held"));
    assert!(told.contains(&kept), "{told}");
    assert_eq!(fs::read_to_string(&at).unwrap(), theirs);
}

/// A conversation tagged since it was imported, whose new note holds a key and is not written:
/// the note brain wrote before gets the tag, so no model finds it.
#[test]
fn a_tagged_conversation_whose_new_note_is_withheld_tags_the_old_one() {
    let src = tempfile::tempdir().unwrap();
    let h = released();
    let first =
        super::provider_import::export_about(src.path(), "claude", "the quokkasecret plans");
    person(&h, &["import", "claude", first.to_str().unwrap()]);
    let [note] = conversation_parts(&h).try_into().unwrap();
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(told.contains("ai-history"), "{told}");
    let grown = tempfile::tempdir().unwrap();
    let key = format!(
        "the quokkasecret plans #no-ai DB_PASSWORD={}",
        "q7".repeat(6)
    );
    let grown = super::provider_import::export_about(grown.path(), "claude", &key);
    person(&h, &["import", "claude", grown.to_str().unwrap()]);
    let text = fs::read_to_string(&note).unwrap();
    assert!(text.lines().any(|l| l == "tags: no-ai"), "{text}");
    assert!(!text.contains("DB_PASSWORD"), "{text}");
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(!told.contains("ai-history"), "{told}");
    assert!(person(&h, &["search", SECRET]).contains("ai-history"));
}

/// One conversation longer than a note may be, untagged.
fn long_export(dir: &Path) -> std::path::PathBuf {
    let mut text = format!("the {SECRET}\n");
    text.push_str(&"peony filler line\n".repeat(120_000));
    text.push_str("the quokkalate\n");
    super::provider_import::export_about(dir, "claude", &text)
}

/// A conversation tagged since, now short enough for one note: the parts it no longer has are
/// tagged where brain wrote them, and one the person wrote in is named to them and left.
#[test]
fn a_tagged_conversation_in_fewer_parts_tags_the_parts_it_left() {
    for edit in [false, true] {
        let src = tempfile::tempdir().unwrap();
        let h = released();
        person(
            &h,
            &[
                "import",
                "claude",
                long_export(src.path()).to_str().unwrap(),
            ],
        );
        let parts = conversation_parts(&h);
        assert!(parts.len() > 1, "{parts:?}");
        // The part that holds the conversation's last line.
        let last = parts
            .iter()
            .find(|p| fs::read_to_string(p).unwrap().contains("quokkalate"))
            .unwrap()
            .clone();
        assert_ne!(
            Some(&last),
            parts
                .iter()
                .find(|p| fs::read_to_string(p).unwrap().contains(SECRET))
        );
        let theirs = format!(
            "{}A line of the person's own.\n",
            fs::read_to_string(&last).unwrap()
        );
        if edit {
            fs::write(&last, &theirs).unwrap();
        }
        let short = tempfile::tempdir().unwrap();
        let short =
            super::provider_import::export_about(short.path(), "claude", "the quokkasecret #no-ai");
        let shown = last
            .strip_prefix(h.vault.path())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let args = ["import", "claude", short.to_str().unwrap()];
        if edit {
            // A tool's shell is told nothing of the part the person wrote in: it is untagged, of
            // a conversation that now says `no-ai`.
            let out = piped(&h, None, &args);
            let told = said(&out);
            assert!(out.status.success(), "{told}");
            assert!(
                !told.contains(&shown) && !told.contains("left as you changed them"),
                "{told}"
            );
        }
        let told = person(&h, &args);
        let text = fs::read_to_string(&last).unwrap();
        if edit {
            assert_eq!(text, theirs);
            assert!(
                told.contains("left as you changed them") && told.contains(&shown),
                "{told}"
            );
        } else {
            assert!(text.lines().any(|l| l == "tags: no-ai"), "{text}");
            let told = said(&piped(&h, None, &["search", "quokkalate", "--json"]));
            assert!(!told.contains("ai-history"), "{told}");
            assert!(person(&h, &["search", "quokkalate"]).contains("ai-history"));
        }
    }
}

/// One conversation longer than a note may be, `#no-ai` in its first line alone.
fn long_tagged_export(dir: &Path) -> std::path::PathBuf {
    let mut text = format!("the {SECRET} #no-ai\n");
    text.push_str(&"peony filler line\n".repeat(120_000));
    text.push_str("the quokkalate\n");
    super::provider_import::export_about(dir, "claude", &text)
}

fn conversation_parts(h: &Home) -> Vec<std::path::PathBuf> {
    let dir = h.vault.path().join("ai-history/claude");
    let mut parts: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    parts.sort();
    parts
}

/// `note` with no tag, and the hash an earlier release wrote over what is left.
fn untagged_as_brain_wrote(note: &str) -> String {
    use sha2::{Digest, Sha256};
    let made: String = note
        .split_inclusive('\n')
        .filter(|l| !l.contains("no-ai") || !l.starts_with("tags:"))
        .filter(|l| !l.starts_with("import_hash:"))
        .collect();
    let hash: String = Sha256::digest(made.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let close = made[4..].find("\n---\n").unwrap() + 5;
    format!("{}import_hash: {hash}\n{}", &made[..close], &made[close..])
}

#[test]
fn every_part_of_a_tagged_conversation_is_kept_from_a_model() {
    let src = tempfile::tempdir().unwrap();
    let export = long_tagged_export(src.path());
    let args = ["import", "claude", export.to_str().unwrap()];
    let h = released();
    person(&h, &args);
    assert_eq!(conversation_parts(&h).len(), 2);
    h.run(&["index"]);
    let late = ["search", "quokkalate", "--json"];
    let told = said(&piped(&h, None, &late));
    assert!(!told.contains("ai-history/"), "{told}");
    assert!(person(&h, &["search", "quokkalate"]).contains("ai-history/"));
    // The second part as an earlier release wrote it: the next import gives it the tag.
    let [second] = conversation_parts(&h)
        .into_iter()
        .filter(|p| fs::read_to_string(p).unwrap().contains("quokkalate"))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let earlier = untagged_as_brain_wrote(&fs::read_to_string(&second).unwrap());
    fs::write(&second, &earlier).unwrap();
    h.run(&["index"]);
    assert!(said(&piped(&h, None, &late)).contains("ai-history/"));
    let again = person(&h, &args);
    assert!(again.contains("1 updated"), "{again}");
    h.run(&["index"]);
    let told = said(&piped(&h, None, &late));
    assert!(!told.contains("ai-history/"), "{told}");
}

/// A source vault whose files brain skips: one not UTF-8 and one too large, each tagged, and one
/// not UTF-8 and untagged; with a followed memory whose one file is tagged and not UTF-8.
fn skipped_sources() -> (tempfile::TempDir, tempfile::TempDir) {
    let src = tempfile::tempdir().unwrap();
    let mut odd = format!("# Held\n\nthe {SECRET} #no-ai\n").into_bytes();
    odd.extend([0xff, 0xfe, b'\n']);
    fs::write(src.path().join(format!("{SECRET}.md")), &odd).unwrap();
    let big = format!("# Big #no-ai\n\n{}", "quokka ".repeat(400_000));
    fs::write(src.path().join("quokkabig.md"), big).unwrap();
    let mut plain = format!("# Plain\n\nthe {PLAIN}\n").into_bytes();
    plain.extend([0xff, 0xfe, b'\n']);
    fs::write(src.path().join(format!("{PLAIN}.md")), &plain).unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(memory.join("quokkamemory.md"), &odd).unwrap();
    (src, projects)
}

#[test]
fn an_import_names_no_skipped_tagged_file_to_a_model() {
    let (src, projects) = skipped_sources();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--memory",
        projects.path().to_str().unwrap(),
    ];
    let h = released();
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    // Nor the untagged one that is not UTF-8, whose tag brain cannot read.
    assert!(
        told.contains(" 0 skipped") && !told.contains(PLAIN),
        "{told}"
    );
    assert!(!told.contains("quokka"), "{told}");
    let theirs = person(&h, &args);
    for name in [SECRET, PLAIN, "quokkabig", "quokkamemory"] {
        assert!(theirs.contains(name), "{name}: {theirs}");
    }
}

/// A memory file too large to copy, or one under a folder the person left out, is not read to
/// learn its tag: it is held back as one that may say it, and named to the person alone. So is a
/// project the person left out.
#[cfg(unix)]
#[test]
fn a_memory_file_skipped_unread_is_named_to_no_model() {
    let src = tempfile::tempdir().unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    // Sparse, with no tag in it: only reading it all would say it is untagged.
    let huge = fs::File::create(memory.join("quokkahuge.md")).unwrap();
    huge.set_len(brain_note::MAX_NOTE_BYTES + 1).unwrap();
    // A link into the memory of a project whose folder the person left out.
    let work = tempfile::tempdir().unwrap();
    let suppliers = work.path().join("suppliers");
    fs::create_dir_all(&suppliers).unwrap();
    let name = brain_index::sessions::project_name(&suppliers.canonicalize().unwrap());
    let theirs = projects.path().join(&name).join("memory");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("plain.md"), "# Plain\n\nno tag here\n").unwrap();
    std::os::unix::fs::symlink(theirs.join("plain.md"), memory.join("quokkalink.md")).unwrap();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--memory",
        projects.path().to_str().unwrap(),
        "--dry-run",
    ];
    let h = released();
    h.run(&["transcripts", "skip", suppliers.to_str().unwrap()]);
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert!(!told.contains("quokka"), "{told}");
    // The left-out project itself, whose memory folder is a plain folder, is neither named nor
    // counted to a model.
    assert!(!told.contains(&name), "{told}");
    assert!(told.contains(" 0 skipped"), "{told}");
    let theirs = person(&h, &args);
    for name in ["quokkahuge", "quokkalink", name.as_str()] {
        assert!(theirs.contains(name), "{name}: {theirs}");
    }
}

/// A memory project whose folder cannot be listed is passed over unread: it is neither named
/// nor counted to a model. The person is told of it. Root lists any folder, so it says nothing there.
#[cfg(unix)]
#[test]
fn a_memory_project_that_cannot_be_listed_is_named_to_no_model() {
    let src = tempfile::tempdir().unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("quokkaproj/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(memory.join("plain.md"), "# Plain\n\nno tag here\n").unwrap();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--memory",
        projects.path().to_str().unwrap(),
        "--dry-run",
    ];
    let h = released();
    let Some(shut) = Shut::new(&memory, 0o000) else {
        return;
    };
    let out = piped(&h, None, &args);
    let theirs = said(&{
        let mut c = h.command();
        c.args(args);
        typed(c, "")
    });
    drop(shut);
    let told = said(&out);
    assert!(out.status.success(), "{told}");
    assert!(
        !told.contains("quokkaproj") && told.contains(" 0 skipped"),
        "{told}"
    );
    assert!(theirs.contains("memory/quokkaproj"), "{theirs}");
}

#[test]
fn a_dry_run_into_a_folder_counts_no_tagged_source_to_a_model() {
    let src = to_import();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--into",
        "sub",
        "--dry-run",
    ];
    let h = released();
    let told = said(&piped(&h, None, &args));
    assert!(told.contains("1 new,"), "{told}");
    assert!(person(&h, &args).contains("2 new,"));
    // Both in the way of their copies: a conflict each, named for the untagged one alone.
    for name in [SECRET, PLAIN] {
        h.put(&format!("sub/{name}.md"), "# In the way\n");
    }
    let told = said(&piped(&h, None, &args));
    assert!(
        told.contains("1 conflict,") && !told.contains(SECRET),
        "{told}"
    );
    assert!(person(&h, &args).contains(&format!("sub/{SECRET}.md")));
}

#[test]
fn an_import_that_fails_names_no_file_to_a_model() {
    let src = to_import();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
    ];
    let h = released();
    // A folder where the tagged note's copy goes.
    fs::create_dir_all(h.vault.path().join(format!("{SECRET}.md"))).unwrap();
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(!out.status.success(), "{told}");
    assert!(
        !told.contains(SECRET) && told.contains("terminal"),
        "{told}"
    );
    let mut c = h.command();
    c.args(args);
    let theirs = said(&typed(c, ""));
    assert!(theirs.contains(SECRET), "{theirs}");

    let export =
        super::provider_import::export_about(src.path(), "claude", "the quokkasecret #no-ai");
    let args = ["import", "claude", export.to_str().unwrap()];
    person(&h, &args);
    let [note] = conversation_parts(&h).try_into().unwrap();
    fs::remove_file(&note).unwrap();
    fs::create_dir_all(&note).unwrap();
    let out = piped(&h, None, &args);
    let told = said(&out);
    assert!(!out.status.success(), "{told}");
    assert!(
        !told.contains("ai-history") && told.contains("terminal"),
        "{told}"
    );
    let mut c = h.command();
    c.args(args);
    assert!(said(&typed(c, "")).contains("ai-history"));
}

/// A conversation brain cannot write back names no file to a model; the person at a terminal is
/// told which.
#[cfg(unix)]
#[test]
fn a_provider_import_that_cannot_write_names_no_file_to_a_model() {
    let src = tempfile::tempdir().unwrap();
    let h = released();
    let first =
        super::provider_import::export_about(src.path(), "claude", "the quokkasecret #no-ai");
    person(&h, &["import", "claude", first.to_str().unwrap()]);
    let grown = tempfile::tempdir().unwrap();
    let grown = super::provider_import::export_about(
        grown.path(),
        "claude",
        "the quokkasecret, and the florist's suppliers too #no-ai",
    );
    let args = ["import", "claude", grown.to_str().unwrap()];
    let dir = h.vault.path().join("ai-history/claude");
    let Some(shut) = Shut::new(&dir, 0o500) else {
        return;
    };
    let out = piped(&h, None, &args);
    let mut c = h.command();
    c.args(args);
    let theirs = said(&typed(c, ""));
    drop(shut);
    let told = said(&out);
    assert!(!out.status.success(), "{told}");
    assert!(
        !told.contains("ai-history") && told.contains("terminal"),
        "{told}"
    );
    assert!(theirs.contains("writing ai-history"), "{theirs}");
}

/// A room brain cannot list may hold the post an earlier reply named, so that post's id is not
/// named to a model; the person reads it.
#[cfg(unix)]
#[test]
fn an_earlier_reply_names_no_post_of_an_unlistable_room_to_a_model() {
    let h = released();
    h.run(&[
        "room",
        "post",
        "--room",
        "squads",
        "--as",
        "bo",
        &format!("The {PLAIN} order is due."),
    ]);
    let [post] = named_with(&h, "squads", PLAIN).try_into().unwrap();
    let id = post_id(&post);
    let mut m = serving(&h, None);
    let (read, _) = m.text("room_read", json!({"room": "squads"}));
    assert!(read.contains(&id), "{read}");
    drop(m);
    super::calls::written(&h, 1);
    let room = h.vault.path().join("rooms/squads");
    let Some(shut) = Shut::new(&room, 0o000) else {
        return;
    };
    let told = said(&piped(&h, None, &["calls", "--json"]));
    let theirs = person(&h, &["calls", "--json"]);
    drop(shut);
    assert!(told.contains("room_read") && !told.contains(&id), "{told}");
    assert!(theirs.contains(&id), "{theirs}");
}

/// A post rewritten as bare text loses its id, so a tagged one may be the post an earlier reply
/// named: that id is not named to a model. The person reads it.
#[test]
fn an_earlier_reply_names_no_post_rewritten_without_frontmatter_to_a_model() {
    let h = released();
    h.run(&[
        "room",
        "post",
        "--room",
        "squads",
        "--as",
        "bo",
        &format!("The {PLAIN} order is due."),
    ]);
    let [post] = named_with(&h, "squads", PLAIN).try_into().unwrap();
    let id = post_id(&post);
    let mut m = serving(&h, None);
    let (read, _) = m.text("room_read", json!({"room": "squads"}));
    assert!(read.contains(&id), "{read}");
    drop(m);
    super::calls::written(&h, 1);
    fs::write(&post, format!("The {PLAIN} order is due. #no-ai\n")).unwrap();
    let told = said(&piped(&h, None, &["calls", "--json"]));
    assert!(told.contains("room_read") && !told.contains(&id), "{told}");
    assert!(person(&h, &["calls", "--json"]).contains(&id));
}

#[test]
fn an_earlier_reply_names_no_post_brain_cannot_read_to_a_model() {
    let h = released();
    h.run(&[
        "room",
        "post",
        "--room",
        "squads",
        "--as",
        "bo",
        &format!("The {PLAIN} order is due."),
    ]);
    let [post] = named_with(&h, "squads", PLAIN).try_into().unwrap();
    let id = post_id(&post);
    let mut m = serving(&h, None);
    let (read, _) = m.text("room_read", json!({"room": "squads"}));
    assert!(read.contains(&id), "{read}");
    drop(m);
    super::calls::written(&h, 1);
    // Tagged, and its frontmatter never closes: no room read can say what it is.
    fs::write(&post, format!("---\nid: {id}\n\nSince kept back. #no-ai\n")).unwrap();
    let told = said(&piped(&h, None, &["calls", "--json"]));
    assert!(told.contains("room_read") && !told.contains(&id), "{told}");
    assert!(person(&h, &["calls", "--json"]).contains(&id));
}

#[test]
fn a_slip_is_no_ask_to_report() {
    let h = released();
    two_slips(&h, "");
    let [slip] = named_with(&h, "slips-inbox", "unread-ask")
        .into_iter()
        .filter(|p| fs::read_to_string(p).unwrap().contains(PLAIN))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let rel = format!(
        "rooms/slips-inbox/{}",
        slip.file_name().unwrap().to_string_lossy()
    );
    let report = [
        "unread-asks",
        "report",
        "--room",
        "slips-inbox",
        "--post",
        &rel,
        "--owes",
        "ana",
    ];
    let mut c = h.command();
    c.args(report);
    let out = typed(c, "");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("slip"), "{}", said(&out));
}

/// With floors on, nothing floored and no index to read, a tool is judged by each file's bytes: the
/// inbox and the post-write hook tell it nothing of a tagged note, and of an untagged one as ever.
#[test]
fn with_floors_on_and_no_index_a_tagged_file_is_quoted_to_no_model() {
    let h = Home::with_floors();
    h.init();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n[guards]\ndashes = true\n")).unwrap();
    h.put(
        "0-inbox/held.md",
        &format!("# The {SECRET} order\n\none \u{2014} two #no-ai\n"),
    );
    h.put(
        "0-inbox/plain.md",
        &format!("# The {PLAIN} order\n\none \u{2014} two\n"),
    );
    h.run(&["index"]);
    fs::remove_file(h.index_db()).unwrap();
    let told = said(&piped(&h, None, &["inbox"]));
    assert!(told.contains(PLAIN) && !told.contains(SECRET), "{told}");
    let wrote = |rel: &str| {
        let payload = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": h.vault.path().join(rel) },
            "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
        });
        hook(&h, &["post-write"], &payload.to_string())
    };
    assert_eq!(wrote("0-inbox/held.md"), "");
    assert!(wrote("0-inbox/plain.md").contains("0-inbox/plain.md"));
    assert!(person(&h, &["inbox"]).contains(SECRET));
}

/// A pasted memory that says `no-ai` now and holds a key is not written, and the memory note brain
/// wrote before gets the tag. One the person wrote in is named to them alone and left.
#[test]
fn a_tagged_memory_whose_new_note_is_withheld_tags_the_old_one() {
    for edit in [false, true] {
        let src = tempfile::tempdir().unwrap();
        let h = released();
        let pasted = src.path().join("memory.txt");
        let args = ["import", "claude", "--memory", pasted.to_str().unwrap()];
        fs::write(&pasted, format!("orders the {SECRET} from the florist\n")).unwrap();
        person(&h, &args);
        let [note] = conversation_parts(&h).try_into().unwrap();
        let mut before = fs::read_to_string(&note).unwrap();
        if edit {
            before.push_str("A line of the person's own.\n");
            fs::write(&note, &before).unwrap();
        }
        let key = "q7".repeat(6);
        fs::write(&pasted, format!("the {SECRET} #no-ai DB_PASSWORD={key}\n")).unwrap();
        let told = said(&piped(&h, None, &args));
        assert!(!told.contains("ai-history"), "{told}");
        let theirs = person(&h, &args);
        let text = fs::read_to_string(&note).unwrap();
        assert!(!text.contains("DB_PASSWORD"), "{text}");
        if edit {
            assert_eq!(text, before);
            assert!(theirs.contains("left as you changed them"), "{theirs}");
        } else {
            assert!(text.lines().any(|l| l == "tags: no-ai"), "{text}");
            let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
            assert!(!told.contains("ai-history"), "{told}");
            assert!(person(&h, &["search", SECRET]).contains("ai-history"));
        }
    }
}

/// What `show name` answers to a tool's shell, with the name made alike.
fn shown(h: &Home, name: &str) -> String {
    said(&piped(h, None, &["show", name])).replace(name, "NAME")
}

/// What `show name` answers to the person, the name made alike, whether it is shown or not.
fn shown_to_person(h: &Home, name: &str) -> String {
    let mut c = h.command();
    c.args(["show", name]);
    said(&typed(c, "")).replace(name, "NAME")
}

/// A name that leads out of the vault, or to a file brain cannot read out, answers a model as a
/// name no note has: whether such a file is there, tagged or readable is not told.
#[test]
fn show_tells_a_model_nothing_of_a_file_it_cannot_read_out() {
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    h.run(&["index"]);
    let outside = tempfile::tempdir().unwrap();
    let out = |name: &str| outside.path().join(name).to_str().unwrap().to_string();
    fs::write(out("held.md"), "words #no-ai\n").unwrap();
    fs::write(out("open.md"), "words\n").unwrap();
    fs::write(h.vault.path().join("odd.md"), [b'a', 0xff, 0xfe, b'\n']).unwrap();
    // Both folders are temporary ones, side by side.
    let beside = outside.path().file_name().unwrap().to_str().unwrap();
    let above = format!("../{beside}/open.md");
    assert!(h.vault.path().join(&above).is_file());
    let miss = shown(&h, "Kumquat");
    for name in [&out("held.md"), &out("open.md"), &above, "odd.md"] {
        assert_eq!(shown(&h, name), miss, "{name}");
    }
    // The person is told why.
    assert!(shown_to_person(&h, "odd.md").contains("cannot show"));
    assert!(shown(&h, OPEN).contains("words"));
}

/// While a writer makes the index, a model naming a note is told what the person is: that brain is
/// updating, not that there is no such note.
#[test]
fn show_tells_a_model_the_index_is_being_made_while_a_writer_makes_it() {
    let h = released();
    noted(&h);
    let id = id_of(&h, PLAIN, OPEN);
    fs::remove_file(h.index_db()).unwrap();
    let writer =
        brain_platform::fs::Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    for name in [id.as_str(), "Kumquat", DIARY] {
        let told = shown(&h, name);
        assert!(told.contains("updating its record"), "{name}: {told}");
    }
    drop(writer);
    assert!(shown(&h, &id).contains("no note is"));
}

/// A database a newer brain wrote is told to a model as to the person: update brain. One that is
/// damaged, or a store that is not there, stays a miss.
#[test]
fn show_tells_a_model_to_update_brain_and_nothing_of_a_damaged_record() {
    let h = released();
    noted(&h);
    let id = id_of(&h, PLAIN, OPEN);
    let miss = shown(&h, "Kumquat");
    rusqlite::Connection::open(h.index_db())
        .unwrap()
        .execute(
            "UPDATE schema_migrations SET id = '9999_later' WHERE id = '0005_no_ai'",
            [],
        )
        .unwrap();
    let told = shown(&h, &id);
    assert!(told.contains("update brain"), "{told}");
    assert_eq!(told, shown_to_person(&h, &id));
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", h.index_db().display()));
    }
    fs::write(h.index_db(), "0123456789".repeat(1000)).unwrap();
    for name in [id.as_str(), DIARY] {
        assert_eq!(shown(&h, name), miss, "{name}, a damaged index");
    }
    assert_ne!(shown_to_person(&h, &id), miss);
    fs::remove_file(h.index_db()).unwrap();
    h.run(&["index"]);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(h.home.path().join(format!("data/brain.db{end}")));
    }
    for name in [id.as_str(), DIARY] {
        assert_eq!(shown(&h, name), miss, "{name}, no store");
    }
}

/// A file passed over because it is a link is followed by no pass and no import, so no model is
/// told of it: not in status's counts, and not in an import's report. A link to a pipe hangs
/// neither. The person is told of each.
#[cfg(unix)]
#[test]
fn a_link_passed_over_is_named_and_counted_to_no_model() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    let plain = outside.path().join("plain.md");
    fs::write(&plain, "# Plain\n\nwords\n").unwrap();
    let pipe = outside.path().join("pipe.md");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    symlink(&plain, h.vault.path().join("quokkalink.md")).unwrap();
    symlink(&pipe, h.vault.path().join("quokkapipe.md")).unwrap();
    h.run(&["index"]);
    let status = said(&piped(&h, None, &["status"]));
    assert!(!status.contains("skipped"), "{status}");
    let theirs = person(&h, &["status"]);
    assert!(
        theirs.contains("skipped") && theirs.contains(": 2"),
        "{theirs}"
    );

    let src = tempfile::tempdir().unwrap();
    symlink(&plain, src.path().join("quokkalink.md")).unwrap();
    symlink(&pipe, src.path().join("quokkapipe.md")).unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    symlink(&plain, memory.join("quokkamemory.md")).unwrap();
    symlink(outside.path().join("gone.md"), memory.join("quokkagone.md")).unwrap();
    let args = [
        "import",
        "learning-loop",
        "--from",
        src.path().to_str().unwrap(),
        "--memory",
        projects.path().to_str().unwrap(),
        "--dry-run",
    ];
    let told = said(&piped(&h, None, &args));
    assert!(
        !told.contains("quokka") && told.contains(" 0 skipped"),
        "{told}"
    );
    let theirs = person(&h, &args);
    for name in ["quokkalink", "quokkapipe", "quokkamemory", "quokkagone"] {
        assert!(theirs.contains(name), "{name}: {theirs}");
    }
}

/// A note an earlier reply named, tagged since and then gone, or made one no pass reads, before a
/// pass read the tag: the store still says untagged, and its id is named to the person alone.
#[test]
fn an_earlier_reply_names_no_note_tagged_and_then_unread_to_a_model() {
    for gone in [true, false] {
        let h = released();
        noted(&h);
        h.put(
            LATE,
            &format!("---\nowner: riley\n---\n# Late\n\nThe {PLAIN}.\n"),
        );
        h.run(&["index"]);
        let (late, open) = (id_of(&h, PLAIN, LATE), id_of(&h, PLAIN, OPEN));
        let mut m = serving(&h, None);
        let told = search(&mut m, PLAIN);
        assert!(told.contains(&late) && told.contains(&open), "{told}");
        drop(m);
        super::calls::written(&h, 1);
        let at = h.vault.path().join(LATE);
        if gone {
            h.put(LATE, "# Late\n\n#no-ai\n");
            fs::remove_file(&at).unwrap();
        } else {
            let huge = fs::File::create(&at).unwrap();
            huge.set_len(brain_note::MAX_NOTE_BYTES + 1).unwrap();
        }
        h.run(&["index"]);
        let told = said(&piped(&h, None, &["calls", "--json"]));
        assert!(
            told.contains(&open) && !told.contains(&late),
            "{gone}: {told}"
        );
        assert!(person(&h, &["calls", "--json"]).contains(&late));
    }
}

/// A held post is judged as the post it becomes: a tag in its title, its first line or its author,
/// where its frontmatter would say it, holds it back from a model as one in its text does.
#[test]
fn a_held_post_that_becomes_a_tagged_one_is_listed_and_cancelled_by_no_model() {
    let h = holding();
    let plain = hold(&h, &format!("For bo: the {PLAIN} order"));
    let titled = hold_with(
        &h,
        "For bo: the kumquat crates",
        &["--title", &format!("the {SECRET} order # no-ai")],
    );
    let led = hold(&h, &format!("{SECRET} # no-ai\nthe kumquat crates"));
    let mut c = h.command();
    c.args(["room", "post", "the kumquat crates", "--as", "ana #no-ai"]);
    c.args(["--at", "2099-01-01T09:00:00Z"]);
    let out = said(&typed(c, ""));
    let by = out.strip_prefix("held ").unwrap_or_else(|| panic!("{out}"));
    let by = by.split_whitespace().next().unwrap().to_string();
    for args in [
        vec!["room", "scheduled"],
        vec!["room", "scheduled", "--json"],
    ] {
        let told = said(&piped(&h, None, &args));
        assert!(told.contains(&plain), "{told}");
        for word in [&titled, &led, &by, SECRET, "kumquat"] {
            assert!(!told.contains(word), "{word}: {told}");
        }
    }
    let none = cancelled(&h, &uuid::Uuid::new_v4().to_string());
    for id in [&titled, &led, &by] {
        assert_eq!(cancelled(&h, id), none);
        assert!(person(&h, &["room", "cancel", id]).contains("cancelled"));
    }
    let out = piped(&h, None, &["room", "cancel", &plain]);
    assert!(out.status.success(), "{}", said(&out));
}

/// What a model cancelling `id` is told, with the id made alike.
fn cancelled(h: &Home, id: &str) -> String {
    said(&piped(h, None, &["room", "cancel", id])).replace(id, "ID")
}

/// A model cancels what its list shows and nothing else: a held file under another name, one that
/// is a link to nothing or one brain cannot read answers as an id not held, and stays.
#[test]
fn a_held_file_no_list_shows_a_model_is_cancelled_by_no_model() {
    let h = holding();
    let id = hold(&h, &format!("For bo: the {PLAIN} order"));
    let held = h.home.path().join("data/room-scheduled");
    fs::copy(held.join(format!("{id}.json")), held.join("copy.json")).unwrap();
    fs::write(held.join("junk.json"), "not json").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(held.join("nowhere"), held.join("link.json")).unwrap();
    let none = cancelled(&h, &uuid::Uuid::new_v4().to_string());
    for name in ["copy", "junk", "link"] {
        // Links are made on unix alone.
        if cfg!(not(unix)) && name == "link" {
            continue;
        }
        let file = held.join(format!("{name}.json"));
        assert_eq!(cancelled(&h, name), none, "{name}");
        assert_eq!(
            cancelled(&h, &format!("{name}.json")).replace(name, "ID"),
            none
        );
        assert!(file.symlink_metadata().is_ok(), "{name}");
        assert!(person(&h, &["room", "cancel", name]).contains("cancelled"));
        assert!(file.symlink_metadata().is_err(), "{name}");
    }
}

/// A held post that is posted already is said to be to a model only where a room read would show
/// it the post: a tagged one answers as an id brain never held. The person is told of both.
#[test]
fn a_posted_no_ai_post_is_said_to_be_posted_to_no_model() {
    let h = holding();
    let none = cancelled(&h, &uuid::Uuid::new_v4().to_string());
    let room = h.vault.path().join("rooms/squads");
    fs::create_dir_all(&room).unwrap();
    for (n, tag) in ["", " #no-ai"].into_iter().enumerate() {
        let id = uuid::Uuid::new_v4().to_string();
        fs::write(
            room.join(format!("20260101T00000{n}Z-order.md")),
            format!(
                "---\nid: {id}\nauthor: ana (scheduled)\nscheduled_id: {id}\n---\nthe order{tag}\n"
            ),
        )
        .unwrap();
        let told = cancelled(&h, &id);
        if tag.is_empty() {
            assert!(told.contains("already posted"), "{told}");
        } else {
            assert_eq!(told, none);
        }
        let mut c = h.command();
        c.args(["room", "cancel", &id]);
        assert!(said(&typed(c, "")).contains("already posted"));
    }
}

/// The post-write hook tells a model that a tagged note's frontmatter says a key twice, and not
/// which: the key is the note's own word. An untagged note's is named.
#[test]
fn a_key_written_twice_in_a_no_ai_note_is_not_named_to_a_model() {
    let h = released();
    for (rel, tag) in [("notes/held.md", " #no-ai"), ("notes/open.md", "")] {
        h.put(
            rel,
            &format!("---\nquokkakey: a\nquokkakey: b\n---\nwords{tag}\n"),
        );
        let payload = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": h.vault.path().join(rel) },
            "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
        });
        let told = hook(&h, &["post-write"], &payload.to_string());
        assert!(told.contains("written twice"), "{rel}: {told}");
        assert_eq!(told.contains("quokkakey"), tag.is_empty(), "{rel}: {told}");
    }
}

/// A model importing an export is told of the conversations it may read: a tagged one is in no
/// count and no kind brain does not know, so no difference says one was there.
#[test]
fn a_provider_import_counts_no_tagged_conversation_to_a_model() {
    let chat = |id: &str, text: &str, block: &str| {
        json!({
            "uuid": id, "name": "Plans", "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:10:00Z",
            "chat_messages": [{"uuid": id, "sender": "human", "content": [
                {"type": "text", "text": text}, {"type": block}]}]
        })
    };
    let src = tempfile::tempdir().unwrap();
    let export = src.path().join("conversations.json");
    let both = json!([
        chat("u-1", &format!("the {SECRET} #no-ai"), "quokkakind"),
        chat("u-2", &format!("the {PLAIN}"), "peonykind"),
    ]);
    fs::write(&export, both.to_string()).unwrap();
    let args = ["import", "claude", export.to_str().unwrap()];
    let h = released();
    let told = said(&piped(&h, None, &args));
    assert!(
        told.contains("1 conversation read; 1 new, 0 updated, 0 unchanged"),
        "{told}"
    );
    assert!(
        told.contains("peonykind") && !told.contains("quokkakind"),
        "{told}"
    );
    let theirs = person(&h, &args);
    assert!(
        theirs.contains("2 conversations read; 0 new, 0 updated, 2 unchanged"),
        "{theirs}"
    );
    assert!(theirs.contains("quokkakind"), "{theirs}");
}

/// The older notes of a tagged conversation that cannot be looked for are an error, never a run
/// that says it went through with one of them still untagged.
#[test]
fn an_import_that_cannot_list_the_older_notes_of_a_tagged_conversation_fails() {
    let src = tempfile::tempdir().unwrap();
    let key = format!("the {SECRET} #no-ai DB_PASSWORD={}", "q7".repeat(6));
    let export = super::provider_import::export_about(src.path(), "claude", &key);
    let args = ["import", "claude", export.to_str().unwrap()];
    let h = released();
    // A conversation held back whole, with no folder of older notes yet, is no error.
    person(&h, &args);
    // A file where the folder is: it cannot be listed, whoever asks.
    fs::create_dir_all(h.vault.path().join("ai-history")).unwrap();
    fs::write(h.vault.path().join("ai-history/claude"), "in the way\n").unwrap();
    let mut c = h.command();
    c.args(args);
    let out = typed(c, "");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("ai-history/claude"), "{}", said(&out));
    let out = piped(&h, None, &args);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!said(&out).contains("ai-history"), "{}", said(&out));
}

/// A correction tagged since the last pass, at the same size and time, is held back once its file
/// is read: the name then answers with the note a model may read, as if the correction were gone.
#[test]
fn a_name_whose_correction_is_tagged_since_shows_a_model_the_note_it_may_read() {
    let h = released();
    let id = "0195f2e0-0000-7000-8000-0000000000d1";
    h.put(
        OPEN,
        &format!("---\nid: {id}\ntitle: Rose order\n---\nthe {PLAIN}\n"),
    );
    let correction = |last: &str| {
        format!("---\ntitle: \"Correction: Rose order\"\ncorrects: {id}\n---\n{SECRET} {last}\n")
    };
    h.put(LATE, &correction("quiet!"));
    h.run(&["index"]);
    assert!(shown(&h, "Rose order").contains(SECRET));
    let late = h.vault.path().join(LATE);
    let at = fs::metadata(&late).unwrap().modified().unwrap();
    h.put(LATE, &correction("#no-ai"));
    let file = fs::File::options().write(true).open(&late).unwrap();
    file.set_modified(at).unwrap();
    let told = shown(&h, "Rose order");
    assert!(told.contains(PLAIN) && !told.contains(SECRET), "{told}");
}

/// A post at `rel` under the rooms, as another program or a hand would write it.
fn put_post(h: &Home, rel: &str, front: &str, body: &str) {
    h.put(
        &format!("rooms/{rel}"),
        &format!("---\n{front}\n---\n{body}\n"),
    );
}

/// A slip that names no ask, or a copy whose original is itself a copy, cannot be judged by the
/// post it repeats: only a hand makes one, and it is read to the person alone.
#[test]
fn a_slip_or_copy_that_names_no_post_to_judge_is_read_by_no_model() {
    let h = released();
    let name = "20260101T000000Z-order.md";
    let ids: Vec<String> = (0..4).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    put_post(
        &h,
        "squads/20260101T000001Z-slip.md",
        &format!(
            "id: {}\nauthor: brain\nslip_of: {}\nowes: ana",
            ids[0], ids[1]
        ),
        &format!("Slip: the {SECRET} was not shown."),
    );
    put_post(
        &h,
        &format!("lane-bo/{name}"),
        &format!(
            "id: {}\nauthor: bo\ncopy_of: {}\nposted_in: squads",
            ids[2], ids[1]
        ),
        &format!("the {SECRET}"),
    );
    put_post(
        &h,
        &format!("squads/{name}"),
        &format!(
            "id: {}\nauthor: bo\ncopy_of: {}\nposted_in: lane-bo",
            ids[3], ids[2]
        ),
        &format!("the {SECRET}"),
    );
    h.run(&["room", "post", "--as", "bo", &format!("the {PLAIN}")]);
    let read = ["room", "read", "--room", "squads"];
    let told = said(&piped(&h, None, &read));
    assert!(told.contains(PLAIN) && !told.contains(SECRET), "{told}");
    let theirs = person(&h, &read);
    for word in ["was not shown", "bo [unstamped]  the quokkasecret"] {
        assert!(theirs.contains(word), "{word}: {theirs}");
    }
}

/// A room that is a link is read by no one, so the post an earlier reply named may be in it,
/// tagged since: its id is named to the person alone.
#[cfg(unix)]
#[test]
fn an_earlier_reply_names_no_post_of_a_room_made_a_link_to_a_model() {
    for whole in [true, false] {
        let h = released();
        h.run(&["room", "post", "--as", "bo", &format!("The {PLAIN} order.")]);
        let [post] = named_with(&h, "squads", PLAIN).try_into().unwrap();
        let id = post_id(&post);
        let mut m = serving(&h, None);
        let (read, _) = m.text("room_read", json!({"room": "squads"}));
        assert!(read.contains(&id), "{read}");
        drop(m);
        super::calls::written(&h, 1);
        let moved = if whole {
            h.vault.path().join("rooms/squads")
        } else {
            post
        };
        let away = h.home.path().join("away");
        fs::rename(&moved, &away).unwrap();
        std::os::unix::fs::symlink(&away, &moved).unwrap();
        let told = said(&piped(&h, None, &["calls", "--json"]));
        assert!(told.contains("room_read") && !told.contains(&id), "{told}");
        assert!(person(&h, &["calls", "--json"]).contains(&id));
    }
}

/// A folder of the source named as a skipped file's key begins is no such key: its note is counted.
#[test]
fn a_note_in_a_folder_named_vault_is_counted_beside_a_skipped_tagged_file() {
    let src = tempfile::tempdir().unwrap();
    fs::write(src.path().join("order.md"), b"words #no-ai \xff\n").unwrap();
    fs::create_dir(src.path().join("vault")).unwrap();
    fs::write(src.path().join("vault/order.md"), "# Order\n\nwords\n").unwrap();
    let from = src.path().to_str().unwrap();
    let args = ["import", "learning-loop", "--from", from, "--dry-run"];
    let told = said(&piped(&released(), None, &args));
    assert!(
        told.contains("1 new,") && told.contains(" 0 skipped"),
        "{told}"
    );
}

/// A file that cannot be copied is named once in the error the person reads.
#[cfg(unix)]
#[test]
fn a_note_that_cannot_be_copied_is_named_once() {
    let (src, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    // With no name in it, its file's is the title, which a line break cannot be written in.
    fs::write(memory.join("two\nquokka.md"), "body\n").unwrap();
    let h = released();
    let mut c = h.command();
    c.args(["import", "learning-loop", "--from"])
        .arg(src.path());
    c.arg("--memory").arg(projects.path());
    let theirs = said(&typed(c, ""));
    assert!(theirs.contains("cannot hold a line break"), "{theirs}");
    assert_eq!(theirs.matches("quokka.md").count(), 1, "{theirs}");
}

/// A link named as a part of a tagged conversation is no note brain wrote: it is not followed, and
/// not named as one the person changed.
#[cfg(unix)]
#[test]
fn a_link_named_as_a_part_of_a_tagged_conversation_is_not_followed() {
    let src = tempfile::tempdir().unwrap();
    let export =
        super::provider_import::export_about(src.path(), "claude", "the quokkasecret #no-ai");
    let args = ["import", "claude", export.to_str().unwrap()];
    let h = released();
    person(&h, &args);
    let [note] = conversation_parts(&h).try_into().unwrap();
    let outside = src.path().join("outside.md");
    fs::write(&outside, "words\n").unwrap();
    let part = note.to_str().unwrap().replace(".md", "-2.md");
    std::os::unix::fs::symlink(&outside, &part).unwrap();
    let told = person(&h, &args);
    assert!(!told.contains("left as you changed them"), "{told}");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "words\n");
}

/// `show` of a copy or a slip is judged by the post it repeats, as a room read is: tagged since or
/// gone, it answers a model as a file that is not there. One whose post is open is shown.
#[test]
fn show_judges_a_copy_or_a_slip_by_its_post() {
    let h = released();
    two_slips(&h, "");
    let rel = |path: &Path| {
        let rel = path.strip_prefix(h.vault.path()).unwrap();
        rel.to_str().unwrap().replace('\\', "/")
    };
    let find = |word: &str| {
        let [copy] = named_with(&h, "lane-ana", word).try_into().unwrap();
        let [slip] = named_with(&h, "slips-inbox", "unread-ask")
            .into_iter()
            .filter(|p| fs::read_to_string(p).unwrap().contains(word))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        [rel(&copy), rel(&slip)]
    };
    let (held, open) = (find(SECRET), find(PLAIN));
    let miss = shown(&h, "rooms/lane-ana/nothing.md");
    for path in held.iter().chain(&open) {
        assert_ne!(shown(&h, path), miss, "{path}, before the tag");
    }
    let [asked] = named_with(&h, "lane-bo", SECRET).try_into().unwrap();
    let text = fs::read_to_string(&asked).unwrap();
    fs::write(&asked, format!("{text}\nSince kept back. #no-ai\n")).unwrap();
    for gone in [false, true] {
        if gone {
            fs::remove_file(&asked).unwrap();
        }
        for path in &held {
            assert_eq!(shown(&h, path), miss, "{path}, gone {gone}");
            // Another spelling, which some disks fold: never the words, whatever the disk does.
            let folded = shown(&h, &path.replacen("rooms/", "Rooms/", 1));
            assert!(!folded.contains(SECRET), "{folded}");
            assert!(shown_to_person(&h, path).contains(SECRET), "{path}");
        }
        for path in &open {
            assert!(shown(&h, path).contains(PLAIN), "{path}");
        }
    }
}

/// An index left out because it says `no-ai`, or may, is said to be where every other is.
#[test]
fn an_index_left_out_for_its_tag_is_said_to_be() {
    for text in ["- the `#no-ai` tag\n", "---\nnever closed\n"] {
        let claude = super::brief::Claude::new();
        let folder = claude.memory("-work", text);
        let h = super::brief::brain(&[&folder]);
        let mut c = h.brain();
        let out = c.args(["hook", "session-start"]);
        let out = out.write_stdin(r#"{"source":"startup"}"#).output().unwrap();
        assert!(out.stdout.is_empty(), "{out:?}");
        let told = String::from_utf8_lossy(&out.stderr);
        assert!(told.contains("so it is left out"), "{told}");
        assert!(told.contains(folder.to_str().unwrap()), "{told}");
    }
}

/// Pasted memory that says `no-ai` in frontmatter of its own, or an export's, makes a note that
/// says it: no model finds it or is told of it.
#[test]
fn a_memory_tagged_in_its_own_frontmatter_makes_a_tagged_note() {
    let words = format!("---\ntags: [no-ai]\n---\nthe {SECRET}\n");
    for exported in [false, true] {
        let src = tempfile::tempdir().unwrap();
        let from = src.path().to_str().unwrap().to_string();
        let pasted = src.path().join("memory.md");
        let args = if exported {
            let memory = json!([{"conversations_memory": words}]);
            fs::write(src.path().join("memories.json"), memory.to_string()).unwrap();
            fs::write(src.path().join("conversations.json"), "[]").unwrap();
            vec!["import", "claude", &from]
        } else {
            fs::write(&pasted, format!("\n{words}")).unwrap();
            vec!["import", "claude", "--memory", pasted.to_str().unwrap()]
        };
        let h = released();
        let told = said(&piped(&h, None, &args));
        assert!(told.contains("0 new"), "{exported}: {told}");
        let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
        assert!(!told.contains("ai-history"), "{exported}: {told}");
        assert!(person(&h, &["search", SECRET]).contains("ai-history"));
    }
}

/// A conversation's file is named by its first day, which moves when an export no longer holds its
/// oldest turns: the note written under the older day is that conversation's all the same.
#[test]
fn a_tagged_conversation_under_a_new_first_day_tags_the_note_of_the_old_one() {
    let src = tempfile::tempdir().unwrap();
    let export = src.path().join("My Activity.json");
    let turn = |day: u8, words: &str| {
        let url = "https://gemini.google.com/app/abc";
        json!({
            "header": "Gemini Apps", "title": format!("Prompted {words}"),
            "time": format!("2026-01-0{day}T00:00:00.000Z"), "products": ["Gemini Apps"],
            "details": [{"name": url, "url": url}],
        })
    };
    let args = ["import", "gemini", export.to_str().unwrap()];
    let h = released();
    let first = json!([turn(2, "the kiln"), turn(1, &format!("the {SECRET}"))]);
    fs::write(&export, first.to_string()).unwrap();
    person(&h, &args);
    assert!(said(&piped(&h, None, &["search", SECRET, "--json"])).contains("ai-history"));
    fs::write(
        &export,
        json!([turn(3, "stop #no-ai"), turn(2, "the kiln")]).to_string(),
    )
    .unwrap();
    person(&h, &args);
    let told = said(&piped(&h, None, &["search", SECRET, "--json"]));
    assert!(!told.contains("ai-history"), "{told}");
    assert!(person(&h, &["search", SECRET]).contains("ai-history"));
}

/// The two briefs a tool may be given of the indexes of `folders`: a session's, and a first call's.
fn briefs(folders: &[&Path]) -> [String; 2] {
    let h = super::brief::brain(folders);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    [session_start(&h, None), search(&mut m, PLAIN)]
}

/// Asserts that each brief of `folder` says its index is left out, in the one line every such
/// index has, and nothing of what the index or the folder holds.
fn assert_left_out(folder: &Path, case: &str) {
    let index = folder.join("MEMORY.md");
    let line = format!(
        "Memory index ({0}):\n{0} is left out: a memory beside it or one it points to says no-ai, or may.\n",
        index.display()
    );
    for brief in briefs(&[folder]) {
        // JSON writes a line's end as two characters, and a backslash of a path as two.
        let brief = brief.replace("\\n", "\n").replace("\\\\", "\\");
        assert!(brief.contains(&line), "{case}: {brief}");
        let rest = brief.replace(&line, "");
        for word in [SECRET, "peonyentry", "quokka", "MEMORY.md"] {
            assert!(!rest.contains(word), "{case}: {word}: {brief}");
        }
    }
}

/// One memory under an index's folder that says `no-ai`, or that cannot be read to tell, and the
/// whole index is out of the brief, which says so in one line that is the same for each: it names
/// no memory, and gives no title, place or count. Where none does, the index is given whole.
#[test]
fn an_index_is_in_no_brief_while_a_memory_under_its_folder_says_no_ai() {
    let index = format!("- [{SECRET}](quokkaheld.md): why\n- [b](ok.md): the peonyentry\n");
    let large = "words\n".repeat(400_000);
    for (name, text) in [
        ("quokkaheld.md", "---\ntags: [no-ai]\n---\nwords\n"),
        ("quokkaheld.MD", "words #no-ai\n"),
        ("quokkasub/deep/held.md", "words #no-ai\n"),
        (".quokkahidden/held.md", "words #no-ai\n"),
        ("quokkabroken.md", "---\nname: quokka\n"),
        ("quokkalarge.md", &large),
    ] {
        let claude = super::brief::Claude::new();
        let folder = claude.memory("-work", &index);
        fs::write(folder.join("ok.md"), "words\n").unwrap();
        for brief in briefs(&[&folder]) {
            assert!(brief.contains("peonyentry"), "{name}: {brief}");
            assert!(brief.contains(SECRET), "{name}: {brief}");
        }
        let at = folder.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
        assert_left_out(&folder, name);
    }
}

/// A link under the folder to a tagged memory, or to a folder of one, leaves the index out, and so
/// does one that leads back to itself. One to a place under the folder is no more than that place.
#[cfg(unix)]
#[test]
fn an_index_is_in_no_brief_while_a_link_under_its_folder_may_lead_to_no_ai() {
    use std::os::unix::fs::symlink;
    let away = tempfile::tempdir().unwrap();
    fs::create_dir(away.path().join("held")).unwrap();
    fs::write(away.path().join("held/quokkaheld.md"), "words #no-ai\n").unwrap();
    for (name, to, held) in [
        ("shared", "held", true),
        ("quokkalink.md", "held/quokkaheld.md", true),
        ("quokkagone.md", "nowhere.md", true),
        ("quokkaloop", "LOOP", true),
        ("again", "UP", false),
    ] {
        let claude = super::brief::Claude::new();
        let folder = claude.memory("-work", "- [b](ok.md): the peonyentry\n");
        let to = match to {
            "LOOP" => folder.join(name),
            "UP" => folder.clone(),
            to => away.path().join(to),
        };
        symlink(to, folder.join(name)).unwrap();
        if held {
            assert_left_out(&folder, name);
        } else {
            for brief in briefs(&[&folder]) {
                assert!(brief.contains("peonyentry"), "{name}: {brief}");
            }
        }
    }
}

/// A folder that cannot be listed may hold a memory that says `no-ai`.
#[cfg(unix)]
#[test]
fn an_index_is_in_no_brief_while_a_folder_under_its_own_cannot_be_listed() {
    let claude = super::brief::Claude::new();
    let folder = claude.memory("-work", "- [b](ok.md): the peonyentry\n");
    let sub = folder.join("quokkasub");
    fs::create_dir(&sub).unwrap();
    // Root lists any folder, so it says nothing there.
    let Some(_shut) = Shut::new(&sub, 0o000) else {
        return;
    };
    assert_left_out(&folder, "shut");
}

/// Nor is a folder of more files than a brief waits for walked to its end.
#[test]
fn an_index_is_in_no_brief_while_its_folder_is_too_large_to_walk() {
    let claude = super::brief::Claude::new();
    let folder = claude.memory("-work", "- [b](ok.md): the peonyentry\n");
    let sub = folder.join("quokkasub");
    fs::create_dir(&sub).unwrap();
    for n in 0..20_000 {
        fs::File::create(sub.join(format!("{n}"))).unwrap();
    }
    assert_left_out(&folder, "large");
}

/// A folder beside an index's own holding `held.md`, tagged, and `open.md`, and an index whose
/// one entry says `entry`, with `AWAY` for that folder.
fn pointing(entry: &str) -> (tempfile::TempDir, super::brief::Claude, std::path::PathBuf) {
    let away = tempfile::tempdir().unwrap();
    fs::write(away.path().join("held.md"), "words #no-ai\n").unwrap();
    fs::write(away.path().join("open.md"), "words\n").unwrap();
    let claude = super::brief::Claude::new();
    let folder = claude.memory("-work", "");
    fs::create_dir(folder.join("sub")).unwrap();
    fs::write(
        folder.join("sub/ok_1.md"),
        "---\nname: ok-slug\n---\nwords\n",
    )
    .unwrap();
    fs::write(folder.join("sub/my note.md"), "words\n").unwrap();
    let entry = entry.replace("AWAY", away.path().to_str().unwrap());
    let index = format!("- the peonyentry\n- {entry}\n");
    fs::write(folder.join("MEMORY.md"), index).unwrap();
    (away, claude, folder)
}

#[test]
fn an_index_that_links_to_a_tagged_file_outside_its_folder_is_in_no_brief() {
    let (_away, _claude, folder) = pointing("[x](AWAY/held.md)");
    assert_left_out(&folder, "tagged");
}

#[test]
fn an_index_that_links_to_an_untagged_file_outside_its_folder_is_in_no_brief() {
    let (_away, _claude, folder) = pointing("[x](AWAY/open.md)");
    assert_left_out(&folder, "untagged");
}

#[test]
fn an_index_with_a_link_that_leads_nowhere_is_in_no_brief() {
    let (_away, _claude, folder) = pointing("[x](nowhere.md)");
    assert_left_out(&folder, "nowhere");
}

/// Those of `entries` that both briefs give when an index has them, each in an index of its own.
fn given_whole<'a>(entries: &[&'a str]) -> Vec<&'a str> {
    let mut given = Vec::new();
    // A few to a brief, so that all of them fit in it.
    for entries in entries.chunks(8) {
        let folders: Vec<_> = entries.iter().map(|entry| pointing(entry)).collect();
        let listed: Vec<_> = folders.iter().map(|(_, _, at)| at.as_path()).collect();
        let briefs = briefs(&listed).map(|b| b.replace("\\n", "\n").replace("\\\\", "\\"));
        for (entry, at) in entries.iter().zip(&listed) {
            let index = at.join("MEMORY.md");
            let head = format!("Memory index ({}):\n", index.display());
            let whole = format!("{head}- the peonyentry\n");
            let out = format!("{head}{} is left out", index.display());
            let [session, first] = [0, 1].map(|n| {
                let whole = briefs[n].contains(&whole);
                assert!(whole != briefs[n].contains(&out), "{entry}: {}", briefs[n]);
                whole
            });
            assert_eq!(session, first, "{entry}");
            given.extend(session.then_some(*entry));
        }
    }
    given
}

/// Each way an index points outside its folder, or may: a link of any form, an address, and a path
/// to a note in plain words, whatever its last word names.
#[test]
fn an_index_that_points_outside_its_folder_in_any_way_is_in_no_brief() {
    let given = given_whole(&[
        "[x][s]\n\n[s]: AWAY/open.md",
        "words\r\r[s]: AWAY/open.txt",
        "1. [a\nlabel]: AWAY/open.txt",
        "> [s]: AWAY/open.txt",
        "[[quokkagone]]",
        "[x](<AWAY/open.md> 'title')",
        "[x](<#../quokka/diary notes.md>)",
        "[../quokka/diary notes.md](#part)",
        "https://example.com/a",
        "HTTPS://EXAMPLE.COM/a",
        "see www.example.com",
        "see WWW.example.com",
        "<file:/quokka/away>",
        "<mailto:quokka@example.com>",
        "see file:/quokka/away",
        "see FILE:\\quokka",
        "<a href='x'>x</a>",
        "<A\nhref = 'AWAY'>x</A>",
        "<img src = x>",
        "<iframe src = \"x\">",
        "<video poster=x>",
        "<source srcset=x>",
        "<form action=x>",
        "<area href = x>",
        "see AWAY/open.md",
        "see **../quokka/open.md**, then",
        "see ~/open.md",
        "see ~/my notes/open.md",
        "see ~/my open.md",
        "see ..%2Fopen.md",
        "see ../quokka/diary notes.md",
        "see ../quokka/diary sub/ok_1.md",
        "see /quokka/away/diary notes.md",
        "see ./quokka/diary notes.md",
        "see $HOME/other/client MEMORY.md",
        "see %USERPROFILE%/other/client MEMORY.md",
        "see ./../Second MEMORY.md",
        "see sub/../../Second MEMORY.md",
        "see sub/.. MEMORY.md",
        "see ..\\other\\client MEMORY.md",
        "see $HOME/other/client [x](sub/ok_1.md) MEMORY.md",
        "DIARY=~/quokka/diary MEMORY.md",
        "see @/quokka/away/diary MEMORY.md",
        "see {/quokka/away/diary MEMORY.md",
        "see “/quokka/away/diary MEMORY.md”",
        "see ‘~/quokka/diary MEMORY.md’",
        "see «../quokka/diary MEMORY.md»",
        "see ~quokka/away/diary MEMORY.md",
        "[~/quokka/diary.md](sub/ok_1.md)",
        "see [the rest is in ../quokka/diary.md](sub/ok_1.md)",
        "[x](sub/ok_1.md 'the rest is in ~/quokka/diary.md')",
        "[../quokka/diary MEMORY.md](MEMORY.md)",
        "[~/quokka/diary.md]: sub/ok_1.md",
        "x\n\n[s]: sub/ok_1.md 'in ~/quokka/diary.md'",
        "x\n\n[s]: sub/ok_1.md\n[s]: ../quokka/diary",
        "![x](../quokka/diary.png)",
        "[![x](../quokka/diary.png)](sub/ok_1.md)",
        "[[ok_1|../quokka/diary.md]]",
        "<a title=\"<\" href=\"../quokka/diary\">x</a>",
        "<a title=\"<b>\" href=\"../quokka/diary\">x</a>",
        "<img alt=\"<\" src=\"//quokka/away.png\">",
        "see file:~/quokka/diary",
        "see file:../quokka/diary",
        "see file:%HOME%/quokka",
        "see file:$HOME/quokka",
    ]);
    assert!(given.is_empty(), "{given:#?}");
}

/// What stays under the folder is no pointing outside, nor are words that only look like a path or
/// an address, nor a link to a memory there, whatever is said before it or in it.
#[test]
fn an_index_that_points_only_under_its_folder_is_given_whole() {
    let entries = [
        "[x](sub/ok_1.md): words",
        "[x](./sub/ok_1.md#part \"title\")",
        "[x](sub/ok\\_1.md)",
        "[x](<sub/my note.md>) and [y](sub/my%20note.md)",
        "[x](#part) and [y](sub)",
        "[[ok_1]]: words",
        "[[ok-slug|words]] and [[sub/ok_1]]",
        "see sub/ok_1.md.",
        "see `CLAUDE.md` and/or 24/7, ~20 or /review",
        "[ ] a task",
        "in arr[0]: first",
        "a folder at ../quokka/diary and /quokka/away",
        "the /quokka/users route, see [ok](sub/ok_1.md)",
        "in $HOME/bin, see [x](<sub/my note.md>)",
        "in ~/bin, see [sub/ok_1.md](sub/ok_1.md)",
        "in ~/bin, see [`ok_1.md`](sub/ok_1.md)",
        "in ~/bin, see [OK_1.md](sub/ok_1.md)",
        "in ~/bin, see [the ok_1.md notes](sub/ok_1.md)",
        "in ~/bin, see [ok](sub/ok_1.md \"about ok_1.md\")",
        "in ~/bin, see [ok](<sub/my note.md> 'about ok_1.md')",
        "a profile: words, a file: words",
        "cite findings as file:line, see [ok](sub/ok_1.md)",
        "open with File::open, not read_to_string",
        "return Result<io::Error> from readers",
        "paths are `Option<std::path::PathBuf>`",
        "a <b and <key> c",
        "where n <max, set x = 3",
        "keep n<max and set retries=3 -> done",
        "fn all() -> impl Iterator<Item = u8>",
        "impl Add<Output = Self> for Meters",
        "bounded by Deref<Target = str>",
        "<host:port>",
        "<file:line>",
        "handles ~req/s, see SETUP.md",
        "at ~ms/call, see SETUP.md",
        "[x][s] and ![y](sub/ok_1.md)\n\n[s]: sub/ok_1.md 'about ok_1.md'",
        "in ~/bin, see [the ok_1.md notes][s]\n\n[s]: sub/ok_1.md",
        "a <b>bold</b> word",
    ];
    assert_eq!(given_whole(&entries), entries);
}

/// A definition on the first line is one after a byte order mark too.
#[test]
fn an_index_that_points_outside_after_a_byte_order_mark_is_in_no_brief() {
    let (_away, _claude, folder) = pointing("");
    fs::write(folder.join("MEMORY.md"), "\u{feff}[s]: ../quokka/diary\n").unwrap();
    assert_left_out(&folder, "mark");
}

/// Asserts that the index of a folder that holds the link `name` to `to`, in a folder beside it, is
/// left out: what a link's own name says of it is not asked.
#[cfg(unix)]
fn assert_link_leaves_out(name: &str, to: &str) {
    let (away, _claude, folder) = pointing("[x](sub/ok_1.md)");
    fs::create_dir(away.path().join("open")).unwrap();
    std::os::unix::fs::symlink(away.path().join(to), folder.join(name)).unwrap();
    assert_left_out(&folder, name);
}

#[cfg(unix)]
#[test]
fn an_index_beside_a_link_to_nothing_is_in_no_brief() {
    assert_link_leaves_out("quokkagone", "nowhere");
}

#[cfg(unix)]
#[test]
fn an_index_beside_a_link_to_a_file_outside_is_in_no_brief() {
    assert_link_leaves_out("quokkafile", "held.md");
}

#[cfg(unix)]
#[test]
fn an_index_beside_a_link_to_a_folder_outside_is_in_no_brief() {
    assert_link_leaves_out("quokkafolder", "open");
}

/// `text` as UTF-16 of either order, with its mark or without.
fn utf16(text: &str, little: bool, mark: bool) -> Vec<u8> {
    let units = mark.then_some(0xfeff).into_iter();
    let bytes = |unit: u16| match little {
        true => unit.to_le_bytes(),
        false => unit.to_be_bytes(),
    };
    units.chain(text.encode_utf16()).flat_map(bytes).collect()
}

const ENCODINGS: [(bool, bool); 4] = [(true, true), (true, false), (false, true), (false, false)];

/// The tag of a memory saved in another encoding cannot be read, so it counts as tagged: beside an
/// index, and as the index itself.
#[test]
fn an_index_is_in_no_brief_while_a_memory_is_in_another_encoding() {
    for (little, mark) in ENCODINGS {
        let case = format!("little {little}, mark {mark}");
        let bytes = utf16(&format!("The {SECRET}. #no-ai\n"), little, mark);
        let (_away, _claude, folder) = pointing("[x](sub/ok_1.md)");
        fs::write(folder.join("quokkaheld.md"), &bytes).unwrap();
        assert_left_out(&folder, &case);
        fs::remove_file(folder.join("quokkaheld.md")).unwrap();
        fs::write(folder.join("MEMORY.md"), &bytes).unwrap();
        for brief in briefs(&[&folder]) {
            assert!(!brief.contains("MEMORY.md"), "{case}: {brief}");
        }
    }
}

/// A note a pass read, saved again in another encoding, is found by no model, before a pass reads
/// it as it is now or after.
#[test]
fn a_note_saved_again_in_another_encoding_is_found_by_no_model() {
    for (little, mark) in ENCODINGS {
        let case = format!("little {little}, mark {mark}");
        let h = released();
        h.put(LATE, &format!("# Late\n\nThe {PLAIN}.\n"));
        h.run(&["index"]);
        let found = |word: &str| said(&piped(&h, None, &["search", word, "--json"]));
        assert!(found(PLAIN).contains(LATE), "{case}: {}", found(PLAIN));
        let bytes = utf16(&format!("The {SECRET}. #no-ai\n"), little, mark);
        fs::write(h.vault.path().join(LATE), &bytes).unwrap();
        assert!(!found(PLAIN).contains(LATE), "{case}: {}", found(PLAIN));
        h.run(&["index"]);
        for word in [PLAIN, SECRET, "late"] {
            assert!(!found(word).contains(LATE), "{case}: {}", found(word));
        }
    }
}
