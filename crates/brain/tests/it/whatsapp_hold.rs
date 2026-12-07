//! Holds as the person's command and the `whatsapp` tool ask for them, and the daemon's deleting.
//! The Keychain is a folder of the made-up home, and every window a program that answers.

use std::fs;

use brain_index::store::Store;
use brain_platform::dialog;
use brain_platform::keychain::{Item, KeyError, Keychain};
use brain_whatsapp::SessionStore;
use brain_whatsapp::hold::{self, ChatRef};
use serde_json::json;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::DeviceStore;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::mcp::{Mcp, indexed};
use crate::sessions::{ago, session, settle, turn, work};

const FOLDER: &str = "0-inbox/whatsapp/zebra-folder";
const DAY: &str = "0-inbox/whatsapp/zebra-folder/2026-12-04.md";
/// A word only the held chat's lines and note have.
const SECRET: &str = "xylophonequokka";

fn sql(h: &Home, sql: &str) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

fn count(db: &std::path::Path, sql: &str) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

fn stored(h: &Home, table: &str) -> i64 {
    count(&h.store_db(), &format!("SELECT count(*) FROM {table}"))
}

/// What a hold queued that the daemon has not yet deleted: files, folders after them, and what
/// past sessions quoted.
fn owed(h: &Home) -> i64 {
    stored(h, "wa_purge") + stored(h, "wa_purge_dirs") + stored(h, "wa_quoted")
}

/// Notes of one chat, rendered, indexed with their vectors, beside a note of the person's own.
fn home() -> Home {
    let h = indexed(&[
        ("kept.md", "pelican elsewhere\n"),
        (DAY, &format!("pelican {SECRET} said here\n")),
    ]);
    h.brain()
        .env("BRAIN_TEST_EMBEDDER", "1")
        .arg("index")
        .assert()
        .success();
    sql(
        &h,
        &format!(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'Zebra Person', 0 FROM vaults;
             INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT id, 'zebra-folder', X'0A' FROM vaults;
             INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (1, X'0A', 'm1', 0, '2026-12-04', 'text', '{SECRET}');
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, '{DAY}', X'00', 'x');"
        ),
    );
    keyed(&h);
    h
}

/// The Names key in this home's Keychain and on record, as a link leaves them: only then has a
/// store any chat.
pub(crate) fn keyed(h: &Home) {
    let chain = h.user.path().join("keychain");
    fs::create_dir_all(&chain).unwrap();
    fs::write(chain.join(Item::Names.service()), NAMES_KEY).unwrap();
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let any = ChatRef::parse("+15550000000").unwrap();
    hold::meant(&store, &Keys, &any).unwrap();
}

fn tool(h: &Home, args: serde_json::Value) -> (String, bool) {
    Mcp::start(h).text("whatsapp", args)
}

fn hold_by_tool(h: &Home) -> String {
    let (said, err) = tool(h, json!({"action": "hold", "chat": "Zebra Person"}));
    assert!(!err, "{said}");
    said
}

fn search(h: &Home) -> String {
    Mcp::start(h)
        .text("search_my_brain", json!({"query": "pelican"}))
        .0
}

fn refused(h: &Home, args: &[&str]) -> String {
    let out = h.brain().arg("whatsapp").args(args).output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{args:?}: {said}");
    said
}

fn data_file(h: &Home, name: &str) -> std::path::PathBuf {
    h.home.path().join("data").join(name)
}

/// Whether a database of brain's, or its log, holds `words`. The store's daily copies are not
/// looked at: they are kept as they were made.
pub(crate) fn on_disk(h: &Home, words: &str) -> Vec<String> {
    let files = [
        brain_index::files::STORE,
        brain_index::files::INDEX,
        "transcripts.db",
        brain_reflex::TRACES,
        brain_reflex::VERDICTS,
    ];
    files
        .iter()
        .flat_map(|file| [file.to_string(), format!("{file}-wal")])
        .filter(|name| {
            fs::read(data_file(h, name))
                .is_ok_and(|b| b.windows(words.len()).any(|w| w == words.as_bytes()))
        })
        .collect()
}

