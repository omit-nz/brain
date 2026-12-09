use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::MIGRATIONS;
use brain_index::whatsapp::{DELETED, Delete, HeldBy, REMOVED, WaChange, WaLine, WaNamed, WaQuote};
use brain_note::{Split, Value};
use brain_platform::fs::{
    Privacy, create_dir_private, remove, remove_any, rename_within, write_atomic,
};
use jiff::tz::{Offset, TimeZone};
use sha2::{Digest, Sha256};

use super::*;
use crate::whatsapp::tests::{Home, home};
use crate::whatsapp::{Tending, tend};

const DAY: &str = "2026-12-04";
const ANA: &str = "0-inbox/whatsapp/Ana/2026-12-04.md";

/// A linked, reviewed account whose notes are saved in the inbox.
fn chats() -> Home {
    let h = home();
    h.linked(&h.vault_id());
    h.run("UPDATE wa_account SET reviewed = 1; UPDATE vaults SET save_folder = '0-inbox'");
    h
}

/// The address of whoever `n` stands for.
fn address(n: u8) -> [u8; 32] {
    [n; 32]
}

fn chat(h: &Home, n: u8, name: &str) -> i64 {
    h.store()
        .wa_write(|tx| tx.chat(&address(n), name, false))
        .unwrap()
}

/// Records `dir` as the folder brain made for the chat.
fn own(h: &Home, chat: i64, dir: &str) {
    h.store()
        .wa_write(|tx| {
            let noted = tx.noted(chat)?.unwrap();
            tx.record_folder(&noted.vault, dir, &noted.jid_hash)
        })
        .unwrap();
}

/// A line heard two hours east of UTC at `at`.
struct Said<'a> {
    chat: i64,
    sender: u8,
    at: &'a str,
    name: &'a str,
    text: &'a str,
    /// What it replies to, and whose that was.
    quote: Option<(&'a str, u8)>,
}

fn said<'a>(chat: i64, at: &'a str, name: &'a str, text: &'a str) -> Said<'a> {
    Said {
        chat,
        sender: 1,
        at,
        name,
        text,
        quote: None,
    }
}

fn keep(h: &Home, said: &Said) {
    let at: Timestamp = said.at.parse().unwrap();
    let zone = TimeZone::fixed(Offset::constant(2));
    let sender = address(said.sender);
    let author = said.quote.map(|(_, n)| address(n));
    let id = format!("{}{}", said.at, said.sender);
    h.store()
        .wa_write(|tx| {
            tx.line(&WaLine {
                chat: said.chat,
                sender: &sender,
                msg_id: &id,
                at,
                day: at.to_zoned(zone.clone()).date(),
                utc_offset: 7200,
                sender_name: said.name,
                kind: "text",
                text: Some(said.text),
                quote: said
                    .quote
                    .zip(author.as_ref())
                    .map(|((text, _), author)| WaQuote {
                        text,
                        chats: [author, author],
                        author,
                        id: "quoted",
                    }),
                media_ref: None,
            })
        })
        .unwrap();
}

/// Does `to` to the line `line` kept at `time` in the chat `chat(h, 1, ..)` made.
fn change(h: &Home, time: &str, to: WaChange) {
    let id = format!("{DAY}T{time}:00Z1");
    let one = address(1);
    let of = WaNamed {
        chats: [&one, &one],
        senders: [&one, &one],
        msg_id: &id,
    };
    h.store().wa_write(|tx| tx.change(&of, to, 1)).unwrap();
}

/// A mark brain adds is not another's words, so nothing escapes it.
#[test]
fn a_changed_line_says_what_was_done_to_it() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    for (time, text) in [("07:00", "one"), ("07:01", "two"), ("07:02", "three")] {
        line(&h, ana, time, text);
    }
    line(&h, ana, "07:03", "long");
    let edit = |text| WaChange::Edit {
        kind: "text",
        text,
        held: false,
    };
    let delete = |kind| WaChange::Delete {
        kind,
        utc_offset: 0,
    };
    change(&h, "07:00", edit("one [new]"));
    change(&h, "07:01", delete(DELETED));
    change(&h, "07:02", delete(REMOVED));
    let long = "a".repeat(TEXT_CHARS + 1);
    change(&h, "07:03", edit(&long));

    write(&h, ana);

    let note = read(&h, ANA);
    let lines = note.split_once("2026-12-04\n\n").unwrap().1;
    assert_eq!(
        lines,
        format!(
            "09:00 Ana: one \\[new] (edited)\n\
             09:01 Ana: [deleted by sender]\n\
             09:02 Ana: [deleted]\n\
             09:03 Ana: {} [cut] (edited)\n",
            "a".repeat(TEXT_CHARS)
        )
    );
}

/// A call says who called and, when it was told, how long it lasted. No name closes its bracket,
/// makes a link of it, or says a length nothing told.
#[test]
fn a_call_is_a_line_that_names_the_caller_and_its_length() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let calls = [
        ("07:00", "Ana", "call: voice", ""),
        ("07:01", "x](http://example.com)", "call: video", "12:34"),
        ("07:02", "[[Other]]", "call: voice", "0:09"),
        ("07:03", "Ana, 59:00", "call: voice", ""),
    ];
    for (time, name, kind, lasted) in calls {
        let at = format!("{DAY}T{time}:00Z");
        h.store()
            .wa_write(|tx| {
                tx.line(&WaLine {
                    chat: ana,
                    sender: &address(1),
                    msg_id: time,
                    at: at.parse().unwrap(),
                    day: DAY.parse().unwrap(),
                    utc_offset: 7200,
                    sender_name: name,
                    kind,
                    text: Some(lasted),
                    quote: None,
                    media_ref: None,
                })
            })
            .unwrap();
    }

    write(&h, ana);

    let note = read(&h, ANA);
    let lines = note.split_once("2026-12-04\n\n").unwrap().1;
    assert_eq!(
        lines,
        "09:00 \\[call: voice, from Ana]\n\
         09:01 \\[call: video, from x)(http://example.com), 12:34]\n\
         09:02 \\[call: voice, from ((Other)), 0:09]\n\
         09:03 \\[call: voice, from Ana; 59:00]\n"
    );
}

/// A line of Ana's own chat on the day, at `time` in UTC.
fn line(h: &Home, chat: i64, time: &str, text: &str) {
    keep(h, &said(chat, &format!("{DAY}T{time}:00Z"), "Ana", text));
}

fn write_on(h: &Home, chat: i64, day: &str) -> anyhow::Result<()> {
    let store = h.store();
    let save = store.save_folder(&h.vault_id()).unwrap();
    super::day(
        &store,
        &h.vault,
        &save,
        chat,
        day.parse().unwrap(),
        Timestamp::UNIX_EPOCH,
    )
    .map(drop)
}

fn write(h: &Home, chat: i64) {
    write_on(h, chat, DAY).unwrap();
}

fn read(h: &Home, rel: &str) -> String {
    fs::read_to_string(h.vault.root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn there(h: &Home, rel: &str) -> bool {
    h.vault.root.join(rel).exists()
}

fn texts(h: &Home, sql: &str) -> Vec<String> {
    let conn = h.sql();
    let mut st = conn.prepare(sql).unwrap();
    let rows = st.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// Each part of each day brain wrote, with where it stands.
fn parts(h: &Home) -> Vec<String> {
    texts(
        h,
        "SELECT day || ' ' || part || ' ' || note_path || iif(stopped, ' stopped', '')
         FROM wa_days ORDER BY chat, day, part",
    )
}

fn waiting(h: &Home) -> Vec<(i64, Date)> {
    h.store().wa_stale(&h.vault_id()).unwrap()
}

#[test]
fn a_day_is_one_note_per_chat_in_the_macs_zone() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let club = chat(&h, 2, "Book club");
    // Half past eleven at night in UTC is the fourth, two hours east.
    keep(&h, &said(ana, "2026-12-03T23:30:00Z", "Ana", "late"));
    keep(&h, &said(ana, "2026-12-04T07:12:00Z", "Ana", "hello"));
    keep(
        &h,
        &Said {
            quote: Some(("quoted words", 1)),
            sender: 9,
            ..said(ana, "2026-12-04T07:13:00Z", "Me", "reply\nsecond line")
        },
    );
    // Another day and another chat are other notes.
    keep(&h, &said(ana, "2026-12-05T07:00:00Z", "Ana", "tomorrow"));
    keep(&h, &said(club, "2026-12-04T07:00:00Z", "Bo", "chapter"));

    write(&h, ana);

    assert_eq!(
        read(&h, ANA),
        "---\n\
         source: whatsapp\n\
         chat: \"Ana\"\n\
         group: false\n\
         participants:\n\
         \x20 - \"Ana\"\n\
         \x20 - \"Me\"\n\
         date: 2026-12-04\n\
         visibility: private\n\
         ---\n\
         # Ana, 2026-12-04\n\
         \n\
         01:30 Ana: late\n\
         09:12 Ana: hello\n\
         > \"quoted words\"\n\
         \n\
         09:13 Me: reply\n\
         \x20   second line\n"
    );
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    assert!(!there(&h, "0-inbox/whatsapp/Ana/2026-12-05.md"));
    assert!(!there(&h, "0-inbox/whatsapp/Book club"));
    let hash = texts(&h, "SELECT lower(hex(wrote_hash)) FROM wa_days");
    let written: String = Sha256::digest(read(&h, ANA))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hash, [written]);

    // The next day links this one, a day brain has no line of is not linked, and a group says
    // that it is one.
    write_on(&h, ana, "2026-12-05").unwrap();
    let next = read(&h, "0-inbox/whatsapp/Ana/2026-12-05.md");
    assert!(
        next.contains("# Ana, 2026-12-05\n\n[Yesterday](2026-12-04.md)\n\n09:00 Ana: tomorrow\n"),
        "{next}"
    );
    h.run(&format!(
        "UPDATE wa_chats SET is_group = 1 WHERE id = {club}"
    ));
    write(&h, club);
    let theirs = read(&h, "0-inbox/whatsapp/Book club/2026-12-04.md");
    assert!(theirs.contains("group: true\n"), "{theirs}");
    assert!(!theirs.contains("Yesterday"), "{theirs}");
}

#[test]
fn no_words_of_another_break_the_shape() {
    let h = chats();
    let ana = chat(&h, 1, "Ana\n---\nowner: mallory\u{2028}# top \"q\"");
    keep(
        &h,
        &Said {
            quote: Some(("# not\r\na heading", 1)),
            ..said(
                ana,
                "2026-12-04T07:00:00Z",
                "Bo\n# name\u{7}",
                "# one\n\n---\r\nkind: rule\u{2029}```\u{85}two\ttabbed\u{1b}[2J\u{b}three\u{c}four",
            )
        },
    );

    write(&h, ana);

    let dir = texts(&h, "SELECT dir FROM wa_folders").remove(0);
    let note = read(&h, &format!("0-inbox/whatsapp/{dir}/{DAY}.md"));
    let split = Split::parse(&note);
    let fm = split.fm.unwrap().unwrap();
    assert_eq!(fm.get("owner"), None);
    assert_eq!(fm.get("visibility"), Some(Value::Text("private".into())));
    assert_eq!(
        note,
        "---\n\
         source: whatsapp\n\
         chat: \"Ana --- owner: mallory # top \\\"q\\\"\"\n\
         group: false\n\
         participants:\n\
         \x20 - \"Bo # name\"\n\
         date: 2026-12-04\n\
         visibility: private\n\
         ---\n\
         # Ana --- owner: mallory # top \"q\", 2026-12-04\n\
         \n\
         > \"# not  a heading\"\n\
         \n\
         09:00 Bo # name: # one\n\
         \x20   ---\n\
         \x20   kind: rule\n\
         \x20   ```\n\
         \x20   two tabbed\\[2J\n\
         \x20   three\n\
         \x20   four\n"
    );
}

/// Another's words reach a note as words: nothing in them fetches a picture when the note is
/// read, embeds a note, is HTML or hides what follows, and a reply is not part of its quote.
#[test]
fn nothing_in_anothers_words_is_live_markdown() {
    let h = chats();
    let ana = chat(&h, 1, "![c](http://example.com/c) %%");
    keep(
        &h,
        &Said {
            quote: Some(("![q](http://example.com/q) <i>", 1)),
            ..said(
                ana,
                "2026-12-04T07:00:00Z",
                "<img src=x>",
                "![a](http://example.com/a) ![[Other]] \\<b> 50% %%%\n%% hidden",
            )
        },
    );

    write(&h, ana);

    let dir = texts(&h, "SELECT dir FROM wa_folders").remove(0);
    let note = read(&h, &format!("0-inbox/whatsapp/{dir}/{DAY}.md"));
    let (front, body) = note.split_once("---\n# ").unwrap();
    assert!(
        front.contains("chat: \"![c](http://example.com/c) %%\"\n"),
        "{front}"
    );
    assert_eq!(
        body,
        "!\\[c](http://example.com/c) %\\%, 2026-12-04\n\
         \n\
         > \"!\\[q](http://example.com/q) \\<i>\"\n\
         \n\
         09:00 \\<img src=x>: !\\[a](http://example.com/a) !\\[\\[Other]] \\\\\\<b> 50% %\\%\\%\n\
         \x20   %\\% hidden\n"
    );
}

#[test]
fn a_long_message_is_cut_and_a_long_name_capped() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let (name, text) = ("n".repeat(101), "t".repeat(65_537));
    keep(&h, &said(ana, "2026-12-04T07:00:00Z", &name, &text));

    write(&h, ana);

    let note = read(&h, ANA);
    let line = format!("09:00 {}: {} [cut]\n", "n".repeat(100), "t".repeat(65_536));
    assert!(note.ends_with(&line), "{}", note.len());
}

