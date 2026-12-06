//! Day notes as the daemon writes them, as brain then reads them, and as `resume` is asked for.
//! The Keychain is a folder of the made-up home.

use std::fs;
use std::path::Path;

use brain_index::store::Store;
use brain_index::whatsapp::{DELETED, WaChange, WaLine, WaNamed};
use brain_platform::fs::Lock;
use brain_platform::keychain::{Item, Keychain};
use brain_whatsapp::SessionStore;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::json;
use whatsapp_rust::types::events::{Event, GroupUpdate, InboundMessage};
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::time::Timestamp as PortTimestamp;
use whatsapp_rust::wacore::types::message::{MessageInfo, MessageSource};
use whatsapp_rust::waproto::whatsapp as wa;

use crate::daemon::{Daemon, until};
use crate::mcp::{Mcp, indexed};
use crate::sessions::{ago, session, turn, work};
use crate::whatsapp_hold::{Keys, on_disk};
use crate::{Home, confined};

const DAY: &str = "2026-12-04";

fn sql(h: &Home, sql: &str) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

fn count(h: &Home, of: &str) -> i64 {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {of}"), [], |r| r.get(0))
        .unwrap()
}

/// A linked and reviewed account of this home's notes.
fn linked() -> Home {
    let h = indexed(&[("a.md", "pelican elsewhere\n")]);
    sql(
        &h,
        "INSERT INTO wa_account(id, vault, state, reviewed) SELECT 1, id, 'linked', 1 FROM vaults",
    );
    h
}

/// Ana says `text` at `time` on the day, kept as the link keeps a line.
fn say(h: &Home, time: &str, text: &str) {
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let at: Timestamp = format!("{DAY}T{time}:00Z").parse().unwrap();
    store
        .wa_write(|tx| {
            let chat = tx.chat(&[1; 32], "Ana", false)?;
            tx.line(&WaLine {
                chat,
                sender: &[1; 32],
                msg_id: time,
                at,
                day: DAY.parse()?,
                utc_offset: 0,
                sender_name: "Ana",
                kind: "text",
                text: Some(text),
                quote: None,
                media_ref: None,
            })
        })
        .unwrap();
}

fn daemon(h: &Home) -> Daemon {
    Daemon::start_with(h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")])
}

/// The day's note in the save folder `folder`.
fn note(h: &Home, folder: &str) -> std::path::PathBuf {
    h.vault
        .path()
        .join(folder)
        .join("whatsapp")
        .join("Ana")
        .join(format!("{DAY}.md"))
}

fn reads(path: &std::path::Path, words: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.contains(words))
}

fn tool(h: &Home, args: serde_json::Value) -> (String, bool) {
    Mcp::start(h).text("whatsapp", args)
}

fn search(h: &Home, words: &str) -> String {
    Mcp::start(h)
        .text("search_my_brain", json!({ "query": words }))
        .0
}

/// Chat notes are written only into the save folder and say they are private, so none is shared,
/// even where the whole notes folder is and the save folder is no inbox.
#[test]
fn chat_notes_are_private_by_the_own_store_rule() {
    let h = linked();
    sql(&h, "UPDATE vaults SET save_folder = 'saved'");
    h.share_all();
    let daemon = daemon(&h);

    say(&h, "07:00", "quokkaword said");

    until(
        "the note",
        || search(&h, "quokkaword").contains("saved/whatsapp/Ana"),
        || daemon.stderr(),
    );
    let found = search(&h, "quokkaword");
    assert!(found.contains(DAY), "{found}");
    let shared = h.json(&["search", "quokkaword", "--json", "--shared-only"]);
    assert_eq!(shared["hits"].as_array().unwrap().len(), 0, "{shared}");
    let all = h.json(&["search", "quokkaword", "--json"]);
    let hit = &all["hits"][0];
    assert_eq!(hit["path"], format!("saved/whatsapp/Ana/{DAY}.md"));
    assert_eq!(hit["said"], DAY, "{all}");
}

