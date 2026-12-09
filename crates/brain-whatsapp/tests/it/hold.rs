//! Holds over brain's store, with a fake Keychain and synthetic addresses.

use std::fs;
use std::sync::{Condvar, Mutex};

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store};
use brain_index::whatsapp::WaRequest;
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use brain_whatsapp::hold::{self, ChatRef, Delete, Held, HeldBy, HoldOutcome, NamesLost, Unheld};
use brain_whatsapp::{SessionStore, chat_hash};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::Connection;
use whatsapp_rust::Jid;
use whatsapp_rust::types::events::{ContactUpdate, Event, InboundMessage};
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::{
    DeviceStore, LidPnMappingEntry, MsgSecretEntry, MsgSecretStore, ProtocolStore,
};
use whatsapp_rust::wacore::types::message::{MessageInfo, MessageSource};
use whatsapp_rust::waproto::whatsapp as wa;

pub(crate) const PN: &str = "15550001111@s.whatsapp.net";
pub(crate) const LID: &str = "999000111@lid";
pub(crate) const OTHER: &str = "15550002222@s.whatsapp.net";
pub(crate) const GROUP: &str = "120363000000000001@g.us";
pub(crate) const OWN: &str = "15550009999@s.whatsapp.net";

/// The two Keychain items, each there or not.
pub(crate) struct Chain(Mutex<[Option<[u8; 32]>; 2]>);

impl Chain {
    pub(crate) fn new() -> Chain {
        Chain(Mutex::new([Some([0x11; 32]), Some([0x22; 32])]))
    }

    fn set(&self, item: Item, key: Option<[u8; 32]>) {
        self.0.lock().unwrap()[item as usize] = key;
    }
}

impl Keychain for Chain {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        let held = self.0.lock().unwrap()[item as usize];
        held.map(Vec::from).ok_or(KeyError::Missing)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.set(item, Some(bytes.try_into().unwrap()));
        Ok(())
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.set(item, None);
        Ok(())
    }
}

pub(crate) fn names() -> Key {
    Chain::new().get(Item::Names).unwrap()
}

pub(crate) fn hash(chat: &str) -> [u8; 32] {
    chat_hash(&names(), &chat.parse().unwrap())
}

pub(crate) fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

pub(crate) struct Home {
    pub(crate) data: tempfile::TempDir,
    chain: Chain,
}

/// A store with one vault, as setup leaves it, and no chat.
pub(crate) fn home() -> Home {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(files::STORE);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    let home = Home {
        data,
        chain: Chain::new(),
    };
    home.run("INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0)");
    home
}

impl Home {
    pub(crate) fn conn(&self) -> Connection {
        Connection::open(self.data.path().join(files::STORE)).unwrap()
    }

    pub(crate) fn run(&self, sql: &str) {
        self.conn().execute_batch(sql).unwrap();
    }

    pub(crate) fn store(&self) -> Store {
        Store::open(self.data.path()).unwrap()
    }

    fn account(&self) {
        self.run("INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', 'linked')");
    }

    /// Records the Names key, as a link does before a store has any chat.
    fn keyed(&self) {
        let any = ChatRef::parse("+15550000000").unwrap();
        hold::meant(&self.store(), &self.chain, &any).unwrap();
    }

    pub(crate) fn session(&self) -> SessionStore {
        self.keyed();
        let key = |item| self.chain.get(item).unwrap();
        SessionStore::new(self.store(), key(Item::Session), key(Item::Names)).unwrap()
    }

    /// A chat called `name` at `address`, with a line of its own words, a waiting edit and a
    /// written day.
    fn chat(&self, id: i64, address: &str, name: &str, words: &str) {
        self.keyed();
        let conn = self.conn();
        let group = address.ends_with("@g.us");
        conn.execute(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             VALUES (?1, 'v', ?2, ?3, ?4)",
            rusqlite::params![id, hash(address), name, group],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wa_folders(vault, dir, jid_hash) VALUES ('v', ?1, ?2)",
            rusqlite::params![format!("dir-{id}"), hash(address)],
        )
        .unwrap();
        self.line(id, address, "m1", "2026-12-04", words);
        conn.execute(
            "INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
             VALUES (?1, ?2, 'm2', 'text', ?3, 0, 0)",
            rusqlite::params![id, hash(address), words],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (?1, '2026-12-04', 1, ?2, X'00', 'x')",
            rusqlite::params![id, format!("inbox/whatsapp/dir-{id}/2026-12-04.md")],
        )
        .unwrap();
    }

    fn line(&self, chat: i64, sender: &str, id: &str, day: &str, words: &str) {
        self.conn()
            .execute(
                "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
                 VALUES (?1, ?2, ?3, 0, ?4, 'text', ?5)",
                rusqlite::params![chat, hash(sender), id, day, words],
            )
            .unwrap();
    }