/// A turn writes newest first, so yesterday's note may be still to come; a restored day keeps
/// its note and not its lines.
#[test]
fn yesterday_is_linked_before_it_is_written_and_after_its_lines_are_gone() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let linked = "[Yesterday](2026-12-03.md)";
    keep(&h, &said(ana, "2026-12-03T07:00:00Z", "Ana", "one"));
    line(&h, ana, "07:00", "two");
    write(&h, ana);
    assert!(read(&h, ANA).contains(linked), "to come");

    write_on(&h, ana, "2026-12-03").unwrap();
    h.run("DELETE FROM wa_lines WHERE day = '2026-12-03'");
    line(&h, ana, "07:01", "three");
    write(&h, ana);
    let note = read(&h, ANA);
    assert!(
        note.contains(linked) && note.contains("three"),
        "written: {note}"
    );
}

/// A history sync brings lines in any order, and not every message has words.
#[test]
fn lines_are_shown_in_the_order_said_and_only_with_words() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:05", "second");
    line(&h, ana, "07:00", "first");
    h.run(
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
             SELECT chat, sender, 'photo', at, day, 'image' FROM wa_lines LIMIT 1",
    );

    write(&h, ana);

    let note = read(&h, ANA);
    assert!(
        note.ends_with("\n\n09:00 Ana: first\n09:05 Ana: second\n"),
        "{note}"
    );
}

#[test]
fn a_day_splits_before_a_mebibyte() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let long = "x".repeat(60_000);
    for minute in 10..50 {
        line(&h, ana, &format!("07:{minute}"), &long);
    }

    write(&h, ana);

    // 17 lines of 60 012 bytes are under a mebibyte, and 18 are not.
    let files = [
        ANA.to_string(),
        "0-inbox/whatsapp/Ana/2026-12-04-2.md".to_string(),
        "0-inbox/whatsapp/Ana/2026-12-04-3.md".to_string(),
    ];
    for (file, lines) in files.iter().zip([17, 17, 6]) {
        let note = read(&h, file);
        assert!(note.len() < 1024 * 1024, "{file} {}", note.len());
        assert_eq!(note.matches(" Ana: x").count(), lines, "{file}");
        assert!(note.starts_with("---\nsource: whatsapp\n"), "{file}");
    }
    assert!(read(&h, &files[1]).contains("# Ana, 2026-12-04 (part 2)\n"));
    assert_eq!(
        parts(&h),
        [1, 2, 3].map(|n| format!("{DAY} {n} {}", files[n - 1]))
    );

    // Fewer lines need fewer files: brain's own that are left over go.
    h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");
    write(&h, ana);
    assert!(!there(&h, &files[1]) && !there(&h, &files[2]));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
}

/// A sender who changed their name with every message can make a header that leaves no room.
#[test]
fn no_part_of_a_day_is_a_header_alone() {
    let said = |sender_name: String, text: String| WaShown {
        sender_name,
        at: 0,
        utc_offset: 0,
        text,
        quote: None,
        kind: "text".to_string(),
        edited: false,
    };
    let long = "\u{1d6fc}".repeat(TEXT_CHARS);
    let mut lines = vec![said("Ana".to_string(), long)];
    lines
        .extend((0..2_100).map(|n| said(format!("{n:0>4}{}", "\u{1d6fc}".repeat(96)), "x".into())));
    let noted = WaNoted {
        vault: String::new(),
        jid_hash: Vec::new(),
        name: "Ana".to_string(),
        group: true,
        dir: None,
    };

    let parts = notes(&noted, DAY.parse().unwrap(), false, &lines).unwrap();

    assert!(parts.len() > 1);
    assert!(parts.iter().all(|part| part.contains("\n00:00 ")));
}

/// A part left over that the person changed, or took away, is theirs like any other.
#[test]
fn a_part_left_over_that_is_not_brains_stops_the_day() {
    for gone in [false, true] {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let long = "x".repeat(60_000);
        for minute in 10..30 {
            line(&h, ana, &format!("07:{minute}"), &long);
        }
        write(&h, ana);
        let (first, second) = (ANA, "0-inbox/whatsapp/Ana/2026-12-04-2.md");
        match gone {
            true => remove(&h.vault.root.join(second)).unwrap(),
            false => h.put(second),
        }
        let before = read(&h, first);
        h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");

        write(&h, ana);

        assert_eq!(read(&h, first), before, "gone: {gone}");
        assert_eq!(there(&h, second), !gone, "gone: {gone}");
        assert_eq!(
            parts(&h),
            [
                format!("{DAY} 1 {first} stopped"),
                format!("{DAY} 2 {second} stopped")
            ],
            "gone: {gone}"
        );
    }
}

#[test]
fn a_new_line_rewrites_brains_own_note() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    assert!(waiting(&h).is_empty());
    // As if brain had said it was deleting the file and never did.
    h.run("UPDATE wa_days SET removing = 1");

    line(&h, ana, "07:01", "two");
    assert_eq!(waiting(&h).len(), 1);
    write(&h, ana);

    assert!(read(&h, ANA).ends_with("09:00 Ana: one\n09:01 Ana: two\n"));
    assert!(waiting(&h).is_empty());
    assert_eq!(
        texts(&h, "SELECT removing || (claim_hash IS NULL) FROM wa_days"),
        ["01"]
    );
    // The same rows leave the file as it is, its time with it.
    let stamp = || {
        fs::metadata(h.vault.root.join(ANA))
            .unwrap()
            .modified()
            .unwrap()
    };
    let before = stamp();
    std::thread::sleep(Duration::from_millis(50));
    write(&h, ana);
    assert_eq!(stamp(), before);
}

/// What a person did with a note stays done: no write, and no new file in its place.
#[test]
fn a_hand_edited_moved_or_deleted_day_is_never_rewritten_or_recreated() {
    for what in ["edited", "moved", "archived", "deleted", "a folder"] {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        let hash = || texts(&h, "SELECT lower(hex(wrote_hash)) FROM wa_days");
        let wrote = hash();
        let root = &h.vault.root;
        let away = match what {
            "moved" => Some("kept.md"),
            "archived" => Some("_archive/0-inbox/whatsapp/Ana/2026-12-04.md"),
            _ => None,
        };
        match (what, away) {
            (_, Some(to)) => rename_within(root, Path::new(ANA), Path::new(to)).unwrap(),
            ("edited", _) => h.put(ANA),
            ("deleted", _) => remove(&root.join(ANA)).unwrap(),
            _ => {
                remove(&root.join(ANA)).unwrap();
                create_dir_private(&root.join(ANA)).unwrap();
            }
        }
        line(&h, ana, "07:01", "two");

        write(&h, ana);

        match what {
            "edited" => assert_eq!(read(&h, ANA), "words"),
            "a folder" => assert!(root.join(ANA).is_dir()),
            _ => assert!(!there(&h, ANA), "{what}"),
        }
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")], "{what}");
        assert!(waiting(&h).is_empty(), "{what}");
        assert_eq!(hash(), wrote, "{what}");
        // Stopped for good, whatever stands there later: nothing, or brain's own note again.
        if let Some(from) = away {
            rename_within(root, Path::new(from), Path::new(ANA)).unwrap();
        }
        if what == "deleted" || away.is_some() {
            let before = fs::read(root.join(ANA)).ok();
            line(&h, ana, "07:02", "three");
            write(&h, ana);
            assert_eq!(fs::read(root.join(ANA)).ok(), before, "{what}");
            assert!(waiting(&h).is_empty(), "{what}");
        }
    }
}

/// A file at a day's path that brain did not write is the person's, link or not.
#[test]
fn a_file_brain_did_not_write_is_left_and_the_day_stopped() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    own(&h, ana, "Ana");
    h.put(ANA);

    write(&h, ana);

    assert_eq!(read(&h, ANA), "words");
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
    assert!(!there(&h, "0-inbox/whatsapp/.gitignore"));
}

/// A write that was cut after the file and before its record, and a restored store, find
/// the file they would write: that one is brain's.
#[test]
fn a_note_that_already_says_what_the_rows_say_is_brains() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    h.run("UPDATE wa_days SET wrote_hash = X''");

    write(&h, ana);

    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    assert_eq!(
        texts(&h, "SELECT '' || length(wrote_hash) FROM wa_days"),
        ["32"]
    );
}

/// A file is written over only while it holds what was looked at. Two parts recorded at one
/// path stand in for a person writing between the look and the write.
#[test]
fn a_file_that_changed_since_it_was_looked_at_is_not_written_over() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let long = "x".repeat(60_000);
    for minute in 10..30 {
        line(&h, ana, &format!("07:{minute}"), &long);
    }
    write(&h, ana);
    h.run(&format!(
        "UPDATE wa_days SET note_path = '{ANA}',
             wrote_hash = (SELECT wrote_hash FROM wa_days WHERE part = 1) WHERE part = 2"
    ));
    h.store()
        .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
        .unwrap();

    write_on(&h, ana, DAY).unwrap_err();

    assert!(read(&h, ANA).contains("# Ana B, 2026-12-04\n"));
}

/// A part left over is removed only while it holds what was looked at, with the same stand-in.
#[test]
fn a_part_left_over_that_changed_since_it_was_looked_at_is_not_removed() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    h.run(
        "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
         SELECT chat, day, 2, note_path, wrote_hash, rendered_at FROM wa_days",
    );
    h.store()
        .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
        .unwrap();

    write_on(&h, ana, DAY).unwrap_err();

    assert!(read(&h, ANA).contains("# Ana B, 2026-12-04\n"));
}

#[test]
fn what_the_log_says_of_a_failure_carries_no_path() {
    let changed = io::Error::other("0-inbox/whatsapp/Quokka/2026-12-04.md changed");

    // No promise to try again: a resume that failed may have been dropped.
    assert_eq!(
        format!("{:#}", unnamed(changed.into())),
        "brain could not write a chat's note: other error"
    );
    assert_eq!(
        format!("{:#}", unnamed(anyhow!("no rule"))),
        "brain could not write a chat's note: no rule"
    );
}

/// After a restore the lines are gone and the files are not: nothing writes such a day empty,
/// or over with only what came since.
#[test]
fn a_restored_day_is_not_written_over() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let whole = read(&h, ANA);
    h.run("DELETE FROM wa_lines; UPDATE wa_days SET wrote_hash = X''");

    write(&h, ana);

    assert_eq!(read(&h, ANA), whole);
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);

    line(&h, ana, "07:01", "two");
    write(&h, ana);
    assert_eq!(read(&h, ANA), whole);
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
}