#[test]
fn hold_deletes_lines_notes_folder_index_vectors_and_traces_and_hashes_history_paths() {
    let h = home();
    let note: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT id FROM notes WHERE path = ?1", [DAY], |r| r.get(0))
        .unwrap();
    assert!(search(&h).contains(SECRET), "the call to be purged");
    let source = format!("note:{note}");
    assert!(!on_disk(&h, &source).is_empty(), "no trace names the note");
    assert_eq!(count(&h.index_db(), "SELECT count(*) FROM vectors"), 2);
    // What brain wrote goes with the chat: the file that marks its folder and the day's copy in
    // the archive too, and the folders once nothing else is in them.
    h.put(&format!("{FOLDER}/.brain-chat"), "mark");
    h.put(&format!("_archive/{DAY}"), SECRET);

    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_EMBEDDER", "1"),
            // The command asks nothing; were it to, no window of this computer's opens.
            ("BRAIN_TEST_DIALOG", "false"),
        ],
    );
    let said = h.run(&["whatsapp", "hold", "Zebra Person"]);
    assert!(said.contains("keeps that chat out"), "{said}");
    until("the deleting", || owed(&h) == 0, || daemon.stderr());

    assert!(!h.vault.path().join(FOLDER).exists());
    assert!(!h.vault.path().join("_archive").join(FOLDER).exists());
    assert!(h.vault.path().join("kept.md").exists());
    for table in ["wa_chats", "wa_lines", "wa_days"] {
        assert_eq!(stored(&h, table), 0, "{table}");
    }
    assert_eq!(count(&h.index_db(), "SELECT count(*) FROM notes"), 1);
    assert_eq!(count(&h.index_db(), "SELECT count(*) FROM vectors"), 1);
    let named = || {
        count(
            &h.store_db(),
            "SELECT count(*) FROM
                 (SELECT path AS p FROM notes
                  UNION ALL SELECT old_path FROM history
                  UNION ALL SELECT new_path FROM history)
             WHERE p LIKE '%whatsapp%'",
        )
    };
    assert_eq!(named(), 0);
    // A later pass, which finds the records gone, writes their paths nowhere again.
    h.put("later.md", "afterwards\n");
    let gone = "SELECT count(*) FROM history WHERE what = 'gone'";
    until(
        "a later pass",
        || count(&h.store_db(), gone) == 1,
        || daemon.stderr(),
    );
    assert_eq!(named(), 0);
    for words in [SECRET, "zebra-folder", "Zebra Person", &source] {
        assert_eq!(on_disk(&h, words), Vec::<String>::new(), "{words}");
    }
    assert!(!daemon.stderr().contains("zebra"), "{}", daemon.stderr());
}

/// A hold takes what brain wrote and nothing else: a file the person put in the chat's folder, or
/// in its place in the archive, stays on disk with the folders around it, and is out of search
/// with the rest of the held chat's folder.
#[test]
fn a_hold_leaves_the_files_the_person_put_in_the_chats_folder() {
    let h = home();
    h.put(&format!("{FOLDER}/.brain-chat"), "mark");
    h.put(&format!("{FOLDER}/mine.md"), "walrus kept beside it\n");
    h.put(&format!("_archive/{DAY}"), SECRET);
    h.put(&format!("_archive/{FOLDER}/mine.txt"), "mine too");

    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_DIALOG", "false"),
        ],
    );
    h.run(&["whatsapp", "hold", "Zebra Person"]);
    until("the deleting", || owed(&h) == 0, || daemon.stderr());
    daemon.wait_for_passes(1);

    let root = h.vault.path();
    for gone in [
        DAY,
        &format!("{FOLDER}/.brain-chat"),
        &format!("_archive/{DAY}"),
    ] {
        assert!(!root.join(gone).exists(), "{gone}");
    }
    let kept = [
        (format!("{FOLDER}/mine.md"), "walrus kept beside it\n"),
        (format!("_archive/{FOLDER}/mine.txt"), "mine too"),
    ];
    for (path, words) in kept {
        assert_eq!(
            fs::read_to_string(root.join(&path)).unwrap(),
            words,
            "{path}"
        );
    }
    let found = Mcp::start(&h)
        .text("search_my_brain", json!({"query": "walrus"}))
        .0;
    assert!(!found.contains("walrus"), "{found}");
    assert!(!search(&h).contains(SECRET));
}