    pub(crate) fn text(&self, sql: &str) -> Vec<String> {
        let conn = self.conn();
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    pub(crate) fn count(&self, table: &str) -> i64 {
        self.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    pub(crate) fn held_by(&self, address: &str) -> Vec<(String, bool)> {
        let conn = self.conn();
        let mut st = conn
            .prepare(
                "SELECT held_by, delete_pending FROM wa_holds WHERE jid_hash = ?1
                 ORDER BY held_by",
            )
            .unwrap();
        let rows = st
            .query_map([hash(address)], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Whether the store's database or its log holds `words`, once the daemon has taken what past
    /// sessions quoted: the words of what a hold or a delete took wait in the queue for that, which
    /// a test of the queue looks at before it is emptied.
    pub(crate) fn on_disk(&self, words: &str) -> bool {
        let owed: Vec<i64> = self
            .store()
            .wa_quoted()
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        self.store().wa_quoted_done(&owed).unwrap();
        [files::STORE.to_string(), format!("{}-wal", files::STORE)]
            .iter()
            .filter_map(|name| fs::read(self.data.path().join(name)).ok())
            .any(|bytes| bytes.windows(words.len()).any(|w| w == words.as_bytes()))
    }

    pub(crate) fn set(&self, chat: &str, by: HeldBy, delete: Delete) -> HoldOutcome {
        let chat = ChatRef::parse(chat).unwrap();
        let held = Held { by, delete };
        hold::set(self.store(), &self.chain, &chat, held, at(100)).unwrap()
    }

    fn unhold(&self, chat: &str, by: HeldBy) -> Unheld {
        let chat = ChatRef::parse(chat).unwrap();
        hold::unhold(self.store(), &self.chain, &chat, by, at(100)).unwrap()
    }

    /// Whether a line `sender` writes in `chat` is dropped, as the transaction that would
    /// insert it asks.
    pub(crate) fn drops(&self, chat: &str, sender: &str) -> bool {
        let jid = |address: &str| address.parse::<Jid>().unwrap();
        self.store()
            .wa_write(|tx| hold::is_held_in(tx, &names(), &jid(chat), &jid(sender)))
            .unwrap()
    }

    fn pending_rows(&self) -> i64 {
        self.conn()
            .query_row(
                "SELECT count(*) FROM wa_session WHERE substr(key, 1, 1) = X'12'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
}

pub(crate) fn done(waits: bool) -> HoldOutcome {
    HoldOutcome::Held { waits }
}

pub(crate) fn mapping(lid: &str, phone: &str) -> LidPnMappingEntry {
    LidPnMappingEntry {
        lid: lid.into(),
        phone_number: phone.into(),
        created_at: 1,
        updated_at: 1,
        learning_source: "usync".into(),
    }
}

async fn pend(session: &SessionStore, chat: &str, sender: &str, id: &str) {
    session
        .store_pending_inbound(chat, sender, id, b"quokka pending words")
        .await
        .unwrap();
}

#[test]
fn hold_leaves_no_text_in_the_stores_free_pages() {
    let h = home();
    h.chat(1, PN, "Quokka Person", "quokka-secret-words");
    h.chat(2, OTHER, "Bo", "kept words");
    assert!(h.on_disk("quokka-secret-words"));
    // Another has the store open, as the daemon does, so no close empties the log.
    let daemon = h.store();
    daemon.wa_chats().unwrap();

    assert_eq!(
        h.set("quokka person", HeldBy::Person, Delete::Now),
        done(false)
    );

    for words in ["quokka-secret-words", "Quokka Person"] {
        assert!(!h.on_disk(words), "{words}");
    }
    assert_eq!(h.text("SELECT text FROM wa_lines"), ["kept words"]);
    assert_eq!(h.count("wa_pending"), 1);
    assert_eq!(h.count("wa_days"), 1);
}

#[test]
fn held_chat_has_only_jid_and_held_by() {
    let h = home();
    h.chat(1, PN, "Quokka Person", "quokka-secret-words");

    h.set("Quokka Person", HeldBy::Person, Delete::Now);

    assert_eq!(h.count("wa_chats"), 0);
    let rows: i64 = h
        .conn()
        .query_row(
            "SELECT count(*) FROM wa_holds WHERE jid_hash = ?1 AND held_by = 'person'
             AND delete_pending = 0 AND lift_at IS NULL AND lift_tail IS NULL
             AND length(name_hash) = 32",
            [hash(PN)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((rows, h.count("wa_holds")), (1, 1));
    assert!(!h.on_disk("Quokka Person"));
    assert!(!h.on_disk("15550001111"));
}

#[test]
fn the_files_brain_wrote_of_a_held_chat_are_queued_for_the_daemon_and_its_folders_after_them() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    // A day with no path must not queue the folder every note is in.
    h.run(
        "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
         VALUES (1, '2026-12-03', 1, '', X'00', 'x')",
    );

    h.set("Ada", HeldBy::Person, Delete::Now);

    // The day, its copy in the archive, and the file that says whose the folder is.
    assert_eq!(
        h.text("SELECT path FROM wa_purge WHERE vault = 'v' ORDER BY path"),
        [
            "_archive/inbox/whatsapp/dir-1/2026-12-04.md",
            "inbox/whatsapp/dir-1/.brain-chat",
            "inbox/whatsapp/dir-1/2026-12-04.md",
        ]
    );
    // The folders go only if nothing else is left in them.
    assert_eq!(
        h.text("SELECT path FROM wa_purge_dirs WHERE vault = 'v' ORDER BY path"),
        ["_archive/inbox/whatsapp/dir-1", "inbox/whatsapp/dir-1"]
    );

    // Notes saved at the top of the vault.
    h.run(
        "UPDATE vaults SET save_folder = '';
         DELETE FROM wa_purge; DELETE FROM wa_purge_dirs; DELETE FROM wa_holds",
    );
    h.chat(2, OTHER, "Bo", "words");
    h.set("Bo", HeldBy::Person, Delete::Now);
    assert_eq!(
        h.text("SELECT path FROM wa_purge_dirs WHERE path LIKE '%dir-2' ORDER BY path"),
        ["_archive/whatsapp/dir-2", "whatsapp/dir-2"]
    );
    assert_eq!(
        h.text("SELECT path FROM wa_purge WHERE path LIKE '%.brain-chat'"),
        ["whatsapp/dir-2/.brain-chat"]
    );
}

/// The folder stays on record as the held chat's, whatever the hold took of it: that record keeps
/// all of the folder out of search while the chat is held.
#[test]
fn a_held_chats_folder_stays_on_record_for_the_chat() {
    let h = home();
    h.chat(1, PN, "Ada", "words");

    h.set("Ada", HeldBy::Person, Delete::Now);

    let folders: i64 = h
        .conn()
        .query_row(
            "SELECT count(*) FROM wa_folders WHERE jid_hash = ?1 AND dir = 'dir-1'",
            [hash(PN)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(folders, 1);
}

/// A day is queued when brain wrote it, or said it was about to, and not when its record only
/// says a file of the person's stood where it would have written.
#[test]
fn a_file_brain_never_wrote_is_not_queued() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.run(
        "DELETE FROM wa_days;
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, claim_hash, stopped,
                             rendered_at) VALUES
            (1, '2026-12-01', 1, 'inbox/whatsapp/dir-1/theirs.md', X'', NULL, 1, 'x'),
            (1, '2026-12-02', 1, 'inbox/whatsapp/dir-1/about-to-write.md', X'', X'AA', 0, 'x'),
            (1, '2026-12-03', 1, 'inbox/whatsapp/dir-1/written.md', X'01', NULL, 0, 'x'),
            (1, '2026-12-04', 1, 'inbox/whatsapp/dir-1/edited.md', X'02', NULL, 1, 'x'),
            (1, '2026-12-05', 1, 'inbox/whatsapp/dir-1/about-to-remove.md', X'03', X'', 0, 'x')",
    );

    h.set("Ada", HeldBy::Person, Delete::Now);

    let queued = h.text(
        "SELECT path FROM wa_purge WHERE vault = 'v' AND path NOT LIKE '_archive/%'
         AND path NOT LIKE '%.brain-chat' ORDER BY path",
    );
    assert_eq!(
        queued,
        [
            "inbox/whatsapp/dir-1/about-to-remove.md",
            "inbox/whatsapp/dir-1/about-to-write.md",
            "inbox/whatsapp/dir-1/edited.md",
            "inbox/whatsapp/dir-1/written.md",
        ]
    );
}

#[test]
fn a_hold_that_waits_for_a_yes_keeps_what_brain_has() {
    let h = home();
    h.chat(1, PN, "Ada", "words");

    assert_eq!(h.set("Ada", HeldBy::Person, Delete::OnAYes), done(true));

    assert_eq!(h.held_by(PN), [("person".to_string(), true)]);
    // It is none of the chats brain lists.
    assert_eq!(h.store().wa_chats().unwrap(), []);
    for table in ["wa_chats", "wa_lines", "wa_pending", "wa_days"] {
        assert_eq!(h.count(table), 1, "{table}");
    }
    assert_eq!(h.count("wa_purge"), 0);
    assert!(h.drops(PN, PN));
    // The person's own command does not wait.
    assert_eq!(h.set("Ada", HeldBy::Person, Delete::Now), done(false));
    assert_eq!(h.held_by(PN), [("person".to_string(), false)]);
    assert_eq!(h.count("wa_lines"), 0);
}

#[test]
fn a_hold_with_nothing_to_delete_waits_for_nothing() {
    let h = home();
    h.keyed();
    h.run(&format!(
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
         VALUES (1, 'v', X'{}', 'Ada', 0)",
        hash(PN).map(|b| format!("{b:02x}")).concat()
    ));

    assert_eq!(h.set("Ada", HeldBy::Person, Delete::OnAYes), done(false));

    assert_eq!(h.count("wa_chats"), 0);
    assert_eq!(h.held_by(PN), [("person".to_string(), false)]);
}

/// Any one of them is something to lose: a folder may hold what the person put there.
#[test]
fn a_folder_a_line_an_edit_or_a_day_each_wait_for_a_yes() {
    for (kept, gone) in [
        ("a folder", &["wa_lines", "wa_pending", "wa_days"][..]),
        ("a line", &["wa_pending", "wa_days"]),
        ("an edit", &["wa_lines", "wa_days"]),
        ("a day", &["wa_lines", "wa_pending"]),
    ] {
        let h = home();
        h.chat(1, PN, "Ada", "words");
        for table in gone {
            h.run(&format!("DELETE FROM {table}"));
        }
        if kept != "a folder" {
            h.run("DELETE FROM wa_folders");
        }

        let outcome = h.set("Ada", HeldBy::Person, Delete::OnAYes);

        assert_eq!(outcome, done(true), "{kept}");
        assert_eq!((h.count("wa_chats"), h.count("wa_purge")), (1, 0));
    }
}

/// What a hold would take from other chats waits for the same yes as the address's own chat,
/// which these have none of.
#[test]
fn an_agents_hold_waits_before_taking_what_other_chats_keep_of_someone() {
    let quote = "UPDATE wa_lines SET quote = 'quokka quoted', quote_chat = ?1";
    let author = "UPDATE wa_lines SET quote = 'quokka quoted', quote_author = ?1";
    let sender = "UPDATE wa_lines SET sender = ?1";
    let pending = "UPDATE wa_pending SET sender = ?1";
    // The person's own hold keeps their words in groups, so there is nothing to ask.
    for (case, by, sql, waits) in [
        ("their chat quoted", HeldBy::Person, quote, true),
        ("their words quoted", HeldBy::Crm, author, true),
        ("their line in a group", HeldBy::Crm, sender, true),
        ("their edit waiting in a group", HeldBy::Crm, pending, true),
        ("their words quoted", HeldBy::Person, author, false),
        ("their line in a group", HeldBy::Person, sender, false),
        (
            "their edit waiting in a group",
            HeldBy::Person,
            pending,
            false,
        ),
    ] {
        let case = format!("{case} {by:?}");
        let h = home();
        h.chat(1, GROUP, "Book club", "quokka words");
        h.conn().execute(sql, [hash(OTHER)]).unwrap();
        let kept = |h: &Home| {
            h.text(
                "SELECT coalesce(quote, '') || hex(sender) FROM wa_lines
                 UNION ALL SELECT hex(sender) FROM wa_pending",
            )
        };
        let before = kept(&h);

        let outcome = h.set("+15550002222", by, Delete::OnAYes);

        assert_eq!(outcome, done(waits), "{case}");
        assert_eq!(kept(&h), before, "{case}: nothing goes before a yes");
        if waits {
            let store = h.store();
            let asked = store.wa_deletes_asked().unwrap();
            let asked: Vec<_> = asked.into_iter().map(|(_, address)| address).collect();
            assert_eq!(asked, [hash(OTHER).to_vec()], "{case}");
            store.wa_answer_delete(&asked, true, at(200)).unwrap();
            assert_ne!(kept(&h), before, "{case}: the yes takes it");
        }
    }
}

#[test]
fn a_yes_given_after_the_hold_was_lifted_deletes_nothing() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.set("Ada", HeldBy::Person, Delete::OnAYes);
    let store = h.store();
    // The window about deleting is up.
    let asked: Vec<_> = store.wa_deletes_asked().unwrap();
    let hashes: Vec<_> = asked.into_iter().map(|(_, hash)| hash).collect();
    assert_eq!(hashes, [hash(PN).to_vec()]);
    h.unhold("Ada", HeldBy::Person);
    store
        .wa_answer_lift(&store.wa_lifts(at(0)).unwrap(), true)
        .unwrap();

    store.wa_answer_delete(&hashes, true, at(200)).unwrap();

    assert_eq!((h.count("wa_lines"), h.count("wa_purge")), (1, 0));
}

#[test]
fn ambiguous_name_holds_nothing_and_lists_candidates() {
    let h = home();
    h.chat(1, PN, "Ada Lovelace", "one");
    h.chat(2, OTHER, "Ada Byron", "two");
    h.chat(3, GROUP, "Book club", "three");
    h.chat(4, "15550003333@s.whatsapp.net", "book Club", "four");
    let listed = |outcome: HoldOutcome| match outcome {
        HoldOutcome::Candidates(chats) => chats
            .into_iter()
            .map(|c| (c.id, c.name, c.group))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };

    assert_eq!(
        listed(h.set("ada", HeldBy::Person, Delete::Now)),
        [
            (2, "Ada Byron".to_string(), false),
            (1, "Ada Lovelace".to_string(), false)
        ]
    );
    assert_eq!(
        listed(h.set("Book club", HeldBy::Person, Delete::Now)),
        [
            (3, "Book club".to_string(), true),
            (4, "book Club".to_string(), false)
        ]
    );
    // Part of one name is not that name.
    assert_eq!(
        listed(h.set("lovelace", HeldBy::Person, Delete::Now)),
        [(1, "Ada Lovelace".to_string(), false)]
    );
    for nobody in ["Charles", "", "   "] {
        assert_eq!(
            h.set(nobody, HeldBy::Person, Delete::Now),
            HoldOutcome::Nothing,
            "{nobody:?}"
        );
    }
    assert_eq!((h.count("wa_holds"), h.count("wa_lines")), (0, 4));

    // Its number among the listed ones picks it.
    assert_eq!(h.set("#4", HeldBy::Person, Delete::Now), done(false));
    assert_eq!(
        h.text("SELECT name FROM wa_chats WHERE id IN (3, 4)"),
        ["Book club"]
    );
    assert_eq!(
        h.set("#99", HeldBy::Person, Delete::Now),
        HoldOutcome::Nothing
    );
    // A whole name, in any case, is that chat though another name holds it.
    assert_eq!(
        h.set("ADA LOVELACE", HeldBy::Person, Delete::Now),
        done(false)
    );
    assert_eq!(h.count("wa_chats"), 2);
    h.chat(5, "15550004444@s.whatsapp.net", "Ada", "five");
    assert_eq!(h.set("ada", HeldBy::Person, Delete::Now), done(false));
    assert_eq!(h.count("wa_chats"), 2);
}

#[test]
fn a_number_is_read_with_its_country_code_however_it_is_spaced() {
    let digits = ChatRef::Number("15550001111".into());
    for spelled in ["+15550001111", " +1 (555) 000-1111 ", "+1.555.000.1111"] {
        assert_eq!(ChatRef::parse(spelled).unwrap(), digits, "{spelled}");
        assert_eq!(ChatRef::number(spelled).unwrap(), digits, "{spelled}");
    }
    assert_eq!(
        ChatRef::parse("1555").unwrap(),
        ChatRef::Name("1555".into())
    );
    assert!(ChatRef::number("15550001111").is_err());
    for wrong in ["+123456", "+1234567890123456", "+1555000111x", "+"] {
        assert!(ChatRef::parse(wrong).is_err(), "{wrong}");
        assert!(ChatRef::number(wrong).is_err(), "{wrong}");
    }
    for fine in ["+1234567", "+123456789012345"] {
        assert!(ChatRef::parse(fine).is_ok(), "{fine}");
    }
}

#[test]
fn a_number_nobody_has_seen_is_held() {
    let h = home();

    assert_eq!(h.set("+15550001111", HeldBy::Crm, Delete::Now), done(false));

    assert!(h.drops(PN, PN));
    assert!(h.drops("15550001111:7@s.whatsapp.net", OTHER));
    assert!(h.drops("15550001111@hosted", OTHER));
    assert!(!h.drops(OTHER, OTHER));
}

#[tokio::test]
async fn hold_by_number_matches_every_chat_with_that_number() {
    let h = home();
    h.chat(1, PN, "Ada", "words by number");
    h.chat(2, LID, "Ada elsewhere", "words by linked id");
    h.chat(3, OTHER, "Bo", "kept words");
    h.session()
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    h.set("+15550001111", HeldBy::Person, Delete::Now);

    assert_eq!(h.text("SELECT name FROM wa_chats"), ["Bo"]);
    assert!(h.drops(LID, LID) && h.drops(PN, PN));
    assert_eq!(h.count("wa_holds"), 2);
}

#[tokio::test]
async fn a_hold_by_name_covers_the_other_address_of_that_person() {
    let h = home();
    h.chat(1, LID, "Ada", "words by linked id");
    h.session()
        .put_lid_mappings(&[
            mapping("999000111", "15550001111"),
            // The number's earlier linked id.
            mapping("999000222", "15550001111"),
            mapping("999000333", "15550002222"),
        ])
        .await
        .unwrap();

    h.set("Ada", HeldBy::Person, Delete::Now);

    for address in [PN, LID, "999000222@lid"] {
        assert!(h.drops(address, address), "{address}");
    }
    assert!(!h.drops("999000333@lid", "999000333@lid"));
}

#[tokio::test]
async fn a_linked_id_learned_after_a_hold_is_held_too() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.set("+15550002222", HeldBy::Crm, Delete::Now);
    h.chat(1, LID, "Ada", "recorded before brain knew");
    h.chat(2, "999000333@lid", "Bo", "quokka-crm-words");
    // Another has the store open, so no close empties the log.
    let daemon = h.store();
    daemon.wa_chats().unwrap();
    let session = h.session();
    pend(&session, GROUP, "999000333@lid", "m1").await;

    session
        .put_lid_mappings(&[
            mapping("999000111", "15550001111"),
            mapping("999000333", "15550002222"),
        ])
        .await
        .unwrap();

    assert!(h.drops(LID, LID));
    // The person is asked before what they typed a number for goes; the company's records are
    // not.
    assert_eq!(h.held_by(LID), [("person".to_string(), true)]);
    assert_eq!(h.held_by("999000333@lid"), [("crm".to_string(), false)]);
    assert_eq!(h.text("SELECT name FROM wa_chats"), ["Ada"]);
    assert_eq!(h.pending_rows(), 0);
    assert!(!h.on_disk("quokka-crm-words"));
    // The chat that went with the hold can still be named.
    assert_eq!(h.unhold("bo", HeldBy::Crm), Unheld::Asked);
}

/// Whichever of a person's addresses brain has lines under, and whichever it looks at first.
#[tokio::test]
async fn a_hold_waits_when_either_address_has_something() {
    for (address, other) in [(PN, OTHER), (LID, OTHER)] {
        let h = home();
        h.chat(1, address, "Ada", "words");
        h.session()
            .put_lid_mapping(&mapping("999000111", "15550001111"))
            .await
            .unwrap();
        let outcome = h.set("+15550001111", HeldBy::Person, Delete::OnAYes);
        assert_eq!(outcome, done(true), "{address} {other}");
    }
}

/// The link is told of a person's two addresses again and again.
#[tokio::test]
async fn a_pair_learned_again_neither_asks_again_nor_ends_an_unhold() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    let session = h.session();
    let pair = mapping("999000111", "15550001111");
    session.put_lid_mapping(&pair).await.unwrap();
    h.set("Ada", HeldBy::Person, Delete::OnAYes);
    let store = h.store();
    // The person said no.
    let asked = [hash(PN).to_vec(), hash(LID).to_vec()];
    store.wa_answer_delete(&asked, false, at(100)).unwrap();
    h.unhold("+15550001111", HeldBy::Person);

    session.put_lid_mapping(&pair).await.unwrap();

    assert_eq!(h.held_by(PN), [("person".to_string(), false)]);
    assert_eq!(h.held_by(LID), [("person".to_string(), false)]);
    assert_eq!(store.wa_lifts(at(0)).unwrap().len(), 2);
}

#[tokio::test]
async fn an_unhold_of_a_number_covers_the_persons_other_address() {
    let h = home();
    h.session()
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    h.unhold("+15550001111", HeldBy::Person);

    let store = h.store();
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();
    assert_eq!(h.count("wa_holds"), 0);
}

#[test]
fn a_companys_number_hold_takes_the_senders_group_lines() {
    let h = home();
    h.chat(1, GROUP, "Book club", "from somebody else");
    h.line(1, PN, "m3", "2026-12-05", "quokka-group-words");
    h.line(1, OTHER, "m4", "2026-12-05", "the same day");
    h.run(
        "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
         VALUES (1, '2026-12-05', 1, 'inbox/whatsapp/dir-1/2026-12-05.md', X'00', 'x')",
    );
    h.conn()
        .execute(
            "INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
             VALUES (1, ?1, 'm5', 'text', 'quokka-group-edit', 0, 0)",
            [hash(PN)],
        )
        .unwrap();

    h.set("+15550001111", HeldBy::Crm, Delete::Now);

    assert_eq!(
        h.text("SELECT text FROM wa_lines ORDER BY msg_id"),
        ["from somebody else", "the same day"]
    );
    assert_eq!(h.text("SELECT msg_id FROM wa_pending"), ["m2"]);
    // The day they were in waits to be judged by its file; the other day stands.
    assert_eq!(
        h.text("SELECT day FROM wa_days WHERE held_words = 1"),
        ["2026-12-05"]
    );
    assert_eq!(h.count("wa_days"), 2);
    assert_eq!(h.count("wa_purge"), 0);
    for words in ["quokka-group-words", "quokka-group-edit"] {
        assert!(!h.on_disk(words), "{words}");
    }
    assert!(h.drops(GROUP, PN));
    assert!(!h.drops(GROUP, OTHER));
}

#[test]
fn a_persons_hold_of_a_number_leaves_their_group_lines() {
    let h = home();
    h.chat(1, GROUP, "Book club", "from somebody else");
    h.line(1, PN, "m3", "2026-12-04", "in the group");

    h.set("+15550001111", HeldBy::Person, Delete::Now);

    assert_eq!(h.count("wa_lines"), 2);
    assert_eq!(h.count("wa_days WHERE held_words = 0"), 1);
    assert!(!h.drops(GROUP, PN));
}

#[tokio::test]
async fn held_chat_reaches_no_table() {
    let h = home();
    h.account();
    let session = h.session();
    h.set("+15550001111", HeldBy::Crm, Delete::Now);
    let before = h.count("wa_session");

    for (chat, sender) in [(PN, PN), (GROUP, PN)] {
        assert!(h.drops(chat, sender));
        pend(&session, chat, sender, "m1").await;
        keep(&session, chat, sender, "quokka-held-words").await;
        session
            .put_msg_secrets(vec![MsgSecretEntry {
                chat: chat.into(),
                sender: sender.into(),
                msg_id: "m1".into(),
                secret: [7; 32],
                expires_at: 0,
                message_ts: 1,
            }])
            .await
            .unwrap();
    }
    h.store()
        .wa_write(|tx| tx.pend_lid(&hash("999000444@lid"), b"sealed", &[&hash(PN)], at(1)))
        .unwrap();

    assert_eq!(h.count("wa_session"), before);
    for table in [
        "wa_chats",
        "wa_lines",
        "wa_pending",
        "wa_days",
        "wa_pending_lids",
    ] {
        assert_eq!(h.count(table), 0, "{table}");
    }
    assert!(!h.on_disk("quokka-held-words"));
    // Others in the same group are still kept.
    pend(&session, GROUP, OTHER, "m1").await;
    assert_eq!(h.pending_rows(), 1);
    keep(&session, GROUP, OTHER, "others").await;
    assert_eq!(h.count("wa_lines"), 1);
}

/// The phone carries history to its own chat with the messages inline, whoever they are from.
#[tokio::test]
async fn the_own_chat_is_not_buffered_once_anything_is_held() {
    let h = home();
    let session = h.session();
    let mut device = Device::new();
    device.pn = Some("15550009999:3@s.whatsapp.net".parse().unwrap());
    device.lid = Some("999000999:3@lid".parse().unwrap());
    session.save(&device).await.unwrap();
    pend(&session, OWN, OWN, "before").await;
    assert_eq!(h.pending_rows(), 1);

    h.set("+15550001111", HeldBy::Person, Delete::Now);

    assert_eq!(h.pending_rows(), 0);
    for own in [OWN, "999000999@lid"] {
        pend(&session, own, own, "after").await;
    }
    assert_eq!(h.pending_rows(), 0);
    pend(&session, OTHER, OTHER, "after").await;
    assert_eq!(h.pending_rows(), 1);
}

#[tokio::test]
async fn a_hold_takes_the_waiting_messages_of_the_chat_and_of_a_companys_sender() {
    let h = home();
    let session = h.session();
    let device = "15550001111:4@s.whatsapp.net";
    pend(&session, device, device, "m1").await;
    pend(&session, GROUP, device, "m2").await;
    pend(&session, OTHER, OTHER, "m3").await;

    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);
    assert_eq!(h.pending_rows(), 2, "the person's hold is of the chat");

    h.set("+15550001111", HeldBy::Crm, Delete::Now);
    assert_eq!(h.pending_rows(), 1, "the company's is of the sender too");
    let kept = session
        .get_pending_inbound(OTHER, OTHER, "m3")
        .await
        .unwrap();
    assert!(kept.is_some());
}

#[test]
fn a_hold_forgets_the_linked_ids_it_covers_that_wait_for_a_number() {
    let h = home();
    h.chat(1, LID, "Ada", "words");
    for lid in ["999000111", "999000333"] {
        let own = hash(&format!("{lid}@lid"));
        h.store()
            .wa_write(|tx| tx.pend_lid(&own, lid.as_bytes(), &[], at(1)))
            .unwrap();
    }

    h.set("Ada", HeldBy::Person, Delete::Now);

    let waits = "SELECT CAST(lid AS TEXT) FROM wa_pending_lids";
    assert_eq!(h.text(waits), ["999000333"]);
}

#[test]
fn hold_and_arriving_message_cannot_race() {
    let h = home();
    // An earlier hold, so that this one writes nothing before it looks for the chat.
    h.set("+15550002222", HeldBy::Person, Delete::Now);
    let writer = h.conn();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    // A chat's first message, in a transaction that has not committed.
    writer
        .execute(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             VALUES (1, 'v', ?1, 'Ada', 0)",
            [hash(PN)],
        )
        .unwrap();
    writer
        .execute(
            "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (1, ?1, 'm1', 0, '2026-12-04', 'text', 'words')",
            [hash(PN)],
        )
        .unwrap();
    std::thread::scope(|scope| {
        let holding = scope.spawn(|| h.set("Ada", HeldBy::Person, Delete::Now));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!holding.is_finished(), "the hold waits for the insert");
        writer.execute_batch("COMMIT").unwrap();
        assert_eq!(holding.join().unwrap(), done(false));
    });
    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
    assert!(h.drops(PN, PN));
}

/// The line of a message that arrives while a hold is being written is not stored: the insert
/// asks what is held inside its own transaction.
#[test]
fn a_message_that_arrives_as_a_hold_commits_is_dropped() {
    let h = home();
    h.account();
    // An earlier hold, so the Names key is on record.
    h.set("+15550002222", HeldBy::Person, Delete::Now);
    let session = h.session();
    let holder = h.conn();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    holder
        .execute(
            "INSERT INTO wa_holds(jid_hash, held_by) VALUES (?1, 'person')",
            [hash(PN)],
        )
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    std::thread::scope(|scope| {
        let keeping = scope.spawn(|| runtime.block_on(keep(&session, PN, PN, "quokka-late")));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!keeping.is_finished(), "the insert waits for the hold");
        holder.execute_batch("COMMIT").unwrap();
        keeping.join().unwrap();
    });
    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
    assert!(!h.on_disk("quokka-late"));
}

/// A hold takes everything arriving messages made of a person: the chat, its lines, the name
/// their address book entry gave, and the linked id waiting for a number.
#[tokio::test]
async fn a_hold_takes_what_arriving_messages_made() {
    let h = home();
    h.account();
    let session = h.session();
    keep(&session, PN, PN, "quokka-line").await;
    keep(&session, LID, LID, "quokka-by-id").await;
    let mut action = wa::sync_action_value::ContactAction::default();
    action.full_name = Some("Quokka Saved".into());
    let named = Event::ContactUpdate(
        ContactUpdate::builder()
            .jid(PN.parse().unwrap())
            .timestamp(whatsapp_rust::wacore::time::Timestamp::from_secs(1).unwrap())
            .action(Box::new(action))
            .from_full_sync(true)
            .build(),
    );
    session.keep_event(&named, &TimeZone::UTC).await.unwrap();
    assert_eq!(h.count("wa_pending_lids"), 1);

    h.set("Quokka Saved", HeldBy::Person, Delete::Now);
    h.set("999000111", HeldBy::Person, Delete::Now);

    for table in ["wa_chats", "wa_lines", "wa_contacts", "wa_pending_lids"] {
        assert_eq!(h.count(table), 0, "{table}");
    }
    for words in ["quokka-line", "quokka-by-id", "Quokka Saved"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// Keeps a message saying `text` that `sender` wrote in `chat`.
async fn keep(session: &SessionStore, chat: &str, sender: &str, text: &str) {
    let mut info = MessageInfo {
        source: MessageSource {
            chat: chat.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_group: chat.ends_with("@g.us"),
            ..Default::default()
        },
        ..Default::default()
    };
    info.id = text.into();
    let mut message = wa::Message::default();
    message.conversation = Some(text.into());
    let heard = InboundMessage::builder()
        .message(std::sync::Arc::new(message))
        .info(std::sync::Arc::new(info))
        .build();
    let kept = session.keep_messages(&[heard], &TimeZone::UTC).await;
    kept.unwrap();
}

/// A group has no number, so its name is the one way back to it.
#[test]
fn a_deleted_group_is_unheld_by_its_name() {
    let h = home();
    h.chat(1, GROUP, "Book Club", "words");
    h.set("Book Club", HeldBy::Person, Delete::Now);
    assert_eq!(h.count("wa_chats"), 0);
    assert!(!h.on_disk("Book Club") && !h.on_disk("book club"));
    assert_eq!(h.unhold("Book", HeldBy::Person), Unheld::Nothing);
    // A chat with no name is not found by naming nothing.
    h.chat(2, OTHER, "", "words");
    h.set("#2", HeldBy::Person, Delete::Now);
    assert_eq!(h.unhold(" ", HeldBy::Person), Unheld::Nothing);

    assert_eq!(h.unhold(" BOOK CLUB ", HeldBy::Person), Unheld::Asked);

    let store = h.store();
    let lifts = store.wa_lifts(at(0)).unwrap();
    assert_eq!(lifts.len(), 1);
    assert!(lifts[0].gone);
    store.wa_answer_lift(&lifts, true).unwrap();
    assert!(!h.drops(GROUP, OTHER));
}

#[test]
fn every_deleted_chat_of_that_name_is_asked_about_at_once() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.chat(2, OTHER, "ada ", "words");
    h.chat(3, GROUP, "Bo", "words");
    for chat in ["#1", "#2", "#3"] {
        h.set(chat, HeldBy::Person, Delete::Now);
    }

    assert_eq!(h.unhold("Ada", HeldBy::Person), Unheld::Asked);

    let store = h.store();
    let lifts = store.wa_lifts(at(0)).unwrap();
    assert_eq!(lifts.len(), 2);
    store.wa_answer_lift(&lifts, true).unwrap();
    assert_eq!(h.count("wa_holds"), 1);
    assert!(h.drops(GROUP, OTHER));
}

/// A name taken while another chat is called the same is the held one's.
#[test]
fn a_deleted_chats_name_wins_over_a_chat_still_there() {
    let h = home();
    h.chat(1, GROUP, "Book club", "words");
    h.set("#1", HeldBy::Person, Delete::Now);
    h.chat(2, OTHER, "Book club", "words");

    assert_eq!(h.unhold("Book club", HeldBy::Person), Unheld::Asked);
}

/// A second holder of a deleted chat knows its name from the first.
#[test]
fn a_later_holder_can_name_the_deleted_chat_too() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.set("Ada", HeldBy::Person, Delete::Now);
    h.set("+15550001111", HeldBy::Crm, Delete::Now);

    assert_eq!(h.unhold("Ada", HeldBy::Crm), Unheld::Asked);
}

/// The other holder's unhold of an address is not ended by what the link learns of it.
#[tokio::test]
async fn a_pair_learned_does_not_end_the_other_holders_unhold() {
    let h = home();
    let session = h.session();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    let linked: Jid = LID.parse().unwrap();
    h.store()
        .wa_write(|tx| {
            let hash = chat_hash(&names(), &linked);
            tx.hold(&hash, HeldBy::Crm, Delete::Now, at(1), &|_| [0; 32])?;
            tx.ask_lift(&[hash.to_vec()], HeldBy::Crm, None, at(2))
        })
        .unwrap();

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert_eq!(h.count("wa_holds WHERE held_by = 'crm'"), 2);
    assert_eq!(
        h.count("wa_holds WHERE held_by = 'crm' AND lift_at IS NULL"),
        0
    );
}

/// The print another caller wrote while a first one waited for the store is checked against the
/// Keychain, and never written over.
#[test]
fn a_print_written_while_a_first_hold_waits_is_checked() {
    let h = home();
    let chain = Chain::new();
    chain.set(Item::Names, None);
    let other = rusqlite::Connection::open(h.data.path().join(brain_index::files::STORE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let chat = ChatRef::Number("15550001111".into());
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };
    let (store, data) = (h.store(), &chain);
    let said = std::thread::scope(|scope| {
        let waiting = scope.spawn(move || hold::set(store, data, &chat, held, at(1)));
        std::thread::sleep(std::time::Duration::from_millis(500));
        other
            .execute_batch("INSERT INTO meta(key, value) VALUES ('whatsapp.names', 'x'); COMMIT")
            .unwrap();
        waiting.join().unwrap()
    });

    assert!(said.unwrap_err().is::<NamesLost>());
    assert_eq!(
        h.text("SELECT value FROM meta WHERE key = 'whatsapp.names'"),
        ["x"]
    );
}

/// A day nothing was written for has no file, and its empty path is not the vault or its archive.
#[test]
fn a_day_with_no_file_queues_nothing_of_its_own() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.run("UPDATE wa_days SET note_path = ''");

    h.set("Ada", HeldBy::Person, Delete::Now);

    assert_eq!(h.count("wa_days"), 0);
    // The file that marks the chat's folder, and the folder with its place in the archive.
    assert_eq!(h.count("wa_purge"), 1);
    assert_eq!(h.count("wa_purge_dirs"), 2);
    assert_eq!(h.count("wa_purge_dirs WHERE path IN ('', '_archive/')"), 0);
}

/// A Keychain that says whether the store could be written while it was being read.
struct Watching {
    chain: Chain,
    store: std::path::PathBuf,
    free: Mutex<Vec<bool>>,
}

impl Keychain for Watching {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        if item == Item::Names {
            let other = rusqlite::Connection::open(&self.store).unwrap();
            let free = other.execute_batch("BEGIN IMMEDIATE; ROLLBACK").is_ok();
            self.free.lock().unwrap().push(free);
        }
        self.chain.read(item)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.chain.write(item, bytes)
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.chain.delete(item)
    }
}