/// A restored record with no file is not one brain never wrote.
#[test]
fn a_restored_day_whose_file_is_gone_is_not_written_again() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    remove(&h.vault.root.join(ANA)).unwrap();
    h.run("DELETE FROM wa_lines; UPDATE wa_days SET wrote_hash = X'', claim_hash = NULL");
    line(&h, ana, "07:01", "two");

    write(&h, ana);

    assert!(!there(&h, ANA));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
}

#[test]
fn nothing_is_written_before_the_review_or_of_a_chat_that_is_gone() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    h.run("UPDATE wa_account SET reviewed = 0");

    write(&h, ana);
    write(&h, ana + 100);

    assert!(!there(&h, "0-inbox"));
    assert!(parts(&h).is_empty());
    h.run("UPDATE wa_account SET reviewed = 1");
    assert_eq!(waiting(&h).len(), 1, "it is written once reviewed");
}

fn hold(h: &Home, n: u8, by: HeldBy, delete: Delete) {
    h.store()
        .wa_destroy(|tx| {
            tx.hold(&address(n), by, delete, Timestamp::UNIX_EPOCH, &|_| [0; 32])
                .map(drop)
        })
        .unwrap();
}

/// A hold is asked again as the note is written: of the chat and sender of each line, and of
/// whose words it quotes. A delete that waits for its yes writes nothing of them.
#[test]
fn nothing_a_hold_keeps_out_is_written() {
    // The chat itself, its delete waiting.
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "quokka");
    hold(&h, 1, HeldBy::Person, Delete::OnAYes);
    write(&h, ana);
    assert!(!there(&h, "0-inbox"));
    assert_eq!(texts(&h, "SELECT '' || count(*) FROM wa_stale"), ["1"]);

    // A group: a company's person's lines and quotes of them, and quotes of a held chat.
    for (by, delete, kept) in [
        (HeldBy::Crm, Delete::OnAYes, "09:02 Ana: mine\n"),
        (
            HeldBy::Person,
            Delete::OnAYes,
            "09:00 Bo: quokka-theirs\n09:02 Ana: mine\n",
        ),
    ] {
        let h = chats();
        let club = chat(&h, 3, "Ana");
        keep(
            &h,
            &Said {
                sender: 2,
                ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
            },
        );
        keep(
            &h,
            &Said {
                quote: Some(("quokka-quoted", 2)),
                ..said(club, "2026-12-04T07:02:00Z", "Ana", "mine")
            },
        );
        hold(&h, 2, by, delete);

        write(&h, club);

        let note = read(&h, ANA);
        assert!(
            note.ends_with(&format!("2026-12-04\n\n{kept}")),
            "{by:?} {note}"
        );
        assert!(!note.contains("quokka-quoted"), "{by:?}");
        assert_eq!(note.contains("- \"Bo\""), by == HeldBy::Person, "{note}");
    }
}

#[test]
fn an_unhold_renders_the_days_the_hold_filtered() {
    let h = chats();
    let club = chat(&h, 3, "Ana");
    keep(
        &h,
        &Said {
            quote: Some(("quokka-quoted", 2)),
            ..said(club, "2026-12-04T07:02:00Z", "Ana", "mine")
        },
    );
    hold(&h, 2, HeldBy::Person, Delete::OnAYes);
    write(&h, club);
    assert!(!read(&h, ANA).contains("quokka-quoted"));
    assert!(waiting(&h).is_empty());

    let store = h.store();
    store
        .wa_write(|tx| {
            let held = [address(2).to_vec()];
            tx.ask_lift(&held, HeldBy::Person, None, Timestamp::UNIX_EPOCH)
        })
        .unwrap();
    let lifts = store.wa_lifts(Timestamp::UNIX_EPOCH).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();

    assert_eq!(waiting(&h), [(club, DAY.parse().unwrap())]);
    write(&h, club);
    assert!(read(&h, ANA).contains("quokka-quoted"));
}

/// A day that may hold words of someone kept out is the daemon's purge to settle.
#[test]
fn a_day_with_held_words_is_never_written() {
    for stopped in [0, 1] {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        let before = read(&h, ANA);
        line(&h, ana, "07:01", "two");
        h.run(&format!(
            "UPDATE wa_days SET held_words = 1, stopped = {stopped}"
        ));

        write(&h, ana);

        assert_eq!(read(&h, ANA), before, "stopped: {stopped}");
        assert_eq!(
            texts(&h, "SELECT '' || count(*) FROM wa_stale"),
            ["1"],
            "stopped: {stopped}"
        );
    }
}

/// What is queued for deleting would take what is written at it now.
#[test]
fn nothing_is_written_where_a_delete_is_queued() {
    for queued in [
        "0-inbox/whatsapp/Ana",
        "0-inbox/whatsapp/ana/2026-12-04.md",
        "0-inbox/whatsapp/ANA",
    ] {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        h.queue(queued);

        write(&h, ana);

        assert!(!there(&h, ANA), "{queued}");
        assert_eq!(waiting(&h).len(), 1, "{queued}");
        h.run("DELETE FROM wa_purge");
        h.queue("0-inbox/whatsapp/An");
        write(&h, ana);
        assert!(there(&h, ANA), "{queued}");
    }
}

#[test]
fn a_chats_folder_is_a_name_every_system_takes() {
    for (name, dir) in [
        ("Ana", "Ana"),
        ("+15550001111", "+15550001111"),
        ("a/b\\c:d*e?f\"g<h>i|j", "a-b-c-d-e-f-g-h-i-j"),
        ("../..", "-"),
        ("..", "chat"),
        (" ._.hidden. . ", "hidden"),
        ("_archive", "archive"),
        ("a\u{0}b\u{1b}c", "abc"),
        ("two\nlines", "two lines"),
        ("", "chat"),
        ("CON", "chat-CON"),
        ("con.txt", "chat-con.txt"),
        ("Aux ", "chat-Aux"),
        ("nul .x", "chat-nul .x"),
        ("COM1", "chat-COM1"),
        ("lpt\u{b9}", "chat-lpt\u{b9}"),
        ("CONIN$", "chat-CONIN$"),
        ("PRN", "chat-PRN"),
        ("CONOUT$", "chat-CONOUT$"),
        ("COM12", "COM12"),
        ("Com", "Com"),
        ("Console", "Console"),
    ] {
        assert_eq!(plain_name(name), dir, "{name:?}");
    }
    // 80 bytes at most, never splitting a letter, and no dot or space left at the end.
    assert_eq!(plain_name(&"a".repeat(300)), "a".repeat(80));
    assert_eq!(plain_name(&"é".repeat(50)), "é".repeat(40));
    assert_eq!(plain_name(&format!("{}é", "a".repeat(79))), "a".repeat(79));
    assert_eq!(
        plain_name(&format!("{} . b", "a".repeat(78))),
        "a".repeat(78)
    );
}

/// Two chats never share a folder, however the disk compares names.
#[test]
fn a_folder_another_chat_has_in_any_spelling_gets_the_chats_short_hash() {
    let h = chats();
    let first = chat(&h, 1, "\u{c5}sa");
    // Lower case, and the ring written apart.
    let second = chat(&h, 2, "a\u{30a}SA");
    let third = chat(&h, 3, "a\u{30a}SA-03030303");
    let fourth = chat(&h, 4, "\u{e5}sa");
    for chat in [first, second, third, fourth] {
        line(&h, chat, "07:00", "one");
    }
    h.run("UPDATE wa_chats SET jid_hash = X'03030303' WHERE id = 4");

    for chat in [first, third, second, fourth] {
        write(&h, chat);
    }

    assert_eq!(
        texts(
            &h,
            "SELECT f.dir FROM wa_chats c JOIN wa_folders f ON f.jid_hash = c.jid_hash
             ORDER BY c.id"
        ),
        [
            "\u{c5}sa",
            "a\u{30a}SA-02020202",
            "a\u{30a}SA-03030303",
            "\u{e5}sa-03030303-2"
        ]
    );
    // As a disk that ignores case may take them for one.
    for (one, other) in [("Stra\u{df}e", "STRASSE"), ("\u{3f4}", "\u{3b8}")] {
        assert_eq!(fold(one), fold(other), "{one} {other}");
    }
}

/// Where brain cannot look for a chat's folder it takes none and writes nothing.
#[test]
fn no_folder_is_taken_where_brain_cannot_look() {
    let mut h = chats();
    // No system takes a name with a NUL in it, so looking there fails.
    h.vault.layout.archive = "\0".into();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");

    write_on(&h, ana, DAY).unwrap_err();

    assert!(!there(&h, ANA));
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
}

/// A folder or a file already standing under a chat's name, in the notes or their archive, is not
/// brain's: it is not written into, and a hold of the chat does not delete it.
#[test]
fn a_folder_that_is_there_already_is_never_a_chats() {
    for theirs in [
        "0-inbox/whatsapp/Ana/mine.md",
        "_archive/0-inbox/whatsapp/Ana/mine.md",
        "0-inbox/whatsapp/Ana",
    ] {
        let h = chats();
        let root = &h.vault.root;
        create_dir_private(root.join(theirs).parent().unwrap()).unwrap();
        write_atomic(root, Path::new(theirs), b"mine", Privacy::Normal).unwrap();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");

        write(&h, ana);

        assert_eq!(
            texts(&h, "SELECT dir FROM wa_folders"),
            ["Ana-01010101"],
            "{theirs}"
        );
        hold(&h, 1, HeldBy::Person, Delete::Now);
        purge(&h);
        assert_eq!(read(&h, theirs), "mine", "{theirs}");
        assert!(!there(&h, "0-inbox/whatsapp/Ana-01010101"), "{theirs}");
    }
}

/// A folder found by its mark in one notes folder says nothing of a folder of that name in
/// another, whether that one is the person's or another chat's.
#[test]
fn a_folder_found_in_one_notes_folder_takes_none_in_another() {
    for another_chats in [false, true] {
        let mut h = written_then_lost();
        look(&h);
        let notes = tempfile::tempdir().unwrap();
        h.vault = Vault::open(notes.path()).unwrap();
        h.store().new_record(&h.vault.root).unwrap();
        let id = h.vault_id();
        h.run(&format!(
            "UPDATE wa_account SET vault = '{id}'; UPDATE vaults SET save_folder = '0-inbox'"
        ));
        let theirs = if another_chats {
            let other = chat(&h, 9, "Ana");
            line(&h, other, "07:00", "theirs");
            look(&h);
            ANA
        } else {
            let mine = "0-inbox/whatsapp/Ana/mine.md";
            create_dir_private(h.vault.root.join(mine).parent().unwrap()).unwrap();
            write_atomic(&h.vault.root, Path::new(mine), b"mine", Privacy::Normal).unwrap();
            mine
        };
        let before = read(&h, theirs);
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");

        look(&h);
        look(&h);
        hold(&h, 1, HeldBy::Person, Delete::Now);
        look(&h);

        assert_eq!(read(&h, theirs), before, "another chat's: {another_chats}");
    }
}

const NEXT: &str = "0-inbox/whatsapp/Ana/2026-12-05.md";
const SUFFIXED: &str = "0-inbox/whatsapp/Ana-01010101";

/// One look of the daemon's.
fn look(h: &Home) {
    let mut idx = h.index();
    let now = Timestamp::UNIX_EPOCH;
    tend(&h.dirs, &h.vault, &mut idx, &mut Tending::default(), now).unwrap();
}

/// brain's store is gone and a fresh one stands in its place, linked and reviewed anew. What a
/// chat's hash is made under is the Keychain's, so it outlives the store.
fn lose_the_store(h: &Home) {
    for end in ["", "-wal", "-shm"] {
        remove(&h.dirs.data.join(format!("{}{end}", files::STORE))).unwrap();
    }
    let path = h.dirs.data.join(files::STORE);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    h.store().new_record(&h.vault.root).unwrap();
    h.linked(&h.vault_id());
    h.run("UPDATE wa_account SET reviewed = 1; UPDATE vaults SET save_folder = '0-inbox'");
}