/// A day the daemon could not delete is compared again before it does.
#[cfg(unix)]
#[test]
fn a_day_is_compared_as_it_is_deleted() {
    use std::os::unix::fs::PermissionsExt;

    use sha2::{Digest, Sha256};

    let h = home();
    let wrote: String = Sha256::digest(fs::read(h.vault.path().join(DAY)).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    sql(
        &h,
        &format!("UPDATE wa_days SET wrote_hash = X'{wrote}', held_words = 1"),
    );
    let folder = h.vault.path().join(FOLDER);
    let mode = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    // Nothing in it can be deleted, and a file in it can still be written.
    mode(0o555);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    let said = || daemon.stderr().contains("could not delete");
    until("it being said", said, || daemon.stderr());
    // The file is there still, so brain no longer says it is deleting it.
    until(
        "the intent being withdrawn",
        || stored(&h, "wa_days WHERE removing = 1") == 0,
        || daemon.stderr(),
    );

    fs::write(h.vault.path().join(DAY), "what I added\n").unwrap();
    mode(0o755);

    until(
        "the day being judged",
        || stored(&h, "wa_days WHERE stopped = 1") == 1,
        || daemon.stderr(),
    );
    assert_eq!(
        fs::read_to_string(h.vault.path().join(DAY)).unwrap(),
        "what I added\n"
    );
}

#[test]
fn what_the_daemon_cannot_delete_is_said_once() {
    let h = home();
    let queue = |path: &str| {
        sql(
            &h,
            &format!(
                "INSERT INTO wa_purge(vault, path, queued_at)
                 SELECT id, '{path}', 'x' FROM vaults"
            ),
        )
    };
    queue("../outside");
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    let said = || daemon.stderr().matches("could not delete").count();
    until("it being said", || said() > 0, || daemon.stderr());

    // Another poll, seen by what it could delete.
    queue("nothing-there");
    until(
        "another try",
        || stored(&h, "wa_purge") == 1,
        || daemon.stderr(),
    );
    queue("nothing-there-either");
    until(
        "one more",
        || stored(&h, "wa_purge") == 1,
        || daemon.stderr(),
    );

    assert_eq!(said(), 1, "{}", daemon.stderr());
    // Once it is put right there is nothing to say, not even an empty line.
    sql(&h, "DELETE FROM wa_purge");
    // The second is taken by a later poll than the first, which has then said all it will.
    for clean in ["nothing-at-all", "nothing-at-all-again"] {
        queue(clean);
        until("a clean try", || owed(&h) == 0, || daemon.stderr());
    }
    let log = daemon.stderr();
    assert!(log.lines().all(|line| !line.is_empty()), "{log}");
}

#[test]
fn hold_needs_no_permission_question() {
    let h = home();

    let said = hold_by_tool(&h);

    // Held before the tool answered, with no daemon and no window.
    let listed = Mcp::start(&h).request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let whatsapp = tools.iter().find(|t| t["name"] == "whatsapp").unwrap();
    let told = whatsapp["description"].as_str().unwrap();
    assert!(told.contains("with no question first"), "{told}");
    let skill = include_str!("../../../../plugin/SKILL.md");
    assert!(skill.contains("with no question first"), "{skill}");
    assert_eq!(stored(&h, "wa_holds WHERE held_by = 'person'"), 1);
    assert!(said.contains("records nothing more"), "{said}");
    assert!(said.contains("window"), "{said}");
    assert!(said.contains("once brain is running"), "{said}");
    assert!(!said.contains("brain whatsapp"), "{said}");
    // The name asked for is counted, never recorded.
    let called = on_disk(&h, "whatsapp");
    assert!(
        called.iter().any(|f| f.starts_with(brain_reflex::TRACES)),
        "the call is not traced: {called:?}"
    );
    let found = on_disk(&h, "Zebra Person");
    assert!(
        !found.iter().any(|f| f.starts_with(brain_reflex::TRACES)),
        "{found:?}"
    );
}

const SESSION_KEY: [u8; 32] = [0xa7; 32];
const NAMES_KEY: [u8; 32] = [0x5c; 32];

/// The two keys, as the folder Keychain of the made-up home holds them too.
pub(crate) struct Keys;

impl Keychain for Keys {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        Ok(match item {
            Item::Session => SESSION_KEY.to_vec(),
            Item::Names => NAMES_KEY.to_vec(),
        })
    }

    fn write(&self, _: Item, _: &[u8]) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }

    fn delete(&self, _: Item) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }
}

/// Whether `text` holds `secret`: as itself, in hex, or as a list of numbers, which is how JSON
/// and `Debug` print bytes.
fn shows(text: &[u8], secret: &[u8]) -> bool {
    let found =
        |haystack: &[u8], needle: &[u8]| haystack.windows(needle.len()).any(|w| w == needle);
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    let list: Vec<String> = secret.iter().map(u8::to_string).collect();
    let packed: Vec<u8> = text
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    found(text, secret)
        || found(&text.to_ascii_lowercase(), hex.as_bytes())
        || found(&packed, list.join(",").as_bytes())
}