/// Reading the Keychain can stop at a prompt nobody has answered yet, which must not stop every
/// other writer once the key is the store's own.
#[test]
fn a_known_names_key_is_read_with_the_store_free() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    let watching = Watching {
        chain: Chain::new(),
        store: h.data.path().join(brain_index::files::STORE),
        free: Mutex::new(Vec::new()),
    };
    let chat = ChatRef::Number("15550002222".into());
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };

    hold::set(h.store(), &watching, &chat, held, at(1)).unwrap();

    assert_eq!(*watching.free.lock().unwrap(), [true]);
}

/// The link can learn a person's other address while the window about an unhold is up, or before
/// it is.
#[tokio::test]
async fn a_pair_learned_while_an_unhold_waits_does_not_undo_it() {
    for (window_up_first, yes) in [(false, true), (true, true), (true, false)] {
        let h = home();
        let session = h.session();
        let pair = mapping("999000111", "15550001111");
        h.set("+15550001111", HeldBy::Person, Delete::Now);
        h.unhold("+15550001111", HeldBy::Person);
        let store = h.store();
        let shown = store.wa_lifts(at(0)).unwrap();
        session.put_lid_mapping(&pair).await.unwrap();
        let lifts = match window_up_first {
            true => shown,
            false => store.wa_lifts(at(0)).unwrap(),
        };

        store.wa_answer_lift(&lifts, yes).unwrap();
        session.put_lid_mapping(&pair).await.unwrap();

        let case = format!("window up first: {window_up_first}, yes: {yes}");
        assert_eq!(h.count("wa_holds"), if yes { 0 } else { 2 }, "{case}");
        assert_eq!(h.count("wa_holds WHERE lift_at IS NOT NULL"), 0, "{case}");
    }
}