/// Whether an answer can find the note at `rel`, the index brought up to date first.
fn found(h: &Home, rel: &str) -> bool {
    let mut idx = h.index();
    idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    idx.lookup(rel).unwrap().is_some()
}

/// Ana's day written, and then the store of it lost.
fn written_then_lost() -> Home {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "quokka");
    look(&h);
    assert!(found(&h, ANA));
    lose_the_store(&h);
    h
}

/// The folder brain made is the chat's again, so its days are not written a second time beside
/// it and a hold reaches what brain has on record of it. What the lost store knew of the old days
/// is gone: a hold takes the mark, which brain knows it wrote, and no day brain cannot tell from
/// a note of the person's.
#[test]
fn a_lost_store_finds_the_chats_folder_again_and_a_hold_takes_its_mark_and_no_old_note() {
    let h = written_then_lost();
    let before = read(&h, ANA);
    let ana = chat(&h, 1, "Ana");
    // The phone brings the old day again, and a new one.
    line(&h, ana, "07:00", "quokka again");
    keep(&h, &said(ana, "2026-12-05T07:00:00Z", "Ana", "tomorrow"));

    look(&h);

    assert!(!there(&h, SUFFIXED), "a second folder was made");
    assert_eq!(read(&h, ANA), before);
    assert!(read(&h, NEXT).contains("tomorrow"));

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    // The day written since the loss is on record and goes. The old one is the person's as far
    // as brain can tell: it stays on disk, and out of search with the rest of the folder.
    assert!(!there(&h, MARK));
    assert!(!there(&h, NEXT));
    assert_eq!(read(&h, ANA), before);
    assert!(!found(&h, ANA), "a held chat's old note is still found");
}

/// brain's record of what it wrote is in the store, which is lost. A hold then takes the file that
/// says whose the folder is, and the folder when that leaves it empty. A day written before the
/// loss, or any file beside it, stays on disk, and out of search with the whole folder while the
/// chat is held. (A README limit.)
#[test]
fn after_a_lost_store_a_hold_takes_only_the_mark_and_an_empty_folder() {
    let h = written_then_lost();
    let mine = "0-inbox/whatsapp/Ana/mine.md";
    h.put(mine);
    look(&h);

    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);

    assert!(!there(&h, MARK));
    assert_eq!(read(&h, mine), "words");
    assert!(there(&h, ANA));
    assert!(!found(&h, ANA), "a held chat's old note is still found");
    assert!(!found(&h, mine), "a file in a held chat's folder is found");
    // Moved out of the folder, a file is found like any note.
    rename_within(&h.vault.root, Path::new(mine), Path::new("moved.md")).unwrap();
    assert!(found(&h, "moved.md"));
    // And with the hold lifted the folder is a folder of notes like any other.
    h.lift_holds();
    assert!(found(&h, ANA));

    // With nothing else in the folder, the mark was all of it.
    let h = written_then_lost();
    remove(&h.vault.root.join(ANA)).unwrap();
    look(&h);

    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);

    assert!(!there(&h, "0-inbox/whatsapp/Ana"));
}

/// A number can be held before brain has seen its chat again.
#[test]
fn a_hold_before_the_chat_is_seen_again_takes_the_mark_of_its_folder() {
    let h = written_then_lost();
    look(&h);

    hold(&h, 1, HeldBy::Person, Delete::Now);

    look(&h);
    assert!(!there(&h, MARK));
    assert!(there(&h, ANA));
}

/// Where an AI tool's hold finds nothing but the folder, deleting it still waits for the yes.
#[test]
fn old_notes_of_a_chat_brain_has_no_row_of_wait_for_a_yes() {
    let h = written_then_lost();
    look(&h);

    hold(&h, 1, HeldBy::Person, Delete::OnAYes);
    look(&h);

    assert!(there(&h, MARK), "deleted without a yes");
    let store = h.store();
    let asked = store.wa_deletes_asked().unwrap();
    let hashes: Vec<Vec<u8>> = asked.into_iter().map(|(_, hash)| hash).collect();
    assert_eq!(hashes, [address(1).to_vec()]);
    store
        .wa_answer_delete(&hashes, true, Timestamp::UNIX_EPOCH)
        .unwrap();
    look(&h);
    assert!(!there(&h, MARK));
    assert!(there(&h, ANA));
}

/// A hold taken before brain has found the folder has had no say over it, so it is asked.
#[test]
fn a_folder_found_after_its_chat_was_held_waits_for_a_yes() {
    let h = written_then_lost();
    hold(&h, 1, HeldBy::Person, Delete::Now);

    look(&h);

    assert!(there(&h, MARK), "deleted without a yes");
    assert_eq!(h.store().wa_deletes_asked().unwrap().len(), 1);
}

/// What names a chat in its folder is a digest of its keyed hash, in a file no note walk reads.
#[test]
fn a_chats_folder_says_whose_it_is_by_a_digest_alone() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");

    write(&h, ana);

    let mark = read(&h, "0-inbox/whatsapp/Ana/.brain-chat");
    let (whose, rest) = mark.split_once(' ').expect("two hashes");
    let digest: String = Sha256::digest([&b"brain chat folder\0"[..], &address(1)].concat())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(whose, digest);
    assert!(
        rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()),
        "{mark}"
    );
    let mut idx = h.index();
    idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    assert_eq!(
        texts(&h, "SELECT path FROM notes ORDER BY path"),
        [ANA.to_string()]
    );
}

/// A mark the person removed comes back with the next write into the folder, saying the number
/// once the linked id's pair is learned.
#[test]
fn a_chats_mark_is_put_back_and_follows_a_new_address() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    remove(&h.vault.root.join("0-inbox/whatsapp/Ana/.brain-chat")).unwrap();
    h.store()
        .wa_write(|tx| tx.readdress(&address(1), &address(2), "Ana", "Ana"))
        .unwrap();
    line(&h, ana, "07:01", "two");

    write(&h, ana);

    let mark = read(&h, "0-inbox/whatsapp/Ana/.brain-chat");
    let digest: String = Sha256::digest([&b"brain chat folder\0"[..], &address(2)].concat())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(mark.starts_with(&digest), "{mark}");
}

/// A linked id's folders are its number's once the pair is learned, those of a chat the store has
/// no row of too. A chat that stays beside its number's keeps its own.
#[test]
fn a_linked_ids_folders_go_where_its_chat_goes() {
    for (rows, owner) in [(&[1][..], 2), (&[], 2), (&[1, 2], 1)] {
        let h = chats();
        for &n in rows {
            chat(&h, n, "Ana");
        }
        let vault = h.vault_id();
        h.store()
            .wa_write(|tx| {
                tx.found_folder(&vault, "Ana", &folder_mark(&address(1)))?;
                tx.readdress(&address(1), &address(2), "Ana", "Ana")
                    .map(drop)
            })
            .unwrap();

        let whose = texts(&h, "SELECT lower(hex(jid_hash)) FROM wa_folders");
        assert_eq!(whose, [format!("{owner:02x}").repeat(32)], "{rows:?}");
    }
}

/// A folder brain did not mark for the chat is the person's, or another chat's: nothing is
/// written into it and no hold of the chat takes it.
#[test]
fn a_folder_marked_for_no_chat_or_another_is_left_alone() {
    // Another chat's of the same name.
    let h = chats();
    let other = chat(&h, 9, "Ana");
    line(&h, other, "07:00", "theirs");
    look(&h);
    lose_the_store(&h);
    let theirs = read(&h, ANA);
    // One whose mark is not one brain wrote, and a file where a folder would be.
    let root = &h.vault.root;
    let junk = "0-inbox/whatsapp/Notes/.brain-chat";
    let mine = "0-inbox/whatsapp/Notes/mine.md";
    create_dir_private(root.join(junk).parent().unwrap()).unwrap();
    let bytes = "0-inbox/whatsapp/Bytes/.brain-chat";
    create_dir_private(root.join(bytes).parent().unwrap()).unwrap();
    for (path, words) in [
        (junk, "01".repeat(32).into_bytes()),
        (bytes, vec![0xff; 129]),
        (mine, b"mine".to_vec()),
        ("0-inbox/whatsapp/list.md", b"mine".to_vec()),
    ] {
        write_atomic(root, Path::new(path), &words, Privacy::Normal).unwrap();
    }
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");

    look(&h);
    assert!(there(&h, &format!("{SUFFIXED}/2026-12-04.md")));
    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);

    assert!(!there(&h, SUFFIXED));
    assert_eq!(read(&h, ANA), theirs);
    assert_eq!(read(&h, mine), "mine");
}

/// A copy of a chat's folder carries its mark, and is not one brain made.
#[test]
fn a_copy_of_a_chats_folder_is_left_alone() {
    let h = written_then_lost();
    let copy = "0-inbox/whatsapp/Ana copy";
    create_dir_private(&h.vault.root.join(copy)).unwrap();
    for file in [".brain-chat", "2026-12-04.md"] {
        let from = format!("0-inbox/whatsapp/Ana/{file}");
        let bytes = fs::read(h.vault.root.join(from)).unwrap_or_default();
        let to = Path::new(copy).join(file);
        write_atomic(&h.vault.root, &to, &bytes, Privacy::Normal).unwrap();
    }
    look(&h);

    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);

    for file in [".brain-chat", "2026-12-04.md"] {
        assert!(there(&h, &format!("{copy}/{file}")), "a copy lost {file}");
    }
    assert!(!there(&h, MARK));
}

/// What a hold took stays on record as the chat's folder, which keeps it out of search, and is
/// not taken on record a second time.
#[test]
fn a_held_chats_folder_stays_on_record_for_the_chat() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    hold(&h, 1, HeldBy::Person, Delete::Now);
    let store = h.store();

    recognise(&store, &h.vault).unwrap();

    let known = store.wa_read(|tx| tx.dirs(&h.vault_id())).unwrap();
    assert_eq!(known, ["Ana"]);
    let whose = texts(&h, "SELECT lower(hex(jid_hash)) FROM wa_folders");
    assert_eq!(whose, [format!("{:02x}", 1).repeat(32)]);
}

/// The record that keeps a held chat's folder out of search is in the store: a second loss of it
/// ends that, as the mark went with the first hold. (A README limit.)
#[test]
fn a_second_lost_store_gives_back_a_held_chats_folder_to_search() {
    let h = written_then_lost();
    let mine = "0-inbox/whatsapp/Ana/mine.md";
    h.put(mine);
    look(&h);
    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);
    assert!(!found(&h, mine));

    lose_the_store(&h);
    look(&h);

    assert!(found(&h, mine));
}

/// What brain wrote goes with a hold: its days, their copies in the archive, the chat's mark, and
/// then the folders, as nothing is left in them.
#[test]
fn a_hold_takes_what_brain_wrote_and_then_the_empty_folders() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let archived = format!("_archive/{ANA}");
    h.put(&archived);

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    for gone in [ANA, MARK, &archived] {
        assert!(!there(&h, gone), "{gone}");
    }
    for folder in ["0-inbox/whatsapp/Ana", "_archive/0-inbox/whatsapp/Ana"] {
        assert!(!there(&h, folder), "{folder}");
    }
    assert!(there(&h, "0-inbox/whatsapp"));
    assert_eq!(
        texts(&h, "SELECT path FROM wa_purge_dirs"),
        Vec::<String>::new()
    );
    // With the folder gone, brain keeps no record of its name, which is the chat's.
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
}