/// The doors that open the session write none of it, and neither key, into the traces, what is
/// said or what is answered.
#[test]
fn key_and_session_bytes_appear_nowhere_in_the_trace() {
    let h = home();
    sql(
        &h,
        "INSERT INTO wa_account(id, vault, state) SELECT 1, id, 'linked' FROM vaults",
    );
    let chain = h.user.path().join("keychain");
    fs::create_dir_all(&chain).unwrap();
    for item in [Item::Session, Item::Names] {
        fs::write(chain.join(item.service()), Keys.read(item).unwrap()).unwrap();
    }
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let session = SessionStore::new(
        store,
        Keys.get(Item::Session).unwrap(),
        Keys.get(Item::Names).unwrap(),
    )
    .unwrap();
    let mut device = Device::new();
    device.pn = Some("15550000001:3@s.whatsapp.net".parse().unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(session.save(&device)).unwrap();
    let shape = serde_json::to_value(&device).unwrap();
    let mut secrets = vec![SESSION_KEY.to_vec(), NAMES_KEY.to_vec()];
    for name in ["noise_key", "identity_key", "signed_pre_key"] {
        let bytes: Vec<u8> = serde_json::from_value(shape[name].clone()).unwrap();
        secrets.push(bytes[..32].to_vec());
    }
    // The search sees a key printed each way.
    assert!(shows(b"[167, 167]", &[0xa7, 0xa7]) && shows(b"A7A7", &[0xa7, 0xa7]));

    let mut said = Vec::new();
    for action in ["hold", "unhold"] {
        let (reply, err) = tool(&h, json!({"action": action, "chat": "+15550002222"}));
        said.extend(reply.into_bytes());
        // An unhold waits for a window, which needs a running brain.
        assert!(!err || action == "unhold", "{action}");
    }
    said.extend(tool(&h, json!({"action": "status"})).0.into_bytes());
    for args in [["whatsapp", "status"], ["whatsapp", "unlink"]] {
        let out = h.brain().args(args).output().unwrap();
        said.extend(out.stdout);
        said.extend(out.stderr);
    }

    // The calls are traced, so there is a trace to search.
    let traced = on_disk(&h, "whatsapp");
    assert!(
        traced.iter().any(|f| f.starts_with(brain_reflex::TRACES)),
        "{traced:?}"
    );
    for (file, _) in [(brain_reflex::TRACES, ()), (brain_reflex::VERDICTS, ())] {
        said.extend(fs::read(data_file(&h, file)).unwrap_or_default());
        said.extend(fs::read(data_file(&h, &format!("{file}-wal"))).unwrap_or_default());
    }
    for secret in &secrets {
        assert!(!shows(&said, secret), "a secret is in what brain wrote");
    }
    // The file the holds are kept in beside the store says who is held by hash, and no number.
    let kept = fs::read(data_file(&h, brain_index::files::HOLDS)).unwrap();
    assert!(shows(&kept, b"\nhold "), "the hold was not kept");
    let number = [&b"15550002222"[..], b"5550002222"];
    for secret in secrets.iter().map(Vec::as_slice).chain(number) {
        assert!(!shows(&kept, secret), "a secret is in the file of holds");
    }
}

#[cfg(unix)]
#[test]
fn held_chat_leaves_search_before_any_yes_and_stays_out_after_a_no() {
    let h = home();
    hold_by_tool(&h);
    let found = search(&h);
    assert!(found.contains("elsewhere"), "{found}");
    assert!(!found.contains(SECRET), "{found}");

    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", "false"),
        ],
    );
    until(
        "the no",
        || stored(&h, "wa_holds WHERE delete_pending = 1") == 0,
        || daemon.stderr(),
    );
    daemon.wait_for_passes(1);

    assert!(h.vault.path().join(DAY).exists());
    assert_eq!((stored(&h, "wa_lines"), stored(&h, "wa_holds")), (1, 1));
    assert_eq!(owed(&h), 0);
    assert!(!search(&h).contains(SECRET));
}

#[cfg(unix)]
#[test]
fn a_yes_in_the_window_has_the_daemon_delete() {
    let h = home();
    hold_by_tool(&h);

    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", "true"),
        ],
    );

    until(
        "the deleting",
        || !h.vault.path().join(FOLDER).exists() && owed(&h) == 0,
        || daemon.stderr(),
    );
    assert_eq!(stored(&h, "wa_lines"), 0);
}

