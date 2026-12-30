//! What a model is told of a note tagged `no-ai`, through the doors that hold the tag: MCP and CLI
//! search, due, confirm and correct's lookup, `show` and the session and first-call briefs. The
//! person at a terminal is told everything. The floors gate is off, as in every release.

use std::fs;
use std::path::Path;
use std::process::Output;
#[cfg(unix)]
use std::process::Stdio;

use brain_platform::clock::{Clock, SystemClock};
use serde_json::{Value, json};

use super::Home;
use super::filters::{at_terminal, piped};
use super::mcp::Mcp;

const SECRET: &str = "quokkasecret";
const TAGGED: &str = "quokkatag";
const PLAIN: &str = "peonyplain";
const DIARY: &str = "retainers/diary.md";
const BY_TAGS: &str = "retainers/tagged.md";
const OPEN: &str = "retainers/plain.md";
const LATE: &str = "retainers/late.md";
const MISSING: &str = "retainers/nothing-here.md";

const DUE: &str = "---\nowner: riley\nconfirmed: 2026-01-01\nreview: 2026-01-02\n---\n";

/// A note tagged in its body, one tagged in its frontmatter and one untagged, the first and last
/// kept, confirmed and due for review, all indexed.
fn noted(h: &Home) {
    h.put(
        DIARY,
        &format!("{DUE}# Diary\n\nThe {SECRET} stays here. #no-ai\n"),
    );
    h.put(
        BY_TAGS,
        &format!("---\nowner: riley\ntags: [no-ai]\n---\n# Tagged\n\nThe {TAGGED}.\n"),
    );
    h.put(OPEN, &format!("{DUE}# Plain\n\nThe {PLAIN}.\n"));
    h.run(&["index"]);
}