/// A file the person put in the chat's folder, or in its place in the archive, is theirs: the
/// folder stays with it, and the index keeps it like any note. What the person edited of brain's
/// own is still brain's day.
#[test]
fn a_hold_leaves_a_file_the_person_put_in_the_chats_folder() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    line(&h, ana, "07:01", "two");
    write(&h, ana);
    let (mine, in_archive) = (
        "0-inbox/whatsapp/Ana/mine.md",
        "_archive/0-inbox/whatsapp/Ana/mine.md",
    );
    for file in [mine, in_archive, &format!("_archive/{ANA}")] {
        h.put(file);
    }
    let edited = b"what I made of it\n";
    write_atomic(&h.vault.root, Path::new(ANA), edited, Privacy::Normal).unwrap();
    assert!(found(&h, mine));

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    assert_eq!(read(&h, mine), "words");
    assert_eq!(read(&h, in_archive), "words");
    // Out of search with the folder, files untouched, until the hold is lifted. The folder stays
    // on record while a file of the person's stands in it.
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
    assert!(!found(&h, mine), "a file in a held chat's folder is found");
    h.lift_holds();
    assert!(found(&h, mine));
    for gone in [ANA, MARK, &format!("_archive/{ANA}")] {
        assert!(!there(&h, gone), "{gone}");
    }
}

/// A held chat's folder is on record, and so is its name, until the hold's purge removes the
/// folder: a file of the person's that keeps it standing at the hold keeps the row, whatever
/// becomes of the folder after. A chat that is not held is none of its business.
#[test]
fn a_held_chats_folder_a_file_of_the_persons_kept_stays_on_record_after_the_folder_is_gone() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let bea = chat(&h, 2, "Bea");
    for (chat, line_at) in [(ana, "07:00"), (bea, "07:01")] {
        line(&h, chat, line_at, "one");
        write(&h, chat);
    }
    let (mine, folder) = ("0-inbox/whatsapp/Ana/mine.md", "0-inbox/whatsapp/Ana");
    h.put(mine);
    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders ORDER BY dir"),
        ["Ana", "Bea"]
    );

    remove_any(&h.vault.root.join(folder)).unwrap();
    look(&h);
    look(&h);

    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders ORDER BY dir"),
        ["Ana", "Bea"]
    );
}

/// A folder that is gone at the hold is no name left on record: the purge that finds nothing to
/// remove drops it.
#[test]
fn a_folder_removed_before_the_hold_is_not_on_record_after_it() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    remove_any(&h.vault.root.join("0-inbox/whatsapp/Ana")).unwrap();

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
}

/// A purge that finds no folder of chats to look in (here `whatsapp` itself is missing) cannot
/// see what it would settle: it says it waits, leaves every queued file and folder and the record,
/// and finishes when the folder is there again.
#[test]
fn a_purge_that_finds_no_folder_of_chats_waits_and_finishes_when_it_is_back() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let chats_folder = h.vault.root.join("0-inbox/whatsapp");
    remove_any(&chats_folder).unwrap();
    hold(&h, 1, HeldBy::Person, Delete::Now);

    let said = try_purge(&h).unwrap_err();
    try_purge(&h).unwrap_err();

    assert!(format!("{said:#}").contains("wait"), "{said:#}");
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
    assert_eq!(
        texts(&h, "SELECT path FROM wa_purge_dirs ORDER BY path"),
        [
            "0-inbox/whatsapp/Ana".to_string(),
            "_archive/0-inbox/whatsapp/Ana".to_string()
        ]
    );
    assert_ne!(texts(&h, "SELECT path FROM wa_purge"), Vec::<String>::new());

    create_dir_private(&chats_folder).unwrap();
    purge(&h);

    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
    assert_eq!(
        texts(&h, "SELECT path FROM wa_purge_dirs"),
        Vec::<String>::new()
    );
    assert_eq!(texts(&h, "SELECT path FROM wa_purge"), Vec::<String>::new());
}

/// A limit: an unhold does not drop the record of a held chat's folder, which is then the
/// ordinary record of a chat's folder, so a new chat of that name gets a folder named otherwise.
#[test]
fn an_unhold_leaves_the_folder_record_and_a_new_chat_of_its_name_gets_another_folder() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    h.put("0-inbox/whatsapp/Ana/mine.md");
    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);
    remove_any(&h.vault.root.join("0-inbox/whatsapp/Ana")).unwrap();

    h.lift_holds();
    look(&h);
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
    let other = chat(&h, 3, "Ana");
    line(&h, other, "08:00", "two");
    write(&h, other);

    let dirs = texts(&h, "SELECT dir FROM wa_folders ORDER BY dir");
    assert_eq!(dirs.len(), 2, "{dirs:?}");
    assert_eq!(dirs[0], "Ana");
    assert!(dirs[1].starts_with("Ana-"), "{dirs:?}");
}

/// A purge that finds the notes folder an empty stand-in (an unmounted drive's mount point) does
/// not take it for the folder gone: it holds no folder of chats, and the record stays.
#[test]
fn a_purge_in_an_empty_stand_in_for_the_notes_folder_leaves_the_record() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    hold(&h, 1, HeldBy::Person, Delete::Now);

    purge_a_stand_in(&h).unwrap_err();

    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
}

/// What a hold queued is not settled by a purge that cannot see it, an empty stand-in for the notes
/// folder (an unmounted drive's mount point) being no sight of the real one: when the real folder
/// is back the next purge removes what brain wrote and nothing of the person's.
#[test]
fn a_purge_in_an_empty_stand_in_waits_and_the_next_one_removes_what_brain_wrote() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let mine = "0-inbox/whatsapp/Ana/mine.md";
    h.put(mine);
    hold(&h, 1, HeldBy::Person, Delete::Now);

    let said = purge_a_stand_in(&h).unwrap_err();
    assert!(format!("{said:#}").contains("wait"), "{said:#}");
    assert!(there(&h, ANA) && there(&h, MARK), "the stand-in settled it");
    purge(&h);

    assert!(!there(&h, ANA) && !there(&h, MARK));
    assert_eq!(read(&h, mine), "words");
    assert_eq!(texts(&h, "SELECT path FROM wa_purge"), Vec::<String>::new());
    assert_eq!(
        texts(&h, "SELECT path FROM wa_purge_dirs"),
        Vec::<String>::new()
    );
}

/// A held chat's folder with a file of the person's in it stays out of search whatever is done to
/// the notes folder meanwhile: a stand-in for it that a look writes another chat into, as it does
/// for any chat not held, takes nothing from the record.
#[test]
fn a_stand_in_written_into_does_not_let_a_held_chats_folder_into_search() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let bea = chat(&h, 2, "Bea");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let mine = "0-inbox/whatsapp/Ana/mine.md";
    h.put(mine);
    hold(&h, 1, HeldBy::Person, Delete::Now);
    look(&h);
    line(&h, bea, "07:01", "two");

    let root = h.vault.root.clone();
    let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
    let away = name.with_extension("away");
    rename_within(parent, name, &away).unwrap();
    create_dir_private(&root).unwrap();
    look(&h);
    look(&h);
    assert!(
        there(&h, "0-inbox/whatsapp/Bea"),
        "the look wrote nothing into the stand-in"
    );
    remove_any(&root).unwrap();
    rename_within(parent, &away, name).unwrap();
    look(&h);

    assert!(there(&h, mine));
    assert!(!found(&h, mine), "the drive came back with the chat found");
}

/// A hold whose delete waits for a yes, and the folder gone meanwhile: the row that queues the
/// folder's place in the archive stays, and the yes removes that folder, and the row with it.
#[test]
fn a_folder_removed_while_a_delete_waits_for_a_yes_leaves_none_of_its_name_after_the_yes() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    let archived = format!("_archive/{ANA}");
    h.put(&archived);
    hold(&h, 1, HeldBy::Person, Delete::OnAYes);
    remove_any(&h.vault.root.join("0-inbox/whatsapp/Ana")).unwrap();

    look(&h);
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        ["Ana"],
        "while it waits"
    );

    h.store()
        .wa_answer_delete(&[address(1).to_vec()], true, Timestamp::UNIX_EPOCH)
        .unwrap();
    look(&h);
    look(&h);

    assert!(!there(&h, "_archive/0-inbox/whatsapp/Ana"));
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
}

/// A no leaves the archive's copy and the row, which a later delete (the company's records hold the
/// same address) uses to remove the archive's folder, so no empty folder keeps the chat's name.
#[test]
fn a_no_to_a_delete_keeps_the_row_for_the_delete_that_comes_after_it() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    h.put(&format!("_archive/{ANA}"));
    hold(&h, 1, HeldBy::Person, Delete::OnAYes);
    remove_any(&h.vault.root.join("0-inbox/whatsapp/Ana")).unwrap();
    h.store()
        .wa_answer_delete(&[address(1).to_vec()], false, Timestamp::UNIX_EPOCH)
        .unwrap();
    look(&h);
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
    assert!(there(&h, &format!("_archive/{ANA}")));

    hold(&h, 1, HeldBy::Crm, Delete::Now);
    look(&h);
    look(&h);

    assert!(!there(&h, "_archive/0-inbox/whatsapp/Ana"));
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders"),
        Vec::<String>::new()
    );
}

/// A day whose file was the person's before brain would have written it is recorded and stopped,
/// and brain never wrote it: a hold does not delete it.
#[test]
fn a_file_brain_stopped_over_is_not_brains_to_delete() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    // The person's own file stands where the day would go, in a folder brain made for the chat.
    own(&h, ana, "Ana");
    h.put(ANA);
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    assert_eq!(texts(&h, "SELECT '' || stopped FROM wa_days"), ["1"]);
    assert!(found(&h, ANA));

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    assert_eq!(read(&h, ANA), "words");
    assert!(!found(&h, ANA), "a held chat's folder is found in search");
    // The record never kept it out for good: with the hold lifted it is a note like any other.
    h.lift_holds();
    assert!(found(&h, ANA), "the person's own note stayed out for good");
}

/// A folder is removed only after its files: while one could not be deleted, the folder waits,
/// and goes once it is.
#[test]
fn a_folder_waits_for_the_files_that_could_not_be_deleted() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    hold(&h, 1, HeldBy::Person, Delete::Now);
    h.queue("../outside");
    let mut idx = h.index();
    let (store, now) = (h.store(), Timestamp::UNIX_EPOCH);
    let purge = |idx: &mut Index| crate::whatsapp::purge(&h.dirs, &store, &h.vault, idx, now);

    purge(&mut idx).unwrap_err();

    assert!(!there(&h, ANA));
    assert!(
        there(&h, "0-inbox/whatsapp/Ana"),
        "its folder went before its files"
    );
    assert_eq!(texts(&h, "SELECT '' || count(*) FROM wa_purge_dirs"), ["2"]);
    h.run("DELETE FROM wa_purge");
    purge(&mut idx).unwrap();
    assert!(!there(&h, "0-inbox/whatsapp/Ana"));
    assert_eq!(texts(&h, "SELECT '' || count(*) FROM wa_purge_dirs"), ["0"]);
}

/// A folder on record under its name in another case, as a person renaming it leaves it, is not
/// recorded a second time.
#[test]
fn a_folder_on_record_under_another_form_of_its_name_is_recorded_once() {
    let h = chats();
    let emile = chat(&h, 1, "\u{c9}mile");
    line(&h, emile, "07:00", "one");
    write(&h, emile);
    h.run("UPDATE wa_folders SET dir = '\u{e9}mile'");

    recognise(&h.store(), &h.vault).unwrap();

    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["\u{e9}mile"]);
}

/// A look that cannot read the chat folders says it failed.
#[test]
fn a_look_that_cannot_read_the_chat_folders_says_so() {
    let h = chats();
    let chats = Path::new("0-inbox/whatsapp");
    write_atomic(&h.vault.root, chats, b"mine", Privacy::Normal).unwrap();
    let mut idx = h.index();
    let now = Timestamp::UNIX_EPOCH;

    let failed = tend(&h.dirs, &h.vault, &mut idx, &mut Tending::default(), now);

    let failed = failed.unwrap_err().to_string();
    assert!(failed.starts_with("brain could not write"), "{failed}");
}