#[test]
fn the_command_holds_a_number_for_the_companys_records() {
    let h = home();

    let said = h.run(&["whatsapp", "hold", "--number", "+1 555 000 1111"]);

    assert!(
        said.contains("is deleted; its files, and what your past AI sessions quoted of it, go once brain is running."),
        "{said}"
    );
    assert_eq!(stored(&h, "wa_holds WHERE held_by = 'crm'"), 1);
    // A number typed for a chat is the person's own hold.
    h.run(&["whatsapp", "hold", "+15550002222"]);
    assert_eq!(stored(&h, "wa_holds WHERE held_by = 'person'"), 1);
    assert!(refused(&h, &["hold", "--number", "15550001111"]).contains("country code"));
    let out = h
        .brain()
        .args(["whatsapp", "hold", "Ada", "--number", "+15550001111"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn a_name_that_is_not_one_chats_holds_nothing_and_says_which_could_be_meant() {
    let h = home();
    sql(
        &h,
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
         SELECT 7, id, X'0B', 'Zebra \"club\"', 1 FROM vaults",
    );

    let (said, err) = tool(&h, json!({"action": "hold", "chat": "zebra"}));
    assert!(!err, "{said}");
    assert!(said.starts_with("nothing is held yet"), "{said}");
    assert!(said.contains(r#"#1 "Zebra Person""#), "{said}");
    assert!(said.contains(r#"#7 "Zebra \"club\"" (group)"#), "{said}");

    let said = h.run(&["whatsapp", "hold", "Nobody"]);
    assert!(said.contains("nothing is held"), "{said}");
    assert!(said.contains("country code"), "{said}");
    assert_eq!(stored(&h, "wa_holds"), 0);

    assert!(refused(&h, &["hold"]).contains("say which chat"));
    assert!(refused(&h, &["unhold"]).contains("say which chat"));
    assert!(refused(&h, &["status", "Zebra"]).contains("take a chat"));
    let (said, err) = tool(&h, json!({"action": "unlink", "chat": "Zebra"}));
    assert!(err && said.contains("take a chat"), "{said}");
    assert_eq!(stored(&h, "wa_holds"), 0);
}

/// A limit: the command line deletes with no window, whoever runs it, with no terminal too.
#[test]
fn the_command_line_deletes_at_once_with_no_window() {
    let h = home();

    h.run(&["whatsapp", "hold", "Zebra Person"]);

    assert_eq!(stored(&h, "wa_holds WHERE delete_pending = 1"), 0);
    assert_eq!(stored(&h, "wa_lines"), 0);
}

/// Two past sessions, read: one where Claude quoted the held chat, one about something else.
fn sessions_read(h: &Home) {
    h.run(&["transcripts", "on"]);
    let quoted = turn(
        "s1",
        "u1",
        &work("kiln"),
        ago(3600),
        "what did Zebra say",
        &format!("Zebra said {SECRET}"),
    );
    session(h, "-work-kiln", "s1", &quoted);
    let other = turn(
        "s2",
        "u2",
        &work("loom"),
        ago(3600),
        "how is the loom",
        "the loom is fine",
    );
    session(h, "-work-loom", "s2", &other);
    h.run(&["transcripts", "run"]);
    let said = h.run(&["transcripts", "search", SECRET]);
    assert!(said.contains(SECRET), "{said}");
}

/// What brain says it finds in past sessions.
fn recalled(h: &Home, query: &str) -> String {
    h.run(&["transcripts", "search", query])
}

/// Whether any file under the notes folder holds `words`.
fn in_vault(h: &Home, words: &str) -> bool {
    let mut folders = vec![h.vault.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if shows(&fs::read(path).unwrap(), words.as_bytes()) {
                return true;
            }
        }
    }
    false
}

/// What a hold takes of a past session: the exchange that quoted the chat leaves what brain kept,
/// with its index and its log, and so do the calls that were answered from it. What is of another
/// subject stays. Nothing of the chat is in a file or in the daemon's log once it is done.
#[test]
fn a_hold_takes_what_a_past_session_quoted() {
    let h = home();
    sessions_read(&h);
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let found = Mcp::start_with(&h, &[("ORT_DYLIB_PATH", &ort)])
        .text("search_my_brain", json!({"query": "what did Zebra say"}))
        .0;
    assert!(found.contains(&format!("Zebra said {SECRET}")), "{found}");
    assert!(!on_disk(&h, "session:s1").is_empty(), "no trace names s1");

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    until(
        "the deleting",
        || !h.vault.path().join(FOLDER).exists() && owed(&h) == 0,
        || daemon.stderr(),
    );

    assert!(!recalled(&h, SECRET).contains(SECRET));
    assert!(recalled(&h, "loom").contains("the loom is fine"));
    assert_eq!(on_disk(&h, SECRET), Vec::<String>::new());
    assert_eq!(on_disk(&h, "session:s1"), Vec::<String>::new());
    assert!(!in_vault(&h, SECRET));
    let said = daemon.stderr();
    assert!(!said.contains(SECRET) && !said.contains("Zebra"), "{said}");
}

/// A session still being written when the chat is held may already quote it, and is read only
/// ten minutes after its last word: the hold reads it now, so that it is not read later with the
/// words in it.
#[test]
fn a_session_still_open_when_the_chat_is_held_is_purged_too() {
    let h = home();
    h.run(&["transcripts", "on"]);
    let open = turn(
        "s1",
        "u1",
        &work("kiln"),
        ago(30),
        "what did Zebra say",
        &format!("Zebra said {SECRET}"),
    );
    let file = session(&h, "-work-kiln", "s1", &open);
    settle(&file, 30);
    h.run(&["transcripts", "run"]);
    assert!(!recalled(&h, SECRET).contains(SECRET), "not read yet");

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    until("the deleting", || owed(&h) == 0, || daemon.stderr());

    // The session ends, and is read as it is: the exchange it quoted in is refused.
    settle(&file, 3600);
    h.run(&["transcripts", "run"]);
    assert!(!recalled(&h, SECRET).contains(SECRET));
    assert_eq!(on_disk(&h, SECRET), Vec::<String>::new());
}

/// The hold reads an open session early only for the words it owes: a daemon with none owed
/// leaves it for when it is quiet, as it always did.
#[test]
fn a_session_still_open_is_not_read_early_when_nothing_is_owed() {
    let h = home();
    h.run(&["transcripts", "on"]);
    let open = turn(
        "s1",
        "u1",
        &work("kiln"),
        ago(30),
        "what did Zebra say",
        &format!("Zebra said {SECRET}"),
    );
    let file = session(&h, "-work-kiln", "s1", &open);
    settle(&file, 30);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    daemon.wait_for_passes(1);

    std::thread::sleep(std::time::Duration::from_secs(2));

    assert!(!recalled(&h, SECRET).contains(SECRET));
}

/// A limit: with reading off when the chat is held, what was kept goes, and a session file brain
/// had not read is read as it is once reading is on again.
#[test]
fn a_hold_while_reading_is_off_leaves_the_sessions_to_be_read_later() {
    let h = home();
    sessions_read(&h);
    h.run(&["transcripts", "off"]);
    let quoted = turn(
        "s3",
        "u3",
        &work("kiln"),
        ago(7200),
        "what did Zebra say",
        &format!("Zebra said {SECRET}"),
    );
    session(&h, "-work-kiln", "s3", &quoted);

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    until("the deleting", || owed(&h) == 0, || daemon.stderr());
    assert!(!recalled(&h, SECRET).contains(SECRET));
    h.run(&["transcripts", "on"]);
    h.run(&["transcripts", "run"]);

    assert!(recalled(&h, SECRET).contains(SECRET));
}

/// A store of sessions brain cannot read keeps what it owes it, says so without a word of the
/// chat, and is done once the store is set aside.
#[test]
fn a_store_of_sessions_that_cannot_be_read_holds_the_queue_and_says_nothing_of_the_chat() {
    let h = home();
    fs::write(data_file(&h, "transcripts.db"), b"not a database at all").unwrap();

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    // The pass that reads sessions says so too, as sessions; this is the hold's own.
    until(
        "the complaint",
        || {
            let said = daemon.stderr();
            said.lines()
                .any(|l| l.starts_with("whatsapp: ") && l.contains("transcripts.db"))
        },
        || daemon.stderr(),
    );
    assert_eq!(stored(&h, "wa_quoted"), 1);
    let said = daemon.stderr();
    assert!(!said.contains(SECRET) && !said.contains("Zebra"), "{said}");

    h.run(&["transcripts", "reset"]);
    until(
        "the queue",
        || stored(&h, "wa_quoted") == 0,
        || daemon.stderr(),
    );
}

/// The calls are taken from the traces before the exchanges are taken, so that one that fails
/// leaves the exchange to be found by the next try, and the words owed.
#[test]
fn what_could_not_be_purged_from_the_traces_is_tried_again_with_its_exchange_still_found() {
    let h = home();
    sessions_read(&h);
    let traces = data_file(&h, brain_reflex::TRACES);
    fs::write(&traces, b"not a database at all").unwrap();

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    until(
        "the complaint",
        || {
            daemon
                .stderr()
                .contains("could not be purged from the traces")
        },
        || daemon.stderr(),
    );
    assert!(recalled(&h, SECRET).contains(SECRET));
    assert_eq!(stored(&h, "wa_quoted"), 1);

    fs::remove_file(&traces).unwrap();
    until("the queue", || owed(&h) == 0, || daemon.stderr());
    assert!(!recalled(&h, SECRET).contains(SECRET));
}

/// What is taken may stay in the log of a store another program holds open, so the words stay
/// owed until it is let go.
#[test]
fn words_are_owed_while_another_program_holds_the_sessions_log() {
    let h = home();
    sessions_read(&h);
    let other = rusqlite::Connection::open(data_file(&h, "transcripts.db")).unwrap();
    other
        .execute_batch("BEGIN; SELECT count(*) FROM exchanges")
        .unwrap();

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    until(
        "the exchange to go",
        || !recalled(&h, SECRET).contains(SECRET),
        || daemon.stderr(),
    );
    // A look waits as long as the store's busy time for the log, and then owes the words still.
    std::thread::sleep(std::time::Duration::from_secs(7));
    assert_eq!(stored(&h, "wa_quoted"), 1);

    other.execute_batch("COMMIT").unwrap();
    until(
        "the queue",
        || stored(&h, "wa_quoted") == 0,
        || daemon.stderr(),
    );
}

/// A session file that cannot be opened may quote the chat, and is read with the words in it
/// once it can be, so the words stay owed until it is read.
#[cfg(unix)]
#[test]
fn a_session_file_that_cannot_be_read_keeps_the_words_owed_until_it_can_be() {
    use std::os::unix::fs::PermissionsExt;

    let h = home();
    sessions_read(&h);
    let quoted = turn(
        "s3",
        "u3",
        &work("kiln"),
        ago(7200),
        "what did Zebra say",
        &format!("Zebra said {SECRET}"),
    );
    let file = session(&h, "-work-kiln", "s3", &quoted);
    let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    // What was read is taken at once, and what could not be opened keeps the words owed.
    until(
        "the exchange to go",
        || !recalled(&h, SECRET).contains(SECRET),
        || daemon.stderr(),
    );
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(stored(&h, "wa_quoted"), 1);

    mode(0o600);
    until(
        "the queue",
        || stored(&h, "wa_quoted") == 0,
        || daemon.stderr(),
    );
    assert!(!recalled(&h, SECRET).contains(SECRET));
}

/// A held chat's folder, and so its name, is on record while a file of the person's keeps it
/// standing and gone from it once it is not; a look that cannot tell whether it stands says so
/// without a path or a name, and leaves the record as it is.
#[cfg(unix)]
#[test]
fn a_held_chats_folder_leaves_the_record_when_it_is_gone_and_stays_while_it_cannot_be_looked_for() {
    use std::os::unix::fs::PermissionsExt;

    let h = home();
    h.put(&format!("{FOLDER}/mine.md"), "walrus kept beside it\n");
    let folders = || stored(&h, "wa_folders");
    let chats = h.vault.path().join("0-inbox/whatsapp");
    let mode = |mode| fs::set_permissions(&chats, fs::Permissions::from_mode(mode)).unwrap();

    h.run(&["whatsapp", "hold", "Zebra Person"]);
    let daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", "false"),
        ],
    );
    until("the deleting", || owed(&h) == 0, || daemon.stderr());
    assert_eq!(
        folders(),
        1,
        "the folder stands with a file of the person's"
    );

    mode(0o000);
    let said = "brain could not look for the folder of a held chat";
    until(
        "the look to be said",
        || daemon.stderr().contains(said),
        || daemon.stderr(),
    );
    assert_eq!(folders(), 1);
    let log = daemon.stderr();
    assert!(!log.contains("zebra") && !log.contains("Zebra"), "{log}");
    mode(0o755);

    fs::remove_dir_all(h.vault.path().join(FOLDER)).unwrap();
    until("the name to go", || folders() == 0, || daemon.stderr());
}

/// A yes in the window is the hold taking effect, and takes what sessions quoted; a no keeps it.
#[cfg(unix)]
#[test]
fn what_a_session_quoted_goes_with_a_yes_and_stays_with_a_no() {
    let h = home();
    sessions_read(&h);
    hold_by_tool(&h);
    let no = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", "false"),
        ],
    );
    until(
        "the no",
        || stored(&h, "wa_holds WHERE delete_pending = 1") == 0,
        || no.stderr(),
    );
    no.wait_for_passes(1);
    assert!(recalled(&h, SECRET).contains(SECRET));
    drop(no);

    hold_by_tool(&h);
    let yes = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", "true"),
        ],
    );
    until(
        "the deleting",
        || owed(&h) == 0 && stored(&h, "wa_lines") == 0,
        || yes.stderr(),
    );

    assert!(!recalled(&h, SECRET).contains(SECRET));
}