/// A set up home with the floors gate off.
fn released() -> Home {
    let h = Home::new();
    h.init();
    h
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

/// What `brain args` prints for the person at a terminal.
fn person(h: &Home, args: &[&str]) -> String {
    let out = at_terminal(h, args);
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn serving(h: &Home) -> Mcp {
    Mcp::spawn(h, &[], &[])
}

fn session_start(h: &Home) -> String {
    let out = h
        .brain()
        .args(["hook", "session-start"])
        .write_stdin(r#"{"source":"startup"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `reply` with the name it was asked about made alike.
fn alike(reply: (String, bool), name: &str) -> (String, bool) {
    (reply.0.replace(name, "NAME"), reply.1)
}

/// What `show name` says to a model, the name made alike.
fn shown(h: &Home, name: &str) -> String {
    said(&piped(h, &["show", name])).replace(name, "NAME")
}

/// The id of the note at `rel`, as the person's search names it.
fn id_of(h: &Home, word: &str, rel: &str) -> String {
    let found: Value = serde_json::from_str(&person(h, &["search", word, "--json"])).unwrap();
    found["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|hit| hit["path"] == rel)
        .and_then(|hit| hit["id"].as_str())
        .unwrap_or_else(|| panic!("the person's search names no id for {rel}: {found}"))
        .to_string()
}

/// Writes `text` at `rel` keeping the time the file had, so a text of the same size is one the
/// index cannot tell from what it read.
fn put_unseen(h: &Home, rel: &str, text: &str) {
    let at = h.vault.path().join(rel);
    let was = fs::metadata(&at).unwrap();
    assert_eq!(was.len(), text.len() as u64, "{rel}");
    h.put(rel, text);
    let file = fs::File::options().write(true).open(&at).unwrap();
    file.set_modified(was.modified().unwrap()).unwrap();
}

/// Only a terminal with no caller id is the person: one that carries an id is a tool there too,
/// and an empty id is none.
#[test]
fn at_a_terminal_a_caller_id_is_answered_as_a_model_and_an_empty_one_as_the_person() {
    let h = released();
    noted(&h);
    let asked = |id: &str, word: &str| {
        let mut c = h.command();
        c.args(["search", word])
            .env("BRAIN_TEST_TERMINAL", "1")
            .env("BRAIN_CALLER", id);
        let out = c.output().unwrap();
        assert!(out.status.success(), "{}", said(&out));
        said(&out)
    };
    assert!(asked("", SECRET).contains(DIARY));
    assert!(asked("x", PLAIN).contains(OPEN));
    assert!(!asked("x", SECRET).contains(DIARY));
}

/// The floors gate is off in every release build: a tagged note is kept from a model all the same,
/// through every door here, and the untagged note beside it is told of.
#[test]
fn with_the_floors_gate_off_a_no_ai_note_reaches_no_mcp_hook_or_non_terminal_cli_caller() {
    let h = released();
    noted(&h);
    let found = id_of(&h, SECRET, DIARY);
    let random = uuid::Uuid::new_v4().to_string();
    let mut m = serving(&h);
    for (word, path) in [(SECRET, DIARY), (TAGGED, BY_TAGS)] {
        let told = search(&mut m, word);
        assert!(!told.contains(path), "{told}");
    }
    // The positive control: an untagged note is found, so the filter is the tag's.
    let told = search(&mut m, PLAIN);
    assert!(told.contains(OPEN), "{told}");
    let mut agy = Mcp::through(&h, "antigravity", &[], &[]);
    let told = search(&mut agy, SECRET);
    assert!(
        !told.contains(DIARY) && told.contains(OPEN),
        "its first call carries the brief: {told}"
    );
    let (due, _) = m.text("due", json!({}));
    assert!(due.contains(OPEN) && !due.contains(DIARY), "{due}");
    // `confirm` and the resolver it names a note through: by path, id, title or near words, a
    // tagged note is neither confirmed nor named.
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
        let out = piped(&h, &["confirm", target]);
        // What was asked for is said back; nothing else names a tagged note.
        let text = said(&out).replace(target, "TARGET");
        assert!(!out.status.success(), "{target}: {text}");
        assert!(
            !text.contains("Confirmed") && !text.contains(DIARY) && !text.contains(BY_TAGS),
            "{target}: {text}"
        );
    }
    // Each beside a name of its shape that no note has: a title, a path and an id.
    for (target, missing) in [
        ("Diary", "Kumquat"),
        (BY_TAGS, MISSING),
        (found.as_str(), random.as_str()),
    ] {
        for tool in ["confirm", "correct"] {
            let args = |name: &str| match tool {
                "confirm" => json!({"target": name}),
                _ => json!({"target": name, "correction": "it moved"}),
            };
            let hidden = m.text(tool, args(target));
            let none = m.text(tool, args(missing));
            assert_eq!(
                alike(hidden, target),
                alike(none, missing),
                "{tool} {target}"
            );
        }
    }
    assert_eq!([DIARY, BY_TAGS].map(read), before);
    let brief = session_start(&h);
    assert!(
        brief.contains("Plain") && !brief.contains("Diary"),
        "{brief}"
    );
    for args in [
        vec!["search", SECRET, "--json"],
        vec!["show", DIARY],
        vec!["show", &found],
        vec!["due"],
    ] {
        let out = piped(&h, &args);
        // A refusal names what was asked for, and nothing the note holds.
        let text = said(&out);
        assert!(
            !text.contains("stays here") && !text.contains("Diary"),
            "{args:?}: {text}"
        );
        if args[0] == "show" {
            assert!(!out.status.success(), "{args:?}: {text}");
        } else {
            assert!(!text.contains(DIARY), "{args:?}: {text}");
        }
    }
    // A tagged file that is there answers `show` as a path with no file does.
    for rel in [DIARY, BY_TAGS] {
        assert_eq!(shown(&h, rel), shown(&h, MISSING), "show {rel}");
    }
    assert!(person(&h, &["search", SECRET]).contains(DIARY));
    assert!(person(&h, &["show", DIARY]).contains(SECRET));
    assert!(person(&h, &["due"]).contains(DIARY));
    let theirs = person(&h, &["confirm", "Diary"]);
    assert!(theirs.contains(&format!("Confirmed: {DIARY}.")), "{theirs}");

    h.share_all();
    let mut m = serving(&h);
    let (told, err) = m.text("search_company", json!({"query": SECRET}));
    assert!(!err && !told.contains(DIARY), "{told}");
    let (told, err) = m.text("search_company", json!({"query": PLAIN}));
    assert!(!err && told.contains(OPEN), "{told}");
}

/// A tag written since the last pass at the same size and time: the index still names the note and
/// the file alone says it, so `show` by its title or id answers as the miss does.
#[test]
fn show_reads_the_tag_from_the_file_the_index_cannot_tell_has_changed() {
    let h = released();
    h.put(LATE, "# Late\n\nquiet words.\n");
    h.run(&["index"]);
    let id = id_of(&h, "quiet", LATE);
    // The positive control, before the tag.
    assert!(said(&piped(&h, &["show", "Late"])).contains("quiet words"));
    put_unseen(&h, LATE, "# Late\n\nquiet #no-ai\n");
    let random = uuid::Uuid::new_v4().to_string();
    for (hidden, missing) in [("Late", "Kumquat"), (id.as_str(), random.as_str())] {
        assert_eq!(shown(&h, hidden), shown(&h, missing), "show {hidden}");
    }
    assert!(person(&h, &["show", "Late"]).contains("#no-ai"));
}

/// `confirm` reads the file it would write to, so a tag the index cannot tell has been written is
/// met there: a model is answered as the miss answers, and the file is left as it was.
#[test]
fn confirm_takes_no_note_whose_file_says_no_ai() {
    let h = released();
    h.put(LATE, "# Late\n\nquiet words.\n");
    h.run(&["index"]);
    let id = id_of(&h, "quiet", LATE);
    put_unseen(&h, LATE, "# Late\n\nquiet #no-ai\n");
    let read = || fs::read_to_string(h.vault.path().join(LATE)).unwrap();
    let before = read();
    let random = uuid::Uuid::new_v4().to_string();
    let mut m = serving(&h);
    for (hidden, missing) in [
        ("Late", "Kumquat"),
        (LATE, MISSING),
        (id.as_str(), random.as_str()),
    ] {
        let args = |name: &str| json!({"target": name});
        assert_eq!(
            alike(m.text("confirm", args(hidden)), hidden),
            alike(m.text("confirm", args(missing)), missing),
            "{hidden}"
        );
        let out = piped(&h, &["confirm", hidden]);
        let text = said(&out).replace(hidden, "NAME");
        let none = said(&piped(&h, &["confirm", missing])).replace(missing, "NAME");
        assert!(!out.status.success(), "{hidden}: {text}");
        assert_eq!(text, none, "{hidden}");
    }
    assert_eq!(read(), before);
    let theirs = person(&h, &["confirm", "Late"]);
    assert!(theirs.contains(&format!("Confirmed: {LATE}.")), "{theirs}");
}

/// `correct` reads the note it would correct before it names it, so a tag written there unseen is
/// met too: a model is answered as the miss answers, and no correction is written.
#[test]
fn correct_names_no_note_whose_file_says_no_ai() {
    let h = released();
    h.put(LATE, "# Late\n\nquiet words.\n");
    h.run(&["index"]);
    let id = id_of(&h, "quiet", LATE);
    put_unseen(&h, LATE, "# Late\n\nquiet #no-ai\n");
    let inbox = h.vault.path().join("0-inbox");
    let saved = || fs::read_dir(&inbox).map_or(0, |found| found.count());
    let random = uuid::Uuid::new_v4().to_string();
    let mut m = serving(&h);
    for (hidden, missing) in [
        ("Late", "Kumquat"),
        (LATE, MISSING),
        (id.as_str(), random.as_str()),
    ] {
        let args = |name: &str| json!({"target": name, "correction": "it moved"});
        assert_eq!(
            alike(m.text("correct", args(hidden)), hidden),
            alike(m.text("correct", args(missing)), missing),
            "{hidden}"
        );
        let out = piped(&h, &["correct", hidden, "it moved"]);
        let text = said(&out).replace(hidden, "NAME");
        let none = said(&piped(&h, &["correct", missing, "it moved"])).replace(missing, "NAME");
        assert!(!out.status.success(), "{hidden}: {text}");
        assert_eq!(text, none, "{hidden}");
    }
    assert_eq!(saved(), 0);
    person(&h, &["correct", "Late", "it moved"]);
    assert_eq!(saved(), 1);
}

/// A newer note that cannot be read is not passed over: a model's `confirm` and `correct` write
/// nothing rather than take the note it overtakes, before a pass meets it and after.
#[cfg(unix)]
#[test]
fn a_model_writes_to_no_note_where_one_by_that_name_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    let h = released();
    let (old, new) = ("retainers/old.md", "retainers/new.md");
    let before = format!("{DUE}# Rate\n\nthe old rate.\n");
    let newer = format!("---\nowner: riley\ncorrects: {old}\n---\n# Rate\n\nthe new rate.\n");
    h.put(old, &before);
    h.put(new, &newer);
    // A third by that name, which a filter holds: it is passed over, and stops no write.
    h.put("retainers/held.md", "# Rate\n\nheld words. #no-ai\n");
    h.run(&["index"]);
    let mode = |mode| {
        let at = h.vault.path().join(new);
        fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap();
    };
    let inbox = h.vault.path().join("0-inbox");
    let saved = || fs::read_dir(&inbox).map_or(0, |found| found.count());
    let writes_nothing = |when: &str| {
        let mut m = serving(&h);
        for (tool, args) in [
            ("confirm", json!({"target": "Rate"})),
            (
                "correct",
                json!({"target": "Rate", "correction": "it moved"}),
            ),
        ] {
            let (text, err) = m.text(tool, args);
            assert!(err && text.contains("no note is Rate"), "{when}: {text}");
            assert!(!text.contains("retainers/"), "{when}: {text}");
        }
        for args in [&["confirm", "Rate"][..], &["correct", "Rate", "it moved"]] {
            let out = piped(&h, args);
            let text = said(&out);
            assert!(!out.status.success(), "{when}: {text}");
            assert!(!text.contains("retainers/"), "{when}: {text}");
        }
        let kept = fs::read_to_string(h.vault.path().join(old)).unwrap();
        assert_eq!(kept, before, "{when}");
        assert_eq!(saved(), 0, "{when}");
    };
    mode(0o000);
    // Root opens any file, so there this says nothing.
    if fs::File::open(h.vault.path().join(new)).is_ok() {
        return;
    }
    writes_nothing("before a pass");
    // The person is told why the file did not read, with no miss in its place.
    let theirs = said(&at_terminal(&h, &["confirm", new]));
    assert!(theirs.contains(&format!("{new}: ")), "{theirs}");
    assert!(!theirs.contains("no note is"), "{theirs}");
    // Changed and then shut, so the pass cannot read it and leaves its row no verdict.
    mode(0o600);
    h.put(new, &format!("{newer}More.\n"));
    mode(0o000);
    h.run(&["index"]);
    writes_nothing("after a pass");
    // Named by its own path the older note is meant, and a note gone holds no name.
    let out = piped(&h, &["confirm", old]);
    assert!(out.status.success(), "{}", said(&out));
    fs::remove_file(h.vault.path().join(new)).unwrap();
    let out = piped(&h, &["correct", "Rate", "it moved"]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(saved(), 1);
}

/// A link that leads nowhere is there all the same, as the note or as a folder on the way to it:
/// what it stands for is not known, so no model writes to another note by that name.
#[cfg(unix)]
#[test]
fn a_model_writes_to_no_note_where_one_by_that_name_is_a_link_to_nothing() {
    for folder in [false, true] {
        let h = released();
        let (old, new) = ("retainers/old.md", "retainers/newer/new.md");
        let before = format!("{DUE}# Rate\n\nthe old rate.\n");
        h.put(old, &before);
        h.put(
            new,
            &format!("---\nowner: riley\ncorrects: {old}\n---\n# Rate\n\nthe new rate.\n"),
        );
        h.run(&["index"]);
        let mut at = h.vault.path().join(new);
        if folder {
            at.pop();
            fs::remove_dir_all(&at).unwrap();
        } else {
            fs::remove_file(&at).unwrap();
        }
        std::os::unix::fs::symlink(h.vault.path().join("nowhere"), &at).unwrap();
        // Before a pass, after the one that takes its row and after the next.
        for passes in 0..3 {
            if passes > 0 {
                h.run(&["index"]);
            }
            let case = format!("folder {folder}, passes {passes}");
            let out = piped(&h, &["correct", "Rate", "it moved"]);
            assert!(!out.status.success(), "{case}: {}", said(&out));
            let out = piped(&h, &["confirm", "Rate"]);
            assert!(!out.status.success(), "{case}: {}", said(&out));
            let kept = fs::read_to_string(h.vault.path().join(old)).unwrap();
            assert_eq!(kept, before, "{case}");
        }
        // Gone for good, it holds the name no longer.
        fs::remove_file(&at).unwrap();
        h.run(&["index"]);
        let out = piped(&h, &["confirm", "Rate"]);
        assert!(out.status.success(), "{folder}: {}", said(&out));
    }
}

/// A newer note saved again as what cannot be read as a note leaves search at the next pass, and
/// its name still stops a model's write to the note it may overtake.
#[test]
fn a_note_that_left_search_unread_still_stops_a_models_write_by_its_name() {
    let utf16 = utf16("# Rate\n\nthe new rate.\n", true, true);
    let large = "words\n".repeat(400_000).into_bytes();
    // The newer one titled as brain once labelled a correction, too.
    for (case, label, bytes) in [
        ("utf-16", "", utf16),
        ("too large", "", large.clone()),
        ("labelled", "Correction: ", large),
    ] {
        let h = released();
        let (old, new) = ("retainers/old.md", "retainers/new.md");
        let before = format!("{DUE}# Rate\n\nthe old rate.\n");
        h.put(old, &before);
        h.put(
            new,
            &format!("---\nowner: riley\ncorrects: {old}\n---\n# {label}Rate\n\nthe new rate.\n"),
        );
        h.run(&["index"]);
        fs::write(h.vault.path().join(new), &bytes).unwrap();
        for passes in 0..3 {
            if passes > 0 {
                h.run(&["index"]);
            }
            let case = format!("{case}, passes {passes}");
            for args in [&["confirm", "Rate"][..], &["correct", "Rate", "it moved"]] {
                let out = piped(&h, args);
                let text = said(&out);
                assert!(!out.status.success(), "{case}: {text}");
                assert!(!text.contains("retainers/"), "{case}: {text}");
            }
            let kept = fs::read_to_string(h.vault.path().join(old)).unwrap();
            assert_eq!(kept, before, "{case}");
        }
    }
}

/// A note a filter holds is passed over by a model's write whether or not its file can still be
/// read.
#[cfg(unix)]
#[test]
fn a_note_a_filter_holds_stops_no_write_by_its_name_when_it_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    for how in ["shut", "changed and shut", "folder shut", "encoded"] {
        let h = released();
        let (open, held) = ("retainers/old.md", "suppliers/held.md");
        h.put(open, &format!("{DUE}# Rate\n\nthe old rate.\n"));
        h.put(held, "# Rate\n\nheld words. #no-ai\n");
        h.run(&["index"]);
        let at = h.vault.path().join(held);
        let shut = match how {
            "folder shut" => at.parent().unwrap(),
            _ => at.as_path(),
        };
        let mode = |mode| fs::set_permissions(shut, fs::Permissions::from_mode(mode)).unwrap();
        if how == "encoded" {
            fs::write(&at, utf16("# Rate\n\nheld words. #no-ai\n", true, true)).unwrap();
        } else {
            if how == "changed and shut" {
                h.put(held, "# Rate\n\nheld words. #no-ai\nMore.\n");
            }
            mode(0o000);
            // Root opens any file, so there this says nothing.
            if fs::File::open(&at).is_ok() {
                return;
            }
        }
        let answered: Vec<_> = (0..3)
            .map(|passes| {
                if passes > 0 {
                    h.run(&["index"]);
                }
                piped(&h, &["confirm", "Rate"])
            })
            .collect();
        if how != "encoded" {
            mode(0o755);
        }
        for (passes, out) in answered.iter().enumerate() {
            assert!(
                out.status.success(),
                "{how}, passes {passes}: {}",
                said(out)
            );
        }
    }
}

/// With floors on, a note above a model's floor stops no write to a note it may see, however its
/// file has stopped being readable.
#[cfg(unix)]
#[test]
fn a_note_above_a_models_floor_stops_no_write_by_its_name() {
    use std::os::unix::fs::PermissionsExt;

    let h = Home::with_floors();
    h.init();
    let (open, above) = ("suppliers/old.md", "retainers/new.md");
    h.put(open, &format!("{DUE}# Rate\n\nthe old rate.\n"));
    h.put(above, "# Rate\n\nthe new rate.\n");
    h.run(&["index"]);
    let mut set = h.command();
    set.args(["floor", "set", "retainers", "--min-tier", "commercial"])
        .env("BRAIN_TEST_TERMINAL", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = set.spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"yes retainers\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    h.run(&["index"]);
    let at = h.vault.path().join(above);
    let confirms = |when: &str| {
        let (text, err) = serving(&h).text("confirm", json!({"target": "Rate"}));
        assert!(!err, "{when}: {text}");
    };
    fs::set_permissions(&at, fs::Permissions::from_mode(0o000)).unwrap();
    // Root opens any file, so there this says nothing.
    if fs::File::open(&at).is_ok() {
        return;
    }
    confirms("shut");
    // Then in another encoding, so that a pass takes its row and only its name is left.
    fs::set_permissions(&at, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&at, utf16("# Rate\n", true, true)).unwrap();
    h.run(&["index"]);
    confirms("left search");
}

/// The notes left open are read from their files, so a tag written there unseen is met too.
#[test]
fn due_lists_no_note_left_open_whose_file_says_no_ai() {
    let h = released();
    let today = SystemClock.today();
    let note = |line: &str| format!("---\nowner: riley\ndate: {today}\n---\n## Open\n\n{line}\n");
    h.put(LATE, &note("quiet words."));
    h.run(&["index"]);
    assert!(said(&piped(&h, &["due"])).contains(LATE));
    put_unseen(&h, LATE, &note("quiet #no-ai"));
    let told = said(&piped(&h, &["due"]));
    assert!(!told.contains(LATE), "{told}");
    let (due, err) = serving(&h).text("due", json!({}));
    assert!(!err && !due.contains(LATE), "{due}");
    assert!(person(&h, &["due"]).contains(LATE));
}

/// A note that cannot be read is said to the person, and no file that happens to be called as it
/// is titled is printed in its place.
#[test]
fn show_prints_no_other_file_where_the_note_named_cannot_be_read() {
    let h = released();
    h.put(LATE, "---\ntitle: Ledger\n---\nwords\n");
    h.run(&["index"]);
    fs::write(h.vault.path().join(LATE), [0xff, 0xfe]).unwrap();
    fs::write(h.vault.path().join("Ledger"), "another file\n").unwrap();
    let out = at_terminal(&h, &["show", "Ledger"]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains(&format!("cannot show {LATE}")) && !text.contains("another file"),
        "{text}"
    );
}

/// A name that two notes have, or that is near two, lists neither a note whose file says `no-ai`
/// by now: it is left out and the name asked again.
#[test]
fn show_lists_no_note_among_the_same_or_near_whose_file_says_no_ai() {
    let h = released();
    let (held, open) = ("retainers/held-marsh.md", "retainers/open-marsh.md");
    let other = "retainers/other-marsh.md";
    h.put(held, "# Twin marsh\n\nfirst words.\n");
    h.put(open, "# Twin marsh\n\nother words here\n");
    h.put(other, "# Other marsh\n\nmore\n");
    h.run(&["index"]);
    let listed = said(&piped(&h, &["show", "Twin marsh"]));
    assert!(listed.contains(held) && listed.contains(open), "{listed}");
    put_unseen(&h, held, "# Twin marsh\n\nfirst #no-ai\n");
    // Only one note goes by the name now, so it is shown.
    let told = said(&piped(&h, &["show", "Twin marsh"]));
    assert!(
        told.contains("other words here") && !told.contains(held),
        "{told}"
    );
    let near = said(&piped(&h, &["show", "marsh walk"]));
    assert!(
        near.contains(open) && near.contains(other) && !near.contains(held),
        "{near}"
    );
    // The person is listed both.
    let theirs = said(&at_terminal(&h, &["show", "Twin marsh"]));
    assert!(theirs.contains(held) && theirs.contains(open), "{theirs}");
}

/// A name that leads out of the vault, or to a file brain cannot read out, answers a model as a
/// name no note has: whether such a file is there, tagged or readable is not told. A file the
/// index does not hold is judged by its bytes.
#[test]
fn show_tells_a_model_nothing_of_a_file_it_may_not_or_cannot_read_out() {
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    h.run(&["index"]);
    let outside = tempfile::tempdir().unwrap();
    let out = |name: &str| outside.path().join(name).to_str().unwrap().to_string();
    fs::write(out("held.md"), "words #no-ai\n").unwrap();
    fs::write(out("open.md"), "words\n").unwrap();
    fs::write(h.vault.path().join("odd.md"), [b'a', 0xff, 0xfe, b'\n']).unwrap();
    h.put("notes/unread.md", "# Unread\n\nplain words\n");
    h.put(
        "notes/unread-tagged.md",
        &format!("# Unread\n\n{SECRET} #no-ai\n"),
    );
    // Both folders are temporary ones, side by side.
    let beside = outside.path().file_name().unwrap().to_str().unwrap();
    let above = format!("../{beside}/open.md");
    assert!(h.vault.path().join(&above).is_file());
    let miss = shown(&h, "Kumquat");
    for name in [&out("held.md"), &out("open.md"), &above, "odd.md"] {
        assert_eq!(shown(&h, name), miss, "{name}");
    }
    let told = said(&piped(&h, &["show", "notes/unread.md"]));
    assert!(told.contains("plain words"), "{told}");
    let held = piped(&h, &["show", "notes/unread-tagged.md"]);
    assert!(
        !held.status.success() && !said(&held).contains(SECRET),
        "{}",
        said(&held)
    );
    // The person is shown it, and told why where a file cannot be read.
    assert!(person(&h, &["show", "notes/unread-tagged.md"]).contains(SECRET));
    let theirs = said(&at_terminal(&h, &["show", "odd.md"]));
    assert!(theirs.contains("cannot show"), "{theirs}");
}

/// A file the index does not hold is read out to a model only where a pass would take it: a note
/// the walk finds, under the name it finds it by, and no memory that holds a key or stands in for
/// one. The person is read out any of them.
#[test]
fn show_reads_a_model_no_file_a_pass_would_leave_out() {
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    h.run(&["index"]);
    let key = format!("ghp_{}", "a1B2".repeat(9));
    let keyed = "working-memory/-work/keyed.md";
    let left_out = [
        (keyed, format!("the {SECRET} is {key}\n")),
        (
            "working-memory/-work/stand-in.md",
            format!("---\nwithheld: credential\n---\nthe {SECRET}\n"),
        ),
        ("retainers/plain.txt", format!("the {SECRET}\n")),
        ("retainers/.dotted.md", format!("the {SECRET}\n")),
        ("_archive/old.md", format!("the {SECRET}\n")),
        (
            "rooms/studio/20261227T000000Z-copy.md",
            format!("---\ncopy_of: ask\n---\nthe {SECRET}\n"),
        ),
    ];
    for (rel, text) in &left_out {
        // Each answers as it did before the file was there.
        let none = shown(&h, rel);
        h.put(rel, text);
        assert_eq!(shown(&h, rel), none, "{rel}");
        assert!(person(&h, &["show", rel]).contains(SECRET), "{rel}");
    }
    // Nor one asked for under a name the walk does not give it.
    let respelled = "wor\u{212a}ing-memory/-work/keyed.md";
    assert_eq!(shown(&h, respelled), shown(&h, "Kumquat"));
    #[cfg(windows)]
    {
        let keyed = "working-memory\\-work\\keyed.md";
        let told = said(&piped(&h, &["show", keyed]));
        assert!(!told.contains(SECRET), "{told}");
    }
    // The Kelvin sign names no file on every disk, so plain case too, over words with no key.
    h.put("_archive/old.md", &format!("the {SECRET}\n"));
    h.put("working-memory/-work/plain.md", &format!("the {SECRET}\n"));
    for rel in [
        "_ARCHIVE/old.md",
        "WORKING-MEMORY/-work/plain.md",
        #[cfg(windows)]
        "_archive\\old.md",
    ] {
        let told = said(&piped(&h, &["show", rel]));
        assert!(!told.contains(SECRET), "{rel}: {told}");
    }
    // A note no pass has read yet is one a pass would take.
    h.put("retainers/new.md", "new words\n");
    let told = said(&piped(&h, &["show", "retainers/new.md"]));
    assert!(told.contains("new words"), "{told}");
    // A memory the index holds, with a key written into it since.
    let memory = "working-memory/-work/memory.md";
    h.put(memory, "a memory of words\n");
    h.run(&["index"]);
    let told = said(&piped(&h, &["show", memory]));
    assert!(told.contains("a memory of words"), "{told}");
    h.put(memory, &format!("a memory of words, {key}\n"));
    let told = said(&piped(&h, &["show", memory]));
    assert!(!told.contains(&key), "{told}");
    assert!(person(&h, &["show", memory]).contains(&key));
}

/// A note saved again in another encoding, whose tag cannot be read, is found by no model, before
/// a pass reads it as it is now or after.
#[test]
fn a_note_saved_again_in_another_encoding_is_found_by_no_model() {
    for (little, mark) in ENCODINGS {
        let case = format!("little {little}, mark {mark}");
        let h = released();
        h.put(LATE, &format!("# Late\n\nThe {PLAIN}.\n"));
        h.run(&["index"]);
        let found = |word: &str| said(&piped(&h, &["search", word, "--json"]));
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

/// A gone note is not in the index, so what the person told of it is listed by what the record
/// says it was: a tagged one to the person alone.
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
    let (due, err) = serving(&h).text("due", json!({}));
    assert!(!err && due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
    let due = said(&piped(&h, &["due"]));
    assert!(due.contains(OPEN), "{due}");
    assert!(!due.contains(DIARY) && !due.contains(LATE), "{due}");
}

/// What a session and a first call are told where `folders` are the memory indexes named.
fn briefs(folders: &[&Path]) -> [String; 2] {
    let h = super::brief::brain(folders);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    // A session with nothing to say is given no reply at all.
    let session = match session_start(&h).trim() {
        "" => String::new(),
        reply => {
            let reply: Value = serde_json::from_str(reply).unwrap();
            let said = &reply["hookSpecificOutput"]["additionalContext"];
            said.as_str().unwrap().to_string()
        }
    };
    [session, search(&mut m, PLAIN)]
}

#[test]
fn a_memory_index_tagged_no_ai_is_in_no_brief() {
    let claude = super::brief::Claude::new();
    let held = claude.memory(
        "-held",
        &format!("- [diary](diary.md): the {SECRET}\n\n#no-ai\n"),
    );
    let open = claude.memory("-open", "- [plain](plain.md): the peonyentry\n");
    for brief in briefs(&[&held, &open]) {
        assert!(
            brief.contains("peonyentry") && !brief.contains(SECRET),
            "{brief}"
        );
    }
}

/// An index larger than a note may be is not read, so what it says is in no brief.
#[test]
fn a_memory_index_too_large_to_read_is_in_no_brief() {
    let claude = super::brief::Claude::new();
    let large = format!("- the {SECRET}\n{}", "words\n".repeat(400_000));
    let held = claude.memory("-held", &large);
    let open = claude.memory("-open", "- [plain](plain.md): the peonyentry\n");
    for brief in briefs(&[&held, &open]) {
        assert!(
            brief.contains("peonyentry") && !brief.contains(SECRET),
            "{brief}"
        );
    }
}

/// Asserts that each brief of `folder` says its index is left out, in the one line every such
/// index has, and nothing of what the index or the folder holds.
fn assert_left_out(folder: &Path, case: &str) {
    let index = folder.join("MEMORY.md");
    let line = format!(
        "Memory index ({0}):\n{0} is left out: a memory under its folder says no-ai, or may.\n",
        index.display()
    );
    for brief in briefs(&[folder]) {
        assert!(brief.contains(&line), "{case}: {brief}");
        let rest = brief.replace(&line, "");
        for word in [SECRET, "peonyentry", "quokka", "MEMORY.md"] {
            assert!(!rest.contains(word), "{case}: {word}: {brief}");
        }
    }
}

/// A hook's reply is JSON, which writes a backslash as two, so a path with one before an `n` is
/// read back as it is only by reading the reply as JSON.
#[test]
fn a_brief_left_out_says_a_path_with_a_backslash_as_it_is() {
    let claude = super::brief::Claude::new();
    let folder = claude.memory(r"-work\notes", "- [b](ok.md): the peonyentry\n");
    fs::write(folder.join("quokkaheld.md"), "words #no-ai\n").unwrap();
    assert_left_out(&folder, "backslash");
}

/// One memory under an index's folder that says `no-ai`, or that cannot be read to tell, and the
/// whole index is out of the brief, which says so in one line that is the same for each: it names
/// no memory, and gives no title, place or count. Where none does, the index is given whole,
/// whatever it points to elsewhere.
#[test]
fn an_index_is_in_no_brief_while_a_memory_under_its_folder_says_no_ai() {
    let away = tempfile::tempdir().unwrap();
    let elsewhere = away.path().join("elsewhere.md");
    fs::write(&elsewhere, "words #no-ai\n").unwrap();
    let index = format!(
        "- [{SECRET}](quokkaheld.md): why\n- [b](<{}>): the peonyentry\n- https://example.com\n",
        elsewhere.display()
    );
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

/// A link in the folder that leads out of it, to a file or a folder of any name, leaves the index
/// out, tagged or not, and so does one that leads nowhere or back to itself. One to a place under
/// the folder is no more than that place.
#[cfg(unix)]
#[test]
fn an_index_is_in_no_brief_while_a_link_under_its_folder_leads_out_of_it() {
    use std::os::unix::fs::symlink;
    let away = tempfile::tempdir().unwrap();
    fs::create_dir(away.path().join("held")).unwrap();
    fs::write(away.path().join("held/quokkaheld.md"), "words #no-ai\n").unwrap();
    fs::create_dir(away.path().join("open")).unwrap();
    for (name, to, held) in [
        ("shared", "held", true),
        ("shared", "open", true),
        ("quokkafile", "held/quokkaheld.md", true),
        ("quokkagone", "nowhere", true),
        ("quokkalink.md", "held/quokkaheld.md", true),
        ("quokkagone.md", "nowhere.md", true),
        ("quokkaloop", "LOOP", true),
        ("again", "UP", false),
        ("again.md", "UP", false),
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
    use std::os::unix::fs::PermissionsExt;
    let claude = super::brief::Claude::new();
    let folder = claude.memory("-work", "- [b](ok.md): the peonyentry\n");
    let sub = folder.join("quokkasub");
    fs::create_dir(&sub).unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
    // Root lists any folder, so it says nothing there.
    if fs::read_dir(&sub).is_err() {
        assert_left_out(&folder, "shut");
    }
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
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
        let claude = super::brief::Claude::new();
        let folder = claude.memory("-work", "- the peonyentry\n");
        fs::write(folder.join("quokkaheld.md"), &bytes).unwrap();
        assert_left_out(&folder, &case);
        fs::remove_file(folder.join("quokkaheld.md")).unwrap();
        fs::write(folder.join("MEMORY.md"), &bytes).unwrap();
        for brief in briefs(&[&folder]) {
            assert!(!brief.contains("MEMORY.md"), "{case}: {brief}");
        }
    }
}

/// A Mac opens one file by either form of an accented name, and a model types the composed one.
#[cfg(target_os = "macos")]
#[test]
fn a_model_is_read_a_new_note_whose_name_is_held_decomposed() {
    let h = released();
    h.put(OPEN, "# Plain\n\nwords\n");
    h.run(&["index"]);
    h.put("retainers/cafe\u{301}.md", "new words\n");
    let told = said(&piped(&h, &["show", "retainers/caf\u{e9}.md"]));
    assert!(told.contains("new words"), "{told}");
}