/// A look with no folder to take back writes nothing, so it waits for no other writer.
#[test]
fn a_look_with_no_folder_to_take_back_waits_for_no_writer() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    let mut idx = h.index();
    let mut kept = Tending::default();
    let now = Timestamp::UNIX_EPOCH;
    tend(&h.dirs, &h.vault, &mut idx, &mut kept, now).unwrap();
    let writer = h.sql();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    tend(&h.dirs, &h.vault, &mut idx, &mut kept, now).unwrap();
}

const MARK: &str = "0-inbox/whatsapp/Ana/.brain-chat";
const ASIDE: &str = "0-inbox/whatsapp/Ana/aside";

/// Puts a folder where Ana's mark was, which no system reads as a file.
fn bar_the_mark(h: &Home) {
    let root = &h.vault.root;
    rename_within(root, Path::new(MARK), Path::new(ASIDE)).unwrap();
    create_dir_private(&root.join(MARK)).unwrap();
}

fn unbar_the_mark(h: &Home) {
    let root = &h.vault.root;
    remove_any(&root.join(MARK)).unwrap();
    rename_within(root, Path::new(ASIDE), Path::new(MARK)).unwrap();
}

/// A mark brain cannot read is not taken for no mark: the look says it failed, takes back the
/// folders whose marks it can read, and this one once it can.
#[test]
fn a_mark_that_cannot_be_read_is_said_and_keeps_no_other_folder_back() {
    let h = chats();
    for (n, name) in [(1, "Ana"), (3, "Ben")] {
        let chat = chat(&h, n, name);
        line(&h, chat, "07:00", "one");
    }
    look(&h);
    lose_the_store(&h);
    bar_the_mark(&h);
    let mut idx = h.index();
    let now = Timestamp::UNIX_EPOCH;

    let looked = tend(&h.dirs, &h.vault, &mut idx, &mut Tending::default(), now);

    let failed = looked.expect_err("nothing was said").to_string();
    assert!(failed.starts_with("brain could not write"), "{failed}");
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ben"]);
    unbar_the_mark(&h);
    look(&h);
    assert_eq!(
        texts(&h, "SELECT dir FROM wa_folders ORDER BY dir"),
        ["Ana", "Ben"]
    );
}

/// Until a mark can be read its folder is not the chat's: the chat is written in a new one, and a
/// hold leaves the old notes in search. Once it is read, deleting them waits for a yes.
#[test]
fn a_hold_reaches_a_folder_with_an_unread_mark_only_once_it_is_read() {
    let h = written_then_lost();
    bar_the_mark(&h);
    let ana = chat(&h, 1, "Ana");
    keep(&h, &said(ana, "2026-12-05T07:00:00Z", "Ana", "tomorrow"));
    // What the daemon's log says, which README quotes.
    let look_failing = || {
        let mut idx = h.index();
        let mut kept = Tending::default();
        let now = Timestamp::UNIX_EPOCH;
        let looked = tend(&h.dirs, &h.vault, &mut idx, &mut kept, now);
        let said = looked.expect_err("nothing was said").to_string();
        assert!(
            said.starts_with("brain could not write a chat's note: "),
            "{said}"
        );
    };
    look_failing();
    assert!(there(&h, &format!("{SUFFIXED}/2026-12-05.md")));

    hold(&h, 1, HeldBy::Person, Delete::Now);
    look_failing();
    assert!(found(&h, ANA));

    assert_eq!(h.store().wa_deletes_asked().unwrap().len(), 0);
    unbar_the_mark(&h);
    look(&h);
    assert_eq!(h.store().wa_deletes_asked().unwrap().len(), 1);
    assert!(!found(&h, ANA), "a held chat's old note is still found");
}

/// A step that fails at every look, as an unread mark does, hides no other step's failure.
#[test]
fn every_step_of_a_look_that_failed_is_said() {
    let h = written_then_lost();
    bar_the_mark(&h);
    // A hold's delete of a path that leaves the notes, and a note for where a file stands.
    h.queue("../outside");
    let secret = chat(&h, 3, "Quokka");
    own(&h, secret, "Quokka");
    h.put("0-inbox/whatsapp/Quokka");
    line(&h, secret, "07:00", "one");
    let mut idx = h.index();
    let now = Timestamp::UNIX_EPOCH;

    let looked = tend(&h.dirs, &h.vault, &mut idx, &mut Tending::default(), now);

    let said = format!("{:#}", looked.unwrap_err());
    let lines: Vec<&str> = said.lines().collect();
    let [mark, held, note] = lines[..] else {
        panic!("{said}");
    };
    let unwritten = "brain could not write a chat's note: ";
    assert!(mark.starts_with(unwritten), "{said}");
    // The daemon labels the first line; each after it carries the label itself.
    assert!(
        held.starts_with("whatsapp: brain could not delete some of a held chat's files"),
        "{said}"
    );
    assert!(
        note.starts_with(&format!("whatsapp: {unwritten}")),
        "{said}"
    );
}

/// A lost Names key makes another, under which no mark brain left matches anyone.
#[test]
fn under_another_names_key_old_notes_are_left_as_they_are() {
    let h = written_then_lost();
    // The same person, as another key hashes their address.
    let ana = chat(&h, 7, "Ana");
    line(&h, ana, "07:00", "one");
    look(&h);

    hold(&h, 7, HeldBy::Person, Delete::Now);
    look(&h);

    assert!(!there(&h, "0-inbox/whatsapp/Ana-07070707"));
    assert!(there(&h, ANA));
    assert!(found(&h, ANA));
}

/// After a loss a hold knows a chat's folder by its mark and nothing else brain once recorded:
/// not a day note moved out of it, nor what other chats' old notes keep of the person.
#[test]
fn after_a_lost_store_a_hold_reaches_only_the_chats_own_folder() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "quokka");
    let club = chat(&h, 3, "Club");
    keep(
        &h,
        &Said {
            sender: 1,
            ..said(club, "2026-12-04T07:00:00Z", "Ana", "in the group")
        },
    );
    look(&h);
    rename_within(&h.vault.root, Path::new(ANA), Path::new("kept.md")).unwrap();
    lose_the_store(&h);
    look(&h);

    hold(&h, 1, HeldBy::Crm, Delete::Now);
    look(&h);

    assert!(!there(&h, "0-inbox/whatsapp/Ana"));
    assert!(found(&h, "kept.md"));
    assert!(found(&h, "0-inbox/whatsapp/Club/2026-12-04.md"));
}

/// The archive's folders carry no mark, and a lost store takes the record of what was archived:
/// nothing says after a loss whose its archived notes are, with the chat's own folder standing or
/// gone.
#[test]
fn after_a_lost_store_the_archive_alone_is_no_chats() {
    for folder_stands in [false, true] {
        let h = written_then_lost();
        let root = &h.vault.root;
        let old = "_archive/0-inbox/whatsapp/Ana/old.md";
        create_dir_private(root.join(old).parent().unwrap()).unwrap();
        write_atomic(root, Path::new(old), b"quokka", Privacy::Normal).unwrap();
        if !folder_stands {
            remove_any(&root.join("0-inbox/whatsapp/Ana")).unwrap();
        }
        look(&h);

        hold(&h, 1, HeldBy::Person, Delete::Now);
        look(&h);

        assert_eq!(read(&h, old), "quokka", "{folder_stands}");
        assert!(!found(&h, old), "{folder_stands}");
    }
}

#[test]
fn a_renamed_chat_keeps_its_folder_and_changes_its_header() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);

    h.store()
        .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
        .unwrap();
    assert_eq!(waiting(&h).len(), 1);
    write(&h, ana);

    let note = read(&h, ANA);
    assert!(note.contains("chat: \"Ana B\"\n"), "{note}");
    assert!(note.contains("# Ana B, 2026-12-04\n"), "{note}");
    assert_eq!(texts(&h, "SELECT dir FROM wa_folders"), ["Ana"]);
    assert!(!there(&h, "0-inbox/whatsapp/Ana B"));
}

/// git as a person with no settings of their own runs it.
fn git(root: &Path, args: &[&str]) -> String {
    let none = root.join("no-config");
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", &none)
        .env("GIT_CONFIG_GLOBAL", &none)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// A purge while the notes folder is an empty stand-in for the person's, and what it says.
fn purge_a_stand_in(h: &Home) -> anyhow::Result<()> {
    let root = h.vault.root.clone();
    let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
    let away = name.with_extension("away");
    rename_within(parent, name, &away).unwrap();
    create_dir_private(&root).unwrap();
    let said = try_purge(h);
    remove_any(&root).unwrap();
    rename_within(parent, &away, name).unwrap();
    said
}

/// A first write cut before its record leaves a file only that record knows of, so finding none
/// in an empty stand-in does not mean it was never written.
#[test]
fn a_stand_in_folder_does_not_forget_a_cut_write() {
    let (h, club) = group();
    cut(&h, club);
    hold(&h, 2, HeldBy::Crm, Delete::Now);

    purge_a_stand_in(&h).unwrap_err();
    purge(&h);

    assert!(!there(&h, ANA));
}

/// The same of a day brain had said it was deleting, and had not yet.
#[test]
fn a_stand_in_folder_does_not_settle_a_day_being_removed() {
    let (h, club) = group();
    write(&h, club);
    hold(&h, 2, HeldBy::Crm, Delete::Now);
    h.run("UPDATE wa_days SET removing = 1");

    purge_a_stand_in(&h).unwrap_err();
    purge(&h);

    assert!(!there(&h, ANA));
}

/// A save folder can be a repository with a remote, here with the chat folder allowing all
/// again.
#[test]
fn git_add_all_takes_nothing_from_the_chat_folder() {
    for (existing, kept) in [
        (None, "*\n"),
        (Some("# mine\n!*"), "# mine\n!*\n*\n"),
        (Some("*\r\n!keep\r\n"), "*\r\n!keep\r\n*\n"),
    ] {
        let h = chats();
        let root = &h.vault.root;
        git(root, &["init", "-q"]);
        let put = |rel: &str, text: &str| {
            write_atomic(root, Path::new(rel), text.as_bytes(), Privacy::Normal).unwrap();
        };
        if let Some(text) = existing {
            put("0-inbox/whatsapp/.gitignore", text);
        }
        put("0-inbox/mine.md", "mine\n");
        put("0-inbox/whatsapp/Ana/.gitignore", "!*\n!*.md\n");
        let ana = chat(&h, 1, "Ana");
        own(&h, ana, "Ana");
        line(&h, ana, "07:00", "one");

        write(&h, ana);

        assert!(there(&h, ANA));
        git(root, &["add", "-A"]);
        assert_eq!(
            git(root, &["ls-files"]),
            "0-inbox/mine.md\n",
            "{existing:?}"
        );
        assert_eq!(
            read(&h, "0-inbox/whatsapp/.gitignore"),
            kept,
            "{existing:?}"
        );
    }
}

#[test]
fn an_ignore_file_that_ends_with_the_rule_is_left_as_it_is() {
    let h = chats();
    let ignore = "0-inbox/whatsapp/.gitignore";
    let text = b"# mine\r\n*  \r\n\r\n";
    write_atomic(&h.vault.root, Path::new(ignore), text, Privacy::Normal).unwrap();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");

    write(&h, ana);

    assert_eq!(read(&h, ignore).as_bytes(), text);
    assert!(there(&h, ANA));

    // A later rule wins, so the rule that is not last is no rule.
    let undone = Path::new(ignore);
    write_atomic(&h.vault.root, undone, b"*\n!*.md\n", Privacy::Normal).unwrap();
    line(&h, ana, "07:01", "two");
    write(&h, ana);
    assert_eq!(read(&h, ignore), "*\n!*.md\n*\n");
}

/// With no rule keeping it out of git, no note is written, and the day waits.
#[test]
fn no_note_is_written_when_the_ignore_rule_cannot_be() {
    let h = chats();
    let ignore = h.vault.root.join("0-inbox/whatsapp/.gitignore");
    create_dir_private(ignore.parent().unwrap()).unwrap();
    create_dir_private(&ignore).unwrap();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");

    let error = write_on(&h, ana, DAY).unwrap_err();

    assert!(format!("{error:#}").contains(".gitignore"), "{error:#}");
    assert!(!there(&h, ANA));
    assert!(parts(&h).is_empty());
    assert_eq!(waiting(&h).len(), 1);
}

/// A part brain wrote before a later one failed stays recorded as brain's.
#[test]
fn a_part_written_before_a_failure_is_recorded() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let long = "x".repeat(60_000);
    for minute in 10..30 {
        line(&h, ana, &format!("07:{minute}"), &long);
    }
    write(&h, ana);
    // The second part's path reads, and is one no write takes.
    let second = "0-inbox/whatsapp/Ana/2026-12-04-2.md";
    let odd = "0-inbox/whatsapp/Ana/../Ana/2026-12-04-2.md";
    let at = |path: &str| {
        h.run(&format!(
            "UPDATE wa_days SET note_path = '{path}' WHERE part = 2"
        ));
    };
    at(odd);
    let called = |from: &str, to: &str| {
        h.store()
            .wa_write(|tx| tx.name_chat(ana, from, to))
            .unwrap();
    };
    called("Ana", "Ana B");

    write_on(&h, ana, DAY).unwrap_err();

    assert!(read(&h, ANA).contains("# Ana B, "));
    assert_eq!(waiting(&h).len(), 1);
    at(second);
    called("Ana B", "Ana C");
    write(&h, ana);
    assert!(read(&h, ANA).contains("# Ana C, "));
    assert!(read(&h, second).contains("# Ana C, "));
    assert_eq!(
        parts(&h),
        [format!("{DAY} 1 {ANA}"), format!("{DAY} 2 {second}")]
    );
}