#[test]
fn a_holder_the_store_cannot_have_is_an_error() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.unhold("+15550001111", HeldBy::Person);
    h.run("PRAGMA ignore_check_constraints = 1; UPDATE wa_holds SET held_by = 'somebody'");

    let read = h.store().wa_lifts(at(0));

    let said = format!("{:#}", read.unwrap_err());
    assert!(said.contains("somebody"), "{said}");
}

/// A Keychain with no Names item, whose first read of it waits a while for a second one.
struct Slow {
    chain: Chain,
    reads: Mutex<u32>,
    second: Condvar,
}

impl Keychain for Slow {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        let held = self.chain.read(item);
        if item == Item::Names {
            let mut reads = self.reads.lock().unwrap();
            *reads += 1;
            self.second.notify_all();
            if *reads == 1 {
                let wait = std::time::Duration::from_secs(1);
                let _ = self.second.wait_timeout_while(reads, wait, |n| *n < 2);
            }
        }
        held
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.chain.write(item, bytes)
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.chain.delete(item)
    }
}

#[test]
fn two_first_holds_at_once_use_one_names_key() {
    let h = home();
    let chain = Chain::new();
    chain.set(Item::Session, None);
    chain.set(Item::Names, None);
    let slow = Slow {
        chain,
        reads: Mutex::new(0),
        second: Condvar::new(),
    };
    let numbers = ["15550001111", "15550002222"];
    std::thread::scope(|scope| {
        for number in numbers {
            let (h, slow) = (h.data.path(), &slow);
            scope.spawn(move || {
                let chat = ChatRef::Number(number.into());
                let held = Held {
                    by: HeldBy::Person,
                    delete: Delete::Now,
                };
                let store = Store::open(h).unwrap();
                hold::set(store, slow, &chat, held, at(1)).unwrap();
            });
        }
    });

    let kept = slow.chain.get(Item::Names).unwrap();
    for number in numbers {
        let address: Jid = format!("{number}@s.whatsapp.net").parse().unwrap();
        let held = h
            .store()
            .wa_write(|tx| hold::is_held_in(tx, &kept, &address, &address))
            .unwrap();
        assert!(held, "{number}");
    }
}