/// In a new notes folder the save folder is the inbox, where what others said is nothing to keep
/// or skip.
#[test]
fn works_when_the_save_folder_is_0_inbox() {
    let h = linked();
    h.put("0-inbox/mine.md", "my own capture\n");
    let daemon = daemon(&h);

    say(&h, "07:00", "quokkaword said");

    let note = note(&h, "0-inbox");
    until(
        "the note",
        || reads(&note, "quokkaword"),
        || daemon.stderr(),
    );
    assert_eq!(
        fs::read_to_string(h.vault.path().join("0-inbox/whatsapp/.gitignore")).unwrap(),
        "*\n"
    );
    let listed = h.run(&["inbox"]);
    assert!(listed.contains("0-inbox/mine.md"), "{listed}");
    assert!(!listed.contains("whatsapp"), "{listed}");
    let stands = Mcp::start(&h).text("tutorial", json!({ "step": 4 })).0;
    assert!(stands.contains("In the inbox: 1."), "{stands}");
}

/// A day note moved elsewhere in the inbox is the person's, but one the store keeps out of every
/// answer is no more listed there than a search finds it.
#[test]
fn a_moved_note_with_held_words_is_not_listed() {
    // Kept out by a company hold, by its record, and by a hold whose deleting waits.
    let moved = ["moved", "recorded", "waiting"];
    let day = |chat: &str| format!("0-inbox/whatsapp/{chat}/{DAY}.md");
    let text = |chat: &str| {
        format!("---\ndate: {DAY}\n---\n07:00 Ana: quokkaword in {chat}, said at some length\n")
    };
    let h = indexed(&[("0-inbox/mine.md", "my own capture\n")]);
    for chat in moved {
        h.put(&day(chat), &text(chat));
    }
    h.run(&["index"]);
    // The hold hashes the number under a key only brain has, so a first one asks it for the hash.
    let hold = ["whatsapp", "hold", "--number", "+15550001111"];
    h.run(&hold);
    sql(
        &h,
        &format!(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT column1, (SELECT id FROM vaults), column2, column3, column4
             FROM (VALUES (1, X'0A', 'moved', 1), (2, X'0B', 'recorded', 0),
                 (3, X'0C', 'waiting', 0));
             INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT vault, name, jid_hash FROM wa_chats;
             INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             SELECT 1, jid_hash, 'm1', 0, '{DAY}', 'text', 'quokkaword' FROM wa_holds;
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             SELECT id, '{DAY}', 1, '0-inbox/whatsapp/' || name || '/{DAY}.md', X'00', 'x'
             FROM wa_chats;
             DELETE FROM wa_holds;"
        ),
    );
    for chat in moved {
        let to = h.vault.path().join(format!("0-inbox/{chat}.md"));
        fs::rename(h.vault.path().join(day(chat)), to).unwrap();
    }
    h.run(&["index"]);
    let listed = h.run(&["inbox"]);
    for chat in moved {
        assert!(listed.contains(&format!("0-inbox/{chat}.md")), "{listed}");
    }

    h.run(&hold);
    sql(
        &h,
        "INSERT INTO wa_kept(note) SELECT note FROM history WHERE new_path = '0-inbox/recorded.md';
         DELETE FROM wa_days WHERE chat = 2;
         INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0C', 'person');",
    );

    let listed = h.run(&["inbox"]);
    assert!(listed.contains("0-inbox/mine.md"), "{listed}");
    let stands = Mcp::start(&h).text("tutorial", json!({ "step": 4 })).0;
    for chat in moved {
        let rel = format!("0-inbox/{chat}.md");
        assert!(!listed.contains(&rel), "{listed}");
        for action in ["skip", "keep"] {
            let out = h.brain().args(["inbox", action, &rel]).output().unwrap();

            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{action} {rel}: {out:?}");
            assert!(said.contains("no note in the inbox is"), "{action}: {said}");
            let there = fs::read_to_string(h.vault.path().join(&rel)).unwrap();
            assert_eq!(there, text(chat), "{action} {rel}");
        }
    }
    assert!(stands.contains("In the inbox: 1."), "{stands}");
}