/// Writes the day, and loses the record of it after its files are written, as a death or a
/// failed commit there does. Marking the day rendered is the last thing a write records.
fn cut(h: &Home, chat: i64) {
    h.run("CREATE TRIGGER cut BEFORE DELETE ON wa_stale BEGIN SELECT RAISE(ROLLBACK, 'cut'); END");
    write_on(h, chat, DAY).unwrap_err();
    h.run("DROP TRIGGER cut");
}

fn purge(h: &Home) {
    try_purge(h).unwrap();
}

/// `purge`, with what it says.
fn try_purge(h: &Home) -> anyhow::Result<()> {
    let mut idx = h.index();
    idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    let now = Timestamp::UNIX_EPOCH;
    crate::whatsapp::purge(&h.dirs, &h.store(), &h.vault, &mut idx, now)
}

#[test]
fn a_hold_after_a_cut_first_write_takes_the_note() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    cut(&h, ana);
    assert!(there(&h, ANA));

    hold(&h, 1, HeldBy::Person, Delete::Now);
    purge(&h);

    assert!(!there(&h, ANA));
}

/// A group with a line of Bo's, who the company's records may come to hold, and one of Ana's.
fn group() -> (Home, i64) {
    let h = chats();
    let club = chat(&h, 3, "Ana");
    keep(
        &h,
        &Said {
            sender: 2,
            ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
        },
    );
    line(&h, club, "07:01", "mine");
    (h, club)
}

#[test]
fn a_company_hold_after_a_cut_first_write_takes_their_words() {
    let (h, club) = group();
    cut(&h, club);

    hold(&h, 2, HeldBy::Crm, Delete::Now);
    purge(&h);

    assert!(!there(&h, ANA));
    write(&h, club);
    let note = read(&h, ANA);
    assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
}

#[test]
fn a_write_cut_before_its_record_is_still_brains() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    line(&h, ana, "07:01", "two");
    cut(&h, ana);
    assert!(read(&h, ANA).ends_with("two\n"));
    line(&h, ana, "07:02", "three");

    write(&h, ana);

    assert!(read(&h, ANA).ends_with("three\n"));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
}

/// A part brain removed, with the record of that lost, was not deleted by the person.
#[test]
fn a_part_removed_before_its_record_does_not_stop_the_day() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let long = "x".repeat(60_000);
    for minute in 10..30 {
        line(&h, ana, &format!("07:{minute}"), &long);
    }
    write(&h, ana);
    let second = "0-inbox/whatsapp/Ana/2026-12-04-2.md";
    h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");
    cut(&h, ana);
    assert!(!there(&h, second));

    write(&h, ana);

    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    assert!(waiting(&h).is_empty());
}

/// As far as a death between the record of what is to be written and the write gets.
fn claimed(h: &Home, chat: i64) {
    let store = h.store();
    let save = store.save_folder(&h.vault_id()).unwrap();
    let day = DAY.parse().unwrap();
    let pass = store
        .wa_write(|tx| {
            Ok(super::write(
                tx,
                &h.vault,
                &save,
                chat,
                day,
                Timestamp::UNIX_EPOCH,
            ))
        })
        .unwrap()
        .unwrap();
    assert!(pass == Pass::Claimed);
}

/// Such a death leaves nothing at the path, or what was there: neither is the person's doing.
#[test]
fn a_death_before_the_write_leaves_the_day_brains() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    claimed(&h, ana);
    assert!(!there(&h, ANA));

    write(&h, ana);
    assert!(read(&h, ANA).ends_with("one\n"));

    // And over a file of brain's that was never recorded as written.
    line(&h, ana, "07:01", "two");
    cut(&h, ana);
    line(&h, ana, "07:02", "three");
    claimed(&h, ana);
    line(&h, ana, "07:03", "four");
    write(&h, ana);
    assert!(read(&h, ANA).ends_with("four\n"));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
}

#[test]
fn a_file_the_person_deleted_stays_deleted_whatever_was_about_to_be_written() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    line(&h, ana, "07:01", "two");
    claimed(&h, ana);
    remove(&h.vault.root.join(ANA)).unwrap();

    write(&h, ana);

    assert!(!there(&h, ANA));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
}

/// Nothing is written that is not on record: the trigger changes the line as the record is
/// made.
#[test]
fn rows_that_change_before_the_write_are_recorded_first() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    h.run(
        "CREATE TRIGGER more AFTER INSERT ON wa_days
         BEGIN UPDATE wa_lines SET text = text || '!'; END",
    );

    write(&h, ana);

    assert!(!there(&h, ANA));
    assert_eq!(waiting(&h).len(), 1);
    write(&h, ana);
    assert!(read(&h, ANA).ends_with("one!\n"));
}

/// A hold can land between the two passes of a write.
#[test]
fn a_day_held_before_it_was_ever_written_is_written_without_them() {
    let (h, club) = group();
    claimed(&h, club);

    hold(&h, 2, HeldBy::Crm, Delete::Now);
    purge(&h);

    assert!(parts(&h).is_empty());
    write(&h, club);
    let note = read(&h, ANA);
    assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
}

#[test]
fn a_company_hold_after_a_cut_removal_settles_the_part_that_is_gone() {
    let (h, club) = group();
    let long = "x".repeat(60_000);
    for minute in 10..30 {
        line(&h, club, &format!("07:{minute}"), &long);
    }
    write(&h, club);
    h.run("DELETE FROM wa_lines WHERE length(text) > 1000");
    cut(&h, club);
    assert_eq!(parts(&h).len(), 2);

    hold(&h, 2, HeldBy::Crm, Delete::Now);
    purge(&h);

    assert!(parts(&h).is_empty(), "{:?}", parts(&h));
    assert!(!there(&h, ANA));
}

fn turn(h: &Home, renderer: &mut Renderer, millis: i64) -> anyhow::Result<()> {
    let now = Timestamp::from_millisecond(millis).unwrap();
    renderer.turn(&h.store(), &h.vault, now)
}

#[test]
fn render_runs_at_most_once_a_second_per_chat() {
    let h = chats();
    let (ana, club) = (chat(&h, 1, "Ana"), chat(&h, 2, "Club"));
    let mut renderer = Renderer::default();
    line(&h, ana, "07:00", "one");
    turn(&h, &mut renderer, 10_000).unwrap();
    assert!(read(&h, ANA).ends_with("one\n"));

    line(&h, ana, "07:01", "two");
    line(&h, club, "07:01", "club");
    turn(&h, &mut renderer, 10_999).unwrap();
    assert!(read(&h, ANA).ends_with("one\n"), "within the second");
    assert!(
        there(&h, "0-inbox/whatsapp/Club/2026-12-04.md"),
        "another chat"
    );

    turn(&h, &mut renderer, 11_000).unwrap();
    assert!(read(&h, ANA).ends_with("two\n"));

    // A clock set back holds nothing up.
    line(&h, ana, "07:02", "three");
    turn(&h, &mut renderer, 5_000).unwrap();
    assert!(read(&h, ANA).ends_with("three\n"));
}

/// A history sync brings many days at once, and the daemon has other work.
#[test]
fn a_turn_writes_fifty_days_newest_first() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let first: Date = "2026-09-01".parse().unwrap();
    for n in 0..51 {
        let day = first.checked_add(jiff::Span::new().days(n)).unwrap();
        keep(&h, &said(ana, &format!("{day}T07:00:00Z"), "Ana", "one"));
    }
    let mut renderer = Renderer::default();

    turn(&h, &mut renderer, 10_000).unwrap();

    assert_eq!(waiting(&h), [(ana, first)]);
    turn(&h, &mut renderer, 11_000).unwrap();
    assert!(waiting(&h).is_empty());
}

/// A line of the chat `chat` on each of `days` days from `first`. The days.
fn days(h: &Home, chat: i64, first: &str, days: i64) -> Vec<Date> {
    let first: Date = first.parse().unwrap();
    (0..days)
        .map(|n| {
            let day = first.checked_add(jiff::Span::new().days(n)).unwrap();
            keep(h, &said(chat, &format!("{day}T07:00:00Z"), "Ana", "one"));
            day
        })
        .collect()
}

#[test]
fn failing_days_do_not_starve_older_ones() {
    let h = chats();
    let (secret, club) = (chat(&h, 1, "Quokka"), chat(&h, 2, "Club"));
    own(&h, secret, "Quokka");
    h.put("0-inbox/whatsapp/Quokka");
    days(&h, secret, "2026-10-01", 50);
    days(&h, club, "2026-09-01", 1);
    let mut renderer = Renderer::default();

    turn(&h, &mut renderer, 10_000).unwrap_err();
    turn(&h, &mut renderer, 11_000).unwrap_err();

    assert!(there(&h, "0-inbox/whatsapp/Club/2026-09-01.md"));
}

/// More days wait than a turn takes: each is tried again in its turn, the one tried longest
/// ago first.
#[test]
fn every_waiting_day_is_tried_again_in_its_turn() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    let all = days(&h, ana, "2026-09-01", 51);
    for day in &all {
        h.queue(&format!("0-inbox/whatsapp/Ana/{day}.md"));
    }
    let mut renderer = Renderer::default();
    turn(&h, &mut renderer, 10_000).unwrap();
    turn(&h, &mut renderer, 11_000).unwrap();
    let oldest = format!("0-inbox/whatsapp/Ana/{}.md", all[0]);
    h.run(&format!("DELETE FROM wa_purge WHERE path = '{oldest}'"));

    turn(&h, &mut renderer, 12_000).unwrap();
    turn(&h, &mut renderer, 13_000).unwrap();

    assert!(there(&h, &oldest));
}

#[test]
fn a_day_that_was_written_at_last_is_among_the_newest_again() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    h.queue(ANA);
    let mut renderer = Renderer::default();
    turn(&h, &mut renderer, 10_000).unwrap();
    h.run("DELETE FROM wa_purge");
    turn(&h, &mut renderer, 11_000).unwrap();
    assert!(read(&h, ANA).ends_with("one\n"));
    days(&h, ana, "2026-09-01", 50);
    line(&h, ana, "07:01", "two");

    turn(&h, &mut renderer, 12_000).unwrap();

    assert!(read(&h, ANA).ends_with("two\n"));
}