#[test]
fn unhold_does_not_bring_the_past_back() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    assert_eq!(h.unhold("+15550001111", HeldBy::Person), Unheld::Asked);
    // Nothing is lifted before the yes.
    assert!(h.drops(PN, PN));
    let store = h.store();
    let lifts = store.wa_lifts(at(100)).unwrap();
    assert_eq!(lifts.len(), 1);
    assert_eq!(lifts[0].tail.as_deref(), Some("1111"));
    store.wa_answer_lift(&lifts, true).unwrap();

    assert!(!h.drops(PN, PN));
    for table in ["wa_chats", "wa_lines", "wa_pending", "wa_days", "wa_holds"] {
        assert_eq!(h.count(table), 0, "{table}");
    }
    assert_eq!(h.count("wa_purge"), 3, "what was deleted stays owed");
    assert_eq!(h.count("wa_purge_dirs"), 2, "and so do the folders");
}

#[test]
fn unhold_asks_only_for_the_holder_who_is_asking() {
    let h = home();
    assert_eq!(
        h.unhold("+15550001111", HeldBy::Person),
        Unheld::NotHeld { by_another: false }
    );
    h.set("+15550001111", HeldBy::Crm, Delete::Now);
    assert_eq!(
        h.unhold("+15550001111", HeldBy::Person),
        Unheld::NotHeld { by_another: true }
    );
    assert!(h.store().wa_lifts(at(0)).unwrap().is_empty());
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    assert_eq!(h.unhold("+15550001111", HeldBy::Person), Unheld::Asked);

    let store = h.store();
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();
    assert_eq!(h.held_by(PN), [("crm".to_string(), false)]);
}