/// A day note is kept out of git by the rule of the folder it is in, and the person may edit any
/// of its words: so by their place the notes there are neither listed, kept nor skipped.
#[test]
fn a_chat_note_without_its_source_line_is_not_skipped_or_kept() {
    let h = indexed(&[("0-inbox/mine.md", "my own capture\n")]);
    let git = |args: &[&str]| {
        let none = h.user.path().join("no-config");
        let out = confined(Path::new("git"), h.user.path())
            .args(args)
            .current_dir(h.vault.path())
            .env("GIT_CONFIG_GLOBAL", &none)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-q"]);
    h.put("0-inbox/whatsapp/.gitignore", "*\n");
    // The source line removed, changed, and the frontmatter broken.
    let edited = [
        ("removed", "---\ndate: 2026-12-04\n---\nquokkaword\n"),
        ("changed", "---\nsource: mine\n---\nquokkaword\n"),
        ("broken", "---\nsource: [\n---\nquokkaword\n"),
    ]
    .map(|(chat, text)| {
        let rel = format!("0-inbox/whatsapp/{chat}/{DAY}.md");
        h.put(&rel, text);
        (rel, text)
    });

    let listed = h.run(&["inbox"]);
    assert!(listed.contains("0-inbox/mine.md"), "{listed}");
    assert!(!listed.contains("whatsapp"), "{listed}");
    let stands = Mcp::start(&h).text("tutorial", json!({ "step": 4 })).0;
    assert!(stands.contains("In the inbox: 1."), "{stands}");
    for (rel, text) in &edited {
        for action in ["skip", "keep"] {
            let out = h.brain().args(["inbox", action, rel]).output().unwrap();

            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{action} {rel}: {out:?}");
            assert!(said.contains("no note in the inbox is"), "{action}: {said}");
            let there = fs::read_to_string(h.vault.path().join(rel)).unwrap();
            assert!(there.ends_with("quokkaword\n"), "{action} {rel}: {text}");
        }
    }
    git(&["add", "-A"]);
    let taken = git(&["ls-files"]);
    assert!(taken.contains("0-inbox/mine.md"), "{taken}");
    assert!(!taken.contains("whatsapp"), "{taken}");
}

#[test]
fn a_stopped_day_is_said_once_and_resume_writes_it_afresh() {
    let h = linked();
    fs::create_dir_all(h.user.path().join("keychain")).unwrap();
    fs::write(
        h.user.path().join("keychain").join(Item::Names.service()),
        [0x22; 32],
    )
    .unwrap();
    let daemon = daemon(&h);
    say(&h, "07:00", "first line");
    let note = note(&h, "0-inbox");
    until(
        "the note",
        || reads(&note, "first line"),
        || daemon.stderr(),
    );

    fs::write(&note, "my own words\n").unwrap();
    say(&h, "07:01", "second line");
    until(
        "the day stopped",
        || count(&h, "wa_days WHERE stopped = 1") == 1,
        || daemon.stderr(),
    );
    assert_eq!(fs::read_to_string(&note).unwrap(), "my own words\n");

    let stands = tool(&h, json!({"action": "status"})).0;
    assert!(
        stands.contains("no longer writes the note of \"Ana\" for 2026-12-04"),
        "{stands}"
    );
    let again = h.run(&["whatsapp", "status"]);
    assert!(!again.contains("no longer writes"), "{again}");

    let (listed, err) = tool(&h, json!({"action": "resume"}));
    assert!(!err, "{listed}");
    assert!(listed.contains("\n\"Ana\" 2026-12-04"), "{listed}");
    let (said, err) = tool(&h, json!({"action": "resume", "chat": "ana", "day": DAY}));
    assert!(!err, "{said}");
    assert!(said.contains("writing that day again"), "{said}");

    until(
        "the day written again",
        || reads(&note, "second line") && count(&h, "wa_days WHERE stopped = 0") == 1,
        || daemon.stderr(),
    );
    assert!(reads(&note, "first line"));
    assert!(!reads(&note, "my own words"));
    let archived = h
        .vault
        .path()
        .join("_archive/0-inbox/whatsapp/Ana/2026-12-04.md");
    assert_eq!(fs::read_to_string(archived).unwrap(), "my own words\n");
}

/// What `resume` is asked for decides what is said, and only a day it can write is asked of the
/// daemon.
#[test]
fn resume_asks_for_one_stopped_day_of_one_chat() {
    let h = linked();
    let resume = |args: &[&str]| h.run(&[&["whatsapp", "resume"], args].concat());
    let nothing = "no chat day is stopped, so there is nothing to resume\n";
    assert_eq!(resume(&[]), nothing);
    say(&h, "07:00", "one");
    sql(
        &h,
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 2, id, X'02', 'Anabel', 0 FROM vaults;
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, rendered_at)
             VALUES (1, '2026-12-04', 1, 'a.md', X'00', 1, 'x'),
                    (1, '2026-12-03', 1, 'b.md', X'00', 1, 'x');",
    );
    fs::create_dir_all(h.user.path().join("keychain")).unwrap();
    fs::write(
        h.user.path().join("keychain").join(Item::Names.service()),
        [0x22; 32],
    )
    .unwrap();

    for half in [&[][..], &["Ana"]] {
        let said = resume(half);
        assert!(said.starts_with("say which chat and which day"), "{said}");
        assert!(said.contains("\n\"Ana\" 2026-12-03"), "{said}");
        assert!(said.contains("\n\"Ana\" 2026-12-04"), "{said}");
    }
    let said = resume(&["an", DAY]);
    assert!(
        said.starts_with("more than one chat could be meant"),
        "{said}"
    );
    assert!(said.contains("\n#2 \"Anabel\""), "{said}");
    for (chat, day) in [("Anabel", DAY), ("Ana", "2026-12-01"), ("Nobody", DAY)] {
        let said = resume(&[chat, day]);
        assert!(said.contains("is not one brain stopped writing"), "{said}");
    }
    // No line is left of the third.
    let said = resume(&["Ana", "2026-12-03"]);
    assert!(said.contains("no longer has the lines"), "{said}");
    let out = h
        .brain()
        .args(["whatsapp", "resume", "Ana", DAY])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("brain is not running"), "{said}");
    let (said, err) = tool(
        &h,
        json!({"action": "resume", "chat": "Ana", "day": "friday"}),
    );
    assert!(err && said.contains("yyyy-mm-dd"), "{said}");
    let (said, err) = tool(&h, json!({"action": "status", "day": DAY}));
    assert!(err && said.contains("only resume takes a day"), "{said}");
    assert_eq!(count(&h, "wa_days WHERE resume_asked = 1"), 0);

    let _running = Lock::acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::DAEMON_LOCK),
    )
    .unwrap();
    let said = resume(&["#1", DAY]);
    assert!(said.contains("writing that day again"), "{said}");
    assert_eq!(
        count(&h, "wa_days WHERE resume_asked = 1 AND day = '2026-12-04'"),
        1
    );
    assert_eq!(count(&h, "wa_days WHERE resume_asked = 1"), 1);
    // A day with held words is written again from whatever is left, even nothing.
    sql(
        &h,
        "UPDATE wa_days SET held_words = 1, stopped = 0 WHERE day = '2026-12-03'",
    );
    let said = resume(&["#1", "2026-12-03"]);
    assert!(said.contains("writing that day again"), "{said}");
}