#[test]
fn with_brain_running_the_command_says_it_is_deleted() {
    let h = home();
    let _daemon =
        brain_platform::fs::Lock::acquire(&data_file(&h, brain_index::files::DAEMON_LOCK)).unwrap();

    let said = h.run(&["whatsapp", "hold", "Zebra Person"]);

    assert_eq!(
        said,
        "brain keeps that chat out: nothing more is recorded, and what brain had of it is \
         deleted. Copies brain made of its own records may still hold it\n"
    );
}

#[test]
fn unhold_asks_a_running_daemon_for_a_window() {
    let h = home();
    h.run(&["whatsapp", "hold", "+15550001111"]);
    let said = refused(&h, &["unhold", "+15550001111"]);
    assert_eq!(stored(&h, "wa_holds WHERE lift_at IS NOT NULL"), 0);
    if !dialog::supported() {
        assert!(said.contains("macOS only"), "{said}");
        return;
    }
    assert!(said.contains("brain is not running"), "{said}");
    let _daemon =
        brain_platform::fs::Lock::acquire(&data_file(&h, brain_index::files::DAEMON_LOCK)).unwrap();

    let said = h.run(&["whatsapp", "unhold", "+15550001111"]);

    assert!(said.contains("asking on your screen"), "{said}");
    assert_eq!(stored(&h, "wa_holds WHERE lift_at IS NOT NULL"), 1);
    let said = h.run(&["whatsapp", "unhold", "--number", "+15550001111"]);
    assert!(said.contains("not held"), "{said}");
    assert!(said.contains("you hold it yourself"), "{said}");
    let said = h.run(&["whatsapp", "unhold", "+15550003333"]);
    assert_eq!(said, "that chat is not held\n");
    let said = h.run(&["whatsapp", "unhold", "Nobody"]);
    assert_eq!(
        said,
        "brain keeps no chat out under that name. Give the whole name as it was, or the number \
         with + and the country code\n"
    );
}