/// A notes folder that is away has its files still, wherever it is.
#[test]
fn a_turn_waits_for_a_notes_folder_that_is_away() {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    let mut renderer = Renderer::default();
    turn(&h, &mut renderer, 10_000).unwrap();
    line(&h, ana, "07:01", "two");
    let root = h.vault.root.clone();
    let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
    let away = name.with_extension("away");
    rename_within(parent, name, &away).unwrap();

    let waited = turn(&h, &mut renderer, 20_000);

    let made = root.exists();
    rename_within(parent, &away, name).unwrap();
    waited.unwrap();
    assert!(!made);
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    turn(&h, &mut renderer, 30_000).unwrap();
    assert!(read(&h, ANA).ends_with("two\n"));
}

/// The daemon's log names no chat and no path, and one chat's failure holds up no other.
#[test]
fn a_note_that_cannot_be_written_is_said_without_its_chat_or_path() {
    let h = chats();
    let (secret, club) = (chat(&h, 1, "Quokka"), chat(&h, 2, "Club"));
    // A folder brain cannot make: a file stands where it goes.
    own(&h, secret, "Quokka");
    h.put("0-inbox/whatsapp/Quokka");
    line(&h, secret, "07:00", "one");
    line(&h, club, "07:00", "one");

    let error = turn(&h, &mut Renderer::default(), 10_000).unwrap_err();

    let said = format!("{error:#}");
    assert!(said.contains("could not write a chat's note"), "{said}");
    assert!(
        !said.contains("Quokka") && !said.contains("0-inbox"),
        "{said}"
    );
    assert!(there(&h, "0-inbox/whatsapp/Club/2026-12-04.md"));
    assert_eq!(waiting(&h), [(secret, DAY.parse().unwrap())]);
}

/// A note brain stopped writing: the person's words are in its place, and a second line came.
fn stopped() -> (Home, i64) {
    let h = chats();
    let ana = chat(&h, 1, "Ana");
    line(&h, ana, "07:00", "one");
    write(&h, ana);
    h.put(ANA);
    line(&h, ana, "07:01", "two");
    write(&h, ana);
    h.store().wa_ask_resume(ana, DAY.parse().unwrap()).unwrap();
    (h, ana)
}

fn again(h: &Home, chat: i64) -> anyhow::Result<()> {
    let mut idx = h.index();
    resume(
        &h.store(),
        &h.vault,
        &mut idx,
        chat,
        DAY.parse().unwrap(),
        Timestamp::UNIX_EPOCH,
    )
}

fn asked(h: &Home) -> usize {
    h.store().wa_resumes(&h.vault_id()).unwrap().len()
}

const ARCHIVED: &str = "_archive/0-inbox/whatsapp/Ana/2026-12-04.md";

#[test]
fn resume_archives_the_persons_file_and_writes_the_day_afresh() {
    let (h, ana) = stopped();
    // Said already, and to be said again if it is stopped again.
    h.run("UPDATE wa_days SET stop_told = 1");

    again(&h, ana).unwrap();

    assert_eq!(read(&h, ARCHIVED), "words");
    assert!(read(&h, ANA).ends_with("09:00 Ana: one\n09:01 Ana: two\n"));
    assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    assert_eq!(
        texts(&h, "SELECT stop_told || ' ' || resume_asked FROM wa_days"),
        ["0 0"]
    );
    assert!(waiting(&h).is_empty());
}

/// The archive of a save folder that is a repository is no way out to its remote.
#[test]
fn git_add_all_takes_nothing_after_a_resume() {
    let (h, ana) = stopped();
    let root = &h.vault.root;
    git(root, &["init", "-q"]);

    again(&h, ana).unwrap();

    assert!(there(&h, ARCHIVED));
    git(root, &["add", "-A"]);
    // The `.brain` file is the notes folder's own.
    assert_eq!(git(root, &["ls-files"]), ".brain\n");
}

/// With no rule keeping the archive out of git, nothing is moved there.
#[test]
fn nothing_is_archived_when_the_archive_cannot_be_kept_out_of_git() {
    let (h, ana) = stopped();
    let ignore = h.vault.root.join("_archive/0-inbox/whatsapp/.gitignore");
    create_dir_private(&ignore).unwrap();

    let error = again(&h, ana).unwrap_err();

    assert!(format!("{error:#}").contains(".gitignore"), "{error:#}");
    assert_eq!(read(&h, ANA), "words");
    assert!(!there(&h, ARCHIVED));
}

/// With the file gone there is nothing to archive, and a moved copy of a day without held
/// words stays the person's to search.
#[test]
fn resume_writes_a_deleted_or_moved_day_again() {
    for moved in [false, true] {
        let (h, ana) = stopped();
        let root = &h.vault.root;
        h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        match moved {
            true => rename_within(root, Path::new(ANA), Path::new("kept.md")).unwrap(),
            false => remove(&root.join(ANA)).unwrap(),
        }

        again(&h, ana).unwrap();

        assert!(read(&h, ANA).ends_with("two\n"), "moved: {moved}");
        assert!(!there(&h, ARCHIVED), "moved: {moved}");
        assert!(kept_out(&h).is_empty(), "moved: {moved}");
    }
}

/// Nothing is moved unless the day can then be written.
#[test]
fn resume_waits_with_the_file_in_its_place() {
    for (what, sql, still_asked) in [
        ("not reviewed", "UPDATE wa_account SET reviewed = 0", 1),
        ("queued", "", 1),
        // The person's to put right, so the request is dropped.
        ("no ignore rule", "", 0),
        // A restored store has the day's file and not its lines.
        ("no lines", "DELETE FROM wa_lines", 0),
    ] {
        let (h, ana) = stopped();
        match what {
            "queued" => h.queue("0-inbox/whatsapp/ana"),
            "no ignore rule" => {
                let ignore = h.vault.root.join("0-inbox/whatsapp/.gitignore");
                remove(&ignore).unwrap();
                create_dir_private(&ignore).unwrap();
            }
            _ => h.run(sql),
        }

        let done = again(&h, ana);

        assert_eq!(done.is_err(), what == "no ignore rule", "{what}");
        assert_eq!(read(&h, ANA), "words", "{what}");
        assert!(!there(&h, ARCHIVED), "{what}");
        assert_eq!(
            texts(&h, "SELECT '' || sum(resume_asked) FROM wa_days"),
            [still_asked.to_string()],
            "{what}"
        );
    }
    // A held chat is nobody's to write.
    let (h, ana) = stopped();
    hold(&h, 1, HeldBy::Person, Delete::OnAYes);
    again(&h, ana).unwrap();
    assert_eq!(read(&h, ANA), "words");
    assert_eq!(texts(&h, "SELECT '' || resume_asked FROM wa_days"), ["0"]);
    // And a chat that is gone is nothing to do.
    again(&h, ana + 100).unwrap();
    assert_eq!(asked(&h), 0);
}

fn status(h: &Home) -> String {
    crate::whatsapp::status(&h.dirs, Timestamp::UNIX_EPOCH)
        .unwrap()
        .unwrap()
}

const REFUSED: &str = "brain did not write the note of \"Ana\" for 2026-12-04 again: what is \
                       in its place could not be moved safely to the archive, perhaps \
                       because of a link. Put that right, then ask to resume that day again";

/// A request that cannot be met is not left to be tried at every look, and the person, who was
/// told brain was writing the day, is told it did not.
#[test]
fn a_resume_the_archive_refuses_is_dropped_and_said() {
    let (h, ana) = stopped();
    // A file where the archive needs the chat's folder, which the move refuses.
    h.put("_archive/0-inbox/whatsapp/Ana");
    // The stop itself was said already.
    h.run("UPDATE wa_days SET stop_told = 1");

    again(&h, ana).unwrap_err();

    assert_eq!(read(&h, ANA), "words");
    assert_eq!(asked(&h), 0);
    let said = status(&h);
    assert!(said.contains(REFUSED), "{said}");
    assert!(!said.contains("no longer writes"), "{said}");
    assert!(!status(&h).contains(REFUSED), "said once");
}

/// A day with held words can be asked for without being stopped.
#[test]
fn a_refused_resume_of_a_day_that_is_not_stopped_is_said() {
    let (h, ana) = stopped();
    h.run("UPDATE wa_days SET stopped = 0, held_words = 1");
    create_dir_private(&h.vault.root.join("_archive/0-inbox/whatsapp/.gitignore")).unwrap();

    again(&h, ana).unwrap_err();

    let said = status(&h);
    assert!(said.contains(REFUSED), "{said}");
}

fn record_at(h: &Home, path: &str) -> String {
    texts(h, &format!("SELECT id FROM notes WHERE path = '{path}'")).remove(0)
}

fn kept_out(h: &Home) -> Vec<String> {
    texts(h, "SELECT note FROM wa_kept")
}

/// A day with a company's person's words in it is written without them, and a copy of the
/// old one that was moved stays out.
#[test]
fn resume_takes_a_day_with_held_words_and_keeps_a_moved_copy_out() {
    // Whether anything has read the notes since the file was moved.
    for (stopped, seen) in [(0, true), (1, false)] {
        let h = chats();
        let club = chat(&h, 3, "Ana");
        keep(
            &h,
            &Said {
                sender: 2,
                ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
            },
        );
        line(&h, club, "07:01", "mine");
        write(&h, club);
        let mut idx = h.index();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let moved = record_at(&h, ANA);
        rename_within(&h.vault.root, Path::new(ANA), Path::new("kept.md")).unwrap();
        if seen {
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            assert_eq!(record_at(&h, "kept.md"), moved);
        }
        hold(&h, 2, HeldBy::Crm, Delete::Now);
        h.run(&format!(
            "UPDATE wa_days SET stopped = {stopped}, removing = 1, resume_asked = 1"
        ));

        again(&h, club).unwrap();

        let note = read(&h, ANA);
        assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
        assert_eq!(
            texts(&h, "SELECT stopped || held_words || removing FROM wa_days"),
            ["000"],
            "stopped: {stopped}"
        );
        assert_eq!(kept_out(&h), [moved], "stopped: {stopped}");
    }
}

/// A hold can land while a day is being resumed. The trigger stands in for it, marking the day
/// as the index records where the file went.
#[test]
fn resume_keeps_a_moved_copy_out_when_a_hold_lands_during_it() {
    let (h, ana) = stopped();
    h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    let moved = record_at(&h, ANA);
    rename_within(&h.vault.root, Path::new(ANA), Path::new("kept.md")).unwrap();
    h.run(
        "CREATE TRIGGER a_hold AFTER INSERT ON history WHEN NEW.what = 'moved'
         BEGIN UPDATE wa_days SET held_words = 1; END",
    );

    again(&h, ana).unwrap();

    assert_eq!(kept_out(&h), [moved]);
}

/// The record at the day's path is the new note's from now on, whatever was kept out as it.
#[test]
fn resume_lets_in_the_note_it_writes_anew() {
    let (h, ana) = stopped();
    let mut idx = h.index();
    idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    let theirs = record_at(&h, ANA);
    h.run(&format!("INSERT INTO wa_kept(note) VALUES ('{theirs}')"));

    again(&h, ana).unwrap();

    assert!(kept_out(&h).is_empty(), "{:?}", kept_out(&h));
}

/// The index loses what it read of the old note in the same step that lets the day back in.
#[test]
fn resume_leaves_nothing_of_the_old_note_in_the_index() {
    let (h, ana) = stopped();
    h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
    let read_words = || {
        brain_index::db::open(
            &h.dirs.data.join(brain_index::files::INDEX),
            brain_index::db::INDEX_MIGRATIONS,
            brain_index::db::Durability::Normal,
        )
        .unwrap()
        .query_row(
            "SELECT count(*) FROM notes_content WHERE body LIKE '%words%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(read_words(), 1);
    h.run("UPDATE wa_days SET held_words = 1");

    again(&h, ana).unwrap();

    assert_eq!(read_words(), 0);
}

/// With every line gone the person's file is still archived and the held words forgotten.
#[test]
fn resume_of_a_held_day_with_nothing_left_writes_nothing() {
    let (h, ana) = stopped();
    h.run("DELETE FROM wa_lines; UPDATE wa_days SET held_words = 1");

    again(&h, ana).unwrap();

    assert!(!there(&h, ANA));
    assert_eq!(read(&h, ARCHIVED), "words");
    assert!(parts(&h).is_empty());
}