/// A link where brain left a note is the person's doing: what it leads to is not written.
#[cfg(unix)]
#[test]
fn a_link_at_a_days_path_is_the_persons() {
    let h = linked();
    let daemon = daemon(&h);
    say(&h, "07:00", "first line");
    let note = note(&h, "0-inbox");
    until(
        "the note",
        || reads(&note, "first line"),
        || daemon.stderr(),
    );
    let theirs = h.vault.path().join("theirs.md");
    fs::rename(&note, &theirs).unwrap();
    std::os::unix::fs::symlink(&theirs, &note).unwrap();
    let before = fs::read_to_string(&theirs).unwrap();

    say(&h, "07:01", "second line");

    until(
        "the day stopped",
        || count(&h, "wa_days WHERE stopped = 1") == 1,
        || daemon.stderr(),
    );
    assert!(note.is_symlink());
    // The pass that follows may give their note an id, and writes none of the chat's words.
    assert!(!reads(&theirs, "second line"), "{before}");
}

/// git reads no link as an ignore file, so one is no rule.
#[cfg(unix)]
#[test]
fn a_linked_ignore_file_is_no_rule() {
    let h = linked();
    h.put("rule", "*\n");
    let folder = h.vault.path().join("0-inbox/whatsapp");
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(h.vault.path().join("rule"), folder.join(".gitignore")).unwrap();
    let daemon = daemon(&h);

    say(&h, "07:00", "first line");

    until(
        "it being said",
        || daemon.stderr().contains("could not write a chat's note"),
        || daemon.stderr(),
    );
    assert!(!note(&h, "0-inbox").exists());
}