/// A voice note's line holds the way to its audio, and the store's hashes stand for people: none
/// of those, nor a key of the link, is in anything the daemon writes into the notes folder.
#[test]
fn key_and_session_bytes_appear_nowhere_in_the_vault() {
    let h = indexed(&[("a.md", "pelican\n")]);
    sql(
        &h,
        "INSERT INTO wa_account(id, vault, state, reviewed) SELECT 1, id, 'linked', 1 FROM vaults",
    );
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let session = SessionStore::new(
        Store::open(&h.home.path().join("data")).unwrap(),
        Keys.get(Item::Session).unwrap(),
        Keys.get(Item::Names).unwrap(),
    )
    .unwrap();
    let mut device = Device::new();
    device.pn = Some("15550000001:3@s.whatsapp.net".parse().unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(session.save(&device)).unwrap();
    let shape = serde_json::to_value(&device).unwrap();
    let (chat, sender, media) = ([0xc4_u8; 32], [0xd5_u8; 32], b"quokka-media-way");
    let mut secrets = vec![
        SESSION_KEY.to_vec(),
        NAMES_KEY.to_vec(),
        chat.to_vec(),
        sender.to_vec(),
        media.to_vec(),
    ];
    for name in ["noise_key", "identity_key", "signed_pre_key"] {
        let bytes: Vec<u8> = serde_json::from_value(shape[name].clone()).unwrap();
        secrets.push(bytes[..32].to_vec());
    }
    store
        .wa_write(|tx| {
            let id = tx.chat(&chat, "Ana", false)?;
            tx.line(&brain_index::whatsapp::WaLine {
                chat: id,
                sender: &sender,
                msg_id: "quokka-message-id",
                at: jiff::Timestamp::UNIX_EPOCH,
                day: "2026-12-04".parse()?,
                utc_offset: 0,
                sender_name: "Ana",
                kind: "voice",
                text: Some("[voice, 0:03]"),
                quote: None,
                media_ref: Some(media),
            })
            .map(drop)
        })
        .unwrap();
    secrets.push(b"quokka-message-id".to_vec());

    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    let note = h.vault.path().join("0-inbox/whatsapp/Ana/2026-12-04.md");
    until("the note", || note.exists(), || daemon.stderr());
    drop(daemon);

    let mut written = Vec::new();
    let mut folders = vec![h.vault.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                written.extend(path.to_string_lossy().bytes());
                written.extend(fs::read(path).unwrap());
            }
        }
    }
    assert!(shows(&written, b"[voice, 0:03]"), "the vault was not read");
    for secret in &secrets {
        assert!(!shows(&written, secret), "a secret is in the notes folder");
    }
}