#[test]
fn a_yes_to_an_unhold_that_a_new_hold_ended_lifts_nothing() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.unhold("+15550001111", HeldBy::Person);
    let store = h.store();
    // The window about unholding is up.
    let lifts = store.wa_lifts(at(0)).unwrap();
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    store.wa_answer_lift(&lifts, true).unwrap();

    assert!(h.drops(PN, PN));
}

#[test]
fn unhold_by_name_works_while_brain_still_has_the_chat() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    assert_eq!(h.unhold("Nobody", HeldBy::Person), Unheld::Nothing);
    h.set("Ada", HeldBy::Person, Delete::OnAYes);

    assert_eq!(h.unhold("Ada", HeldBy::Person), Unheld::Asked);

    let lifts = h.store().wa_lifts(at(0)).unwrap();
    assert_eq!(lifts[0].name.as_deref(), Some("Ada"));
    assert_eq!(lifts[0].tail, None);
    h.chat(2, OTHER, "Adam", "words");
    assert!(matches!(
        h.unhold("ad", HeldBy::Person),
        Unheld::Candidates(chats) if chats.len() == 2
    ));
}

#[test]
fn an_unhold_nobody_answered_in_time_or_refused_leaves_the_hold() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.unhold("+15550001111", HeldBy::Person);
    let store = h.store();

    assert_eq!(store.wa_lifts(at(100)).unwrap().len(), 1);
    assert!(store.wa_lifts(at(101)).unwrap().is_empty());
    assert!(
        store.wa_lifts(at(0)).unwrap().is_empty(),
        "and it is dropped"
    );
    h.unhold("+15550001111", HeldBy::Person);
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, false).unwrap();
    assert!(store.wa_lifts(at(0)).unwrap().is_empty());
    assert!(h.drops(PN, PN));
    // A hold taken again ends an unhold that was asked for before it.
    h.unhold("+15550001111", HeldBy::Person);
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    assert!(store.wa_lifts(at(0)).unwrap().is_empty());
}