/// Ana deletes for everyone the line `say` kept at `time`.
fn delete_for_everyone(h: &Home, time: &str) {
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let one = [1; 32];
    let of = WaNamed {
        chats: [&one, &one],
        senders: [&one, &one],
        msg_id: time,
    };
    let delete = WaChange::Delete {
        kind: DELETED,
        utc_offset: 0,
    };
    store.wa_write(|tx| tx.change(&of, delete, 1)).unwrap();
    store.wa_empty_log().unwrap();
}

/// A limit: the copy brain made of its store keeps what is deleted after it.
#[test]
fn a_daily_copy_of_the_store_keeps_words_deleted_after_it() {
    const SECRET: &str = "xylophonequokka";
    let h = linked();
    say(&h, "07:00", SECRET);
    let data = h.home.path().join("data");
    brain_index::store::copy_today(&data, DAY.parse().unwrap()).unwrap();

    delete_for_everyone(&h, "07:00");

    // The words wait in the store only until the daemon has had them out of past sessions.
    let store = Store::open(&data).unwrap();
    assert_eq!(on_disk(&h, SECRET), ["store.db"]);
    let owed: Vec<i64> = store
        .wa_quoted()
        .unwrap()
        .iter()
        .map(|(id, _)| *id)
        .collect();
    store.wa_quoted_done(&owed).unwrap();
    assert_eq!(on_disk(&h, SECRET), Vec::<String>::new());
    let copies = data.join(brain_index::files::COPIES);
    let copy = fs::read(copies.join(format!("1.{DAY}.db"))).unwrap();
    assert!(copy.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
}

/// What its sender deletes for everyone leaves the store, the day's note, the index, its vectors
/// and the traces, whose copy of the note as it was is dropped.
#[test]
fn delete_for_everyone_clears_store_note_index_vectors_and_traces() {
    const SECRET: &str = "xylophonequokka";
    let h = linked();
    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_EMBEDDER", "1"),
        ],
    );
    say(&h, "07:00", &format!("pelican {SECRET}"));
    say(&h, "07:01", "pelican stays");
    let note = note(&h, "0-inbox");
    let counted = |of: &str| {
        rusqlite::Connection::open(h.index_db())
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {of}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    until(
        "the note and its vectors",
        || reads(&note, "stays") && counted("notes") == 2 && counted("vectors") == 2,
        || daemon.stderr(),
    );
    // A search leaves a trace that names what it found.
    assert!(search(&h, "pelican").contains(SECRET));
    let id: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT id FROM notes WHERE path LIKE '%whatsapp/Ana/%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let source = format!("note:{id}");
    let traced = || {
        on_disk(&h, &source)
            .iter()
            .any(|file| file.starts_with(brain_reflex::TRACES))
    };
    assert!(traced(), "{:?}", on_disk(&h, &source));
    assert!(!on_disk(&h, SECRET).is_empty());

    delete_for_everyone(&h, "07:00");

    until(
        "the words to leave",
        || on_disk(&h, SECRET).is_empty() && !traced(),
        || format!("{:?}\n{}", on_disk(&h, SECRET), daemon.stderr()),
    );
    until(
        "nothing more owed",
        || count(&h, "wa_withdrawn") == 0,
        || daemon.stderr(),
    );
    assert!(reads(&note, "07:00 Ana: [deleted by sender]"));
    assert!(!reads(&note, SECRET));
    until(
        "the new note's vectors",
        || counted("vectors") == 2,
        || daemon.stderr(),
    );
    let found = search(&h, "pelican");
    assert!(
        found.contains("stays") && !found.contains(SECRET),
        "{found}"
    );
}