/// A linked account that has the daemon unlink it, as the person's command asks.
fn unlink_with_the_daemon(h: &Home, dialog: &str) -> Daemon {
    sql(
        h,
        "INSERT INTO wa_account(id, vault, state) SELECT 1, id, 'attention' FROM vaults",
    );
    let daemon = Daemon::start_with(
        h,
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_DIALOG", dialog),
        ],
    );
    let said = h.run(&["whatsapp", "unlink"]);
    assert!(said.contains("a window on your screen"), "{said}");
    daemon
}

/// An unlink, and a yes in the window it then opens, delete what a hold of the chat deletes: its
/// lines, its notes and folder, the index and what a past session quoted. A hold of someone else
/// stays, and no chat is held that was not.
#[cfg(unix)]
#[test]
fn an_unlink_and_a_yes_in_its_window_delete_everything_a_hold_would_and_hold_nothing() {
    let h = home();
    sessions_read(&h);
    h.run(&["whatsapp", "hold", "+15550001111"]);
    let daemon = unlink_with_the_daemon(&h, "true");

    until(
        "the deleting",
        || {
            !h.vault.path().join(FOLDER).exists()
                && owed(&h) == 0
                && stored(&h, "wa_lines") == 0
                && stored(&h, "wa_account WHERE request IS NOT NULL") == 0
        },
        || daemon.stderr(),
    );

    assert_eq!((stored(&h, "wa_chats"), stored(&h, "wa_holds")), (0, 1));
    assert_eq!(stored(&h, "wa_account WHERE state = 'unlinked'"), 1);
    let found = search(&h);
    assert!(found.contains("elsewhere"), "{found}");
    assert!(!found.contains(SECRET), "{found}");
    assert!(!recalled(&h, SECRET).contains(SECRET));
    assert!(recalled(&h, "loom").contains("the loom is fine"));
    // Nothing of the words is left in a database, a log or a note.
    assert_eq!(on_disk(&h, SECRET), Vec::<String>::new());
    assert!(!in_vault(&h, SECRET));
}

/// A no leaves all of it, and the window is not asked again.
#[cfg(unix)]
#[test]
fn an_unlink_and_a_no_in_its_window_keep_everything() {
    let h = home();
    sessions_read(&h);
    let daemon = unlink_with_the_daemon(&h, "false");

    until(
        "the no",
        || stored(&h, "wa_account WHERE request IS NOT NULL") == 0,
        || daemon.stderr(),
    );
    daemon.wait_for_passes(1);

    assert!(h.vault.path().join(DAY).exists());
    assert_eq!(stored(&h, "wa_lines"), 1);
    assert_eq!(owed(&h), 0);
    assert!(search(&h).contains(SECRET));
    assert!(recalled(&h, SECRET).contains(SECRET));
}