/// Before any key there is no chat and no hold, so asking after one by name, and unholding, make
/// no Keychain item and write nothing.
#[test]
fn asking_after_a_chat_before_any_key_makes_nothing() {
    let h = home();
    for item in [Item::Session, Item::Names] {
        h.chain.set(item, None);
    }
    let nobody = HoldOutcome::Nothing;

    assert_eq!(h.set("Mum", HeldBy::Person, Delete::Now), nobody);
    assert_eq!(h.set("#4", HeldBy::Person, Delete::Now), nobody);
    assert_eq!(h.unhold("Mum", HeldBy::Person), Unheld::Nothing);
    assert_eq!(
        h.unhold("+15550001111", HeldBy::Person),
        Unheld::NotHeld { by_another: false }
    );

    assert_eq!(h.chain.read(Item::Names), Err(KeyError::Missing));
    assert_eq!(h.count("meta WHERE key = 'whatsapp.names'"), 0);
    // A number can be held with no chat, and that makes the key.
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    assert!(h.chain.read(Item::Names).is_ok());
}

#[test]
fn a_lost_or_changed_names_key_never_reads_as_no_holds() {
    let h = home();
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    let chat = ChatRef::parse("+15550002222").unwrap();
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };

    for key in [None, Some([0x33; 32])] {
        h.chain.set(Item::Names, key);
        let set = hold::set(h.store(), &h.chain, &chat, held, at(1)).unwrap_err();
        assert!(set.is::<NamesLost>(), "{set:#}");
        // What the person is told: the item to put back, that linking again is no way round, and
        // what still works.
        let said = format!("{set:#}");
        for words in [
            "brain whatsapp names",
            "linking again will not help",
            "Put that item back in your login Keychain",
            "Unlinking WhatsApp still works",
        ] {
            assert!(said.contains(words), "{words}: {said}");
        }
        let lifted = hold::unhold(h.store(), &h.chain, &chat, HeldBy::Person, at(1));
        assert!(lifted.unwrap_err().is::<NamesLost>());
        assert_eq!(
            h.chain.read(Item::Names).ok(),
            key.map(Vec::from),
            "none is made"
        );
    }
    assert_eq!(h.count("wa_holds"), 1);
}

/// A store lost and made again holds what the file beside it says, and with it the print of the
/// Names key they were taken under, so no other key, and none made, reads them as no holds.
#[test]
fn a_store_made_again_keeps_its_holds_and_refuses_another_names_key() {
    let h = home();
    h.chat(1, PN, "Quokka Person", "quokka-secret-words");
    h.set("Quokka Person", HeldBy::Person, Delete::Now);
    let path = h.data.path().join(files::STORE);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", path.display()));
    }
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    let other = ChatRef::parse("+15550002222").unwrap();
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };

    for key in [None, Some([0x33; 32])] {
        h.chain.set(Item::Names, key);
        let set = hold::set(h.store(), &h.chain, &other, held, at(1)).unwrap_err();
        assert!(set.is::<NamesLost>(), "{set:#}");
        assert_eq!(h.chain.read(Item::Names).ok(), key.map(Vec::from));
    }

    h.chain.set(Item::Names, Some(*names().bytes()));
    assert!(h.drops(PN, OTHER));
    assert_eq!(h.held_by(PN), [("person".to_string(), false)]);
    assert_eq!(
        h.set("+15550002222", HeldBy::Person, Delete::Now),
        done(false)
    );
    assert_eq!(h.count("wa_holds"), 2);
}

#[test]
fn a_hold_before_any_link_makes_the_names_key_once() {
    let h = home();
    h.chain.set(Item::Session, None);
    h.chain.set(Item::Names, None);

    assert_eq!(
        h.set("+15550001111", HeldBy::Person, Delete::Now),
        done(false)
    );
    let made = h.chain.read(Item::Names).unwrap();
    h.set("+15550002222", HeldBy::Person, Delete::Now);

    assert_eq!(h.chain.read(Item::Names).unwrap(), made);
}

#[tokio::test]
async fn a_session_sealed_under_another_key_does_not_stop_a_hold() {
    let h = home();
    h.session()
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    h.chain.set(Item::Session, Some([0x44; 32]));

    assert_eq!(
        h.set("+15550001111", HeldBy::Person, Delete::Now),
        done(false)
    );

    assert_eq!(h.count("wa_holds"), 1);
}

// What an unlink leaves, and the one yes that deletes all of it.

const LONG: &str = "a message of more than twelve characters";

/// Two chats with a day each, a typed message that a past session may have quoted, a saved name
/// with no chat, and a hold of a third person; the account has asked the person whether to delete
/// all of it.
fn ask_to_erase() -> Home {
    let h = home();
    h.account();
    h.chat(1, PN, "Ada", LONG);
    h.chat(2, OTHER, "Bo", "other words that are long enough");
    h.set("+15550003333", HeldBy::Person, Delete::Now);
    h.run(
        "INSERT INTO wa_contacts(jid_hash, name) VALUES (X'0F', 'Saved Name');
         UPDATE wa_lines SET sender = X'0F' WHERE chat = 2",
    );
    h.store().wa_request("v", WaRequest::Erase, at(50)).unwrap();
    h
}