/// What a sender takes back is taken out of what past sessions kept of a quote of it, and what
/// they quoted of the words they left stands.
#[test]
fn delete_for_everyone_takes_what_a_past_session_quoted() {
    const WORDS: &str = "the xylophonequokka invoice is wrong";
    let h = linked();
    say(&h, "07:00", WORDS);
    say(&h, "07:01", "pelican stays on the shelf");
    h.run(&["transcripts", "on"]);
    for (name, said) in [("s1", WORDS), ("s2", "pelican stays on the shelf")] {
        let kept = turn(
            name,
            name,
            &work("kiln"),
            ago(3600),
            "what did Ana say",
            &format!("Ana said {said}"),
        );
        session(&h, "-work-kiln", name, &kept);
    }
    h.run(&["transcripts", "run"]);
    assert!(
        h.run(&["transcripts", "search", "xylophonequokka"])
            .contains(WORDS)
    );
    let daemon = daemon(&h);

    delete_for_everyone(&h, "07:00");

    until(
        "the words to leave",
        || count(&h, "wa_quoted") == 0 && on_disk(&h, "xylophonequokka").is_empty(),
        || format!("{:?}\n{}", on_disk(&h, "xylophonequokka"), daemon.stderr()),
    );
    let kept = h.run(&["transcripts", "search", "Ana"]);
    assert!(!kept.contains("xylophonequokka"), "{kept}");
    assert!(kept.contains("pelican stays on the shelf"), "{kept}");
    assert!(
        !daemon.stderr().contains("xylophonequokka"),
        "{}",
        daemon.stderr()
    );
}

/// A group renamed keeps its one folder, and its notes are headed by the new name.
#[test]
fn group_rename_keeps_one_folder() {
    let h = linked();
    let session = SessionStore::new(
        Store::open(&h.home.path().join("data")).unwrap(),
        Keys.get(Item::Session).unwrap(),
        Keys.get(Item::Names).unwrap(),
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let group = "120363000000000001@g.us";
    let said = |id: &str, at: &str| {
        let mut info = MessageInfo {
            source: MessageSource {
                chat: group.parse().unwrap(),
                sender: "15550001111@s.whatsapp.net".parse().unwrap(),
                is_group: true,
                ..Default::default()
            },
            ..Default::default()
        };
        info.id = id.into();
        info.push_name = "Ana".into();
        let at: Timestamp = at.parse().unwrap();
        info.timestamp = PortTimestamp::from_secs(at.as_second()).unwrap();
        let mut message = wa::Message::default();
        message.conversation = Some(format!("words of {id}"));
        let heard = InboundMessage::builder()
            .message(message.into())
            .info(info.into())
            .build();
        runtime
            .block_on(session.keep_messages(&[heard], &TimeZone::UTC))
            .unwrap();
    };
    let renamed = |subject: &str| {
        let action = GroupNotificationAction::subject()
            .subject(subject.to_string())
            .build();
        let event = Event::GroupUpdate(
            GroupUpdate::builder()
                .group_jid(group.parse().unwrap())
                .timestamp(PortTimestamp::from_secs(0).unwrap())
                .is_lid_addressing_mode(false)
                .action(Box::new(action))
                .build(),
        );
        runtime
            .block_on(session.keep_event(&event, &TimeZone::UTC))
            .unwrap();
    };
    let chats = h.vault.path().join("0-inbox/whatsapp");
    let note = |day: &str| chats.join("Book club").join(format!("{day}.md"));
    said("one", &format!("{DAY}T07:00:00Z"));
    renamed("Book club");
    let daemon = daemon(&h);
    until(
        "the first name",
        || reads(&note(DAY), &format!("# Book club, {DAY}")),
        || daemon.stderr(),
    );

    renamed("Chess club");

    until(
        "the new header",
        || reads(&note(DAY), &format!("# Chess club, {DAY}")),
        || daemon.stderr(),
    );
    assert!(reads(&note(DAY), "chat: \"Chess club\""));
    said("two", "2026-12-05T07:00:00Z");
    until(
        "the next day",
        || reads(&note("2026-12-05"), "words of two"),
        || daemon.stderr(),
    );
    let folders: Vec<_> = fs::read_dir(&chats)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(folders, ["Book club"]);
}