/// What a store has left of chats, and what it owes the daemon.
fn left(h: &Home) -> (Vec<i64>, Vec<String>, Vec<String>, Vec<String>) {
    let counts = [
        "wa_chats",
        "wa_lines",
        "wa_pending",
        "wa_days",
        "wa_contacts",
    ];
    (
        counts.iter().map(|t| h.count(t)).collect(),
        h.text("SELECT path FROM wa_purge ORDER BY path"),
        h.text("SELECT path FROM wa_purge_dirs ORDER BY path"),
        h.text("SELECT words FROM wa_quoted ORDER BY words"),
    )
}

/// A yes goes through the delete of a hold, so it takes what a hold of each chat takes, files of
/// brain's own and what past sessions quoted included, and no more: it holds nobody.
#[test]
fn a_yes_to_an_erase_takes_what_a_hold_of_every_chat_takes_and_holds_none() {
    let erased = ask_to_erase();
    let held = ask_to_erase();
    held.set("Ada", HeldBy::Person, Delete::Now);
    held.set("Bo", HeldBy::Person, Delete::Now);

    erased.store().wa_answer_erase(true, at(100)).unwrap();

    let gone = left(&erased);
    assert_eq!(gone.0, [0, 0, 0, 0, 0]);
    assert_eq!(gone.3.len(), 2, "what past sessions quoted is queued");
    assert_eq!(gone.1.len(), 6, "a day, its copy and the mark of two chats");
    // What a hold of each chat queued; the saved name is no chat's, and goes with the yes only.
    let mut by_hold = left(&held);
    assert_eq!(by_hold.0, [0, 0, 0, 0, 1]);
    by_hold.0[4] = 0;
    assert_eq!(gone, by_hold);
    // The one hold there was stays, and no chat is held that was not.
    assert_eq!(erased.count("wa_holds"), 1);
    assert_eq!(erased.held_by(PN), []);
    assert!(!erased.drops(PN, PN));
    assert_eq!(erased.store().wa_account().unwrap().unwrap().request, None);
}

/// A yes leaves no name of a chat or of a saved contact in the store's file or its log, though
/// another has the store open, as the daemon does. (What was typed waits in the queue for the
/// past sessions, and goes from there.)
#[test]
fn a_yes_to_an_erase_leaves_no_names_in_the_stores_free_pages() {
    let h = ask_to_erase();
    h.run(
        "UPDATE wa_chats SET name = 'quokka-chat-name' WHERE id = 1;
         UPDATE wa_contacts SET name = 'quokka-saved-name'",
    );
    let shows = |h: &Home, name: &str| {
        [files::STORE.to_string(), format!("{}-wal", files::STORE)]
            .iter()
            .filter_map(|file| fs::read(h.data.path().join(file)).ok())
            .any(|bytes| bytes.windows(name.len()).any(|w| w == name.as_bytes()))
    };
    let open = h.store();
    open.wa_chats().unwrap();
    assert!(shows(&h, "quokka-chat-name") && shows(&h, "quokka-saved-name"));

    h.store().wa_answer_erase(true, at(100)).unwrap();

    assert!(!shows(&h, "quokka-chat-name"));
    assert!(!shows(&h, "quokka-saved-name"));
    drop(open);
}

/// A chat a hold kept out, whose holder said no to deleting it, is deleted by the yes too: every
/// line is.
#[test]
fn a_yes_to_an_erase_takes_the_lines_of_a_held_chat_whose_delete_was_refused() {
    let h = ask_to_erase();
    h.set("Ada", HeldBy::Person, Delete::OnAYes);
    h.store()
        .wa_answer_delete(&[hash(PN).to_vec()], false, at(60))
        .unwrap();
    assert_eq!(h.count("wa_lines"), 2);

    h.store().wa_answer_erase(true, at(100)).unwrap();

    assert_eq!(h.count("wa_lines"), 0);
    assert_eq!(h.held_by(PN), [("person".to_string(), false)]);
}

/// A no, a window that could not ask, and one nobody answered all reach the store as a no.
#[test]
fn a_no_to_an_erase_keeps_every_line_and_ends_the_ask() {
    let h = ask_to_erase();
    let before = left(&h);

    h.store().wa_answer_erase(false, at(100)).unwrap();

    assert_eq!(left(&h), before);
    assert_eq!(h.count("wa_lines"), 2);
    assert_eq!(h.store().wa_account().unwrap().unwrap().request, None);
}

/// An unlink asked since the window went up has the window closed, and its answer is late.
#[test]
fn a_yes_after_the_ask_was_replaced_deletes_nothing() {
    let h = ask_to_erase();
    h.store()
        .wa_request("v", WaRequest::Unlink, at(60))
        .unwrap();

    h.store().wa_answer_erase(true, at(100)).unwrap();

    assert_eq!(h.count("wa_lines"), 2);
    assert_eq!(h.count("wa_purge"), 0);
    assert_eq!(
        h.store().wa_account().unwrap().unwrap().request,
        Some(WaRequest::Unlink)
    );
}

#[test]
fn what_an_unlink_leaves_is_a_chat_or_a_saved_name() {
    let h = home();
    assert!(!h.store().wa_stored().unwrap());
    h.run("INSERT INTO wa_contacts(jid_hash, name) VALUES (X'0F', 'Saved Name')");
    assert!(h.store().wa_stored().unwrap());
    h.run("DELETE FROM wa_contacts");
    h.chat(1, PN, "Ada", "words");
    assert!(h.store().wa_stored().unwrap());
}

/// The unlink is over, and the person is asked only if there is anything to delete.
#[test]
fn an_unlink_that_ends_asks_to_delete_only_what_there_is() {
    let h = home();
    h.account();
    h.store().wa_request("v", WaRequest::Unlink, at(1)).unwrap();
    h.store().wa_end_unlink(at(2)).unwrap();
    assert_eq!(h.store().wa_account().unwrap().unwrap().request, None);

    h.chat(1, PN, "Ada", "words");
    h.store().wa_request("v", WaRequest::Unlink, at(3)).unwrap();
    h.store().wa_end_unlink(at(4)).unwrap();
    let account = h.store().wa_account().unwrap().unwrap();
    assert_eq!(account.request, Some(WaRequest::Erase));
    assert_eq!(account.asked_at, Some(at(4)));

    // A link asked for meanwhile is not taken for the unlink.
    h.store().wa_request("v", WaRequest::Link, at(5)).unwrap();
    h.store().wa_end_unlink(at(6)).unwrap();
    assert_eq!(
        h.store().wa_account().unwrap().unwrap().request,
        Some(WaRequest::Link)
    );
}

#[test]
fn a_number_with_a_trunk_zero_in_brackets_is_refused_not_held_as_another_number() {
    for spelled in [
        "+44 (0)20 7946 0000",
        "+64 (0)21 555 0100",
        "+61(0)412 345 678",
    ] {
        assert!(ChatRef::parse(spelled).is_err(), "{spelled}");
        assert!(ChatRef::number(spelled).is_err(), "{spelled}");
    }
}

#[test]
fn a_chat_named_like_a_place_is_asked_about_not_held_by_the_other_chat_at_that_place() {
    let h = home();
    h.chat(1, PN, "Ada", "one");
    h.chat(2, OTHER, "#1", "two");
    match h.set("#1", HeldBy::Person, Delete::Now) {
        HoldOutcome::Candidates(chats) => {
            let mut ids: Vec<i64> = chats.into_iter().map(|c| c.id).collect();
            ids.sort();
            assert_eq!(ids, [1, 2]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!((h.count("wa_holds"), h.count("wa_lines")), (0, 2));
}
