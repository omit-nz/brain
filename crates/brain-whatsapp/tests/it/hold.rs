//! Holds over brain's store, with a fake Keychain and synthetic addresses.

use std::fs;
use std::sync::Mutex;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store};
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use brain_whatsapp::hold::{self, ChatRef, Delete, Held, HeldBy, HoldOutcome, NamesLost, Unheld};
use brain_whatsapp::{SessionStore, chat_hash};
use jiff::Timestamp;
use rusqlite::Connection;
use whatsapp_rust::Jid;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::{
    DeviceStore, LidPnMappingEntry, MsgSecretEntry, MsgSecretStore, ProtocolStore,
};

const PN: &str = "15550001111@s.whatsapp.net";
const LID: &str = "999000111@lid";
const OTHER: &str = "15550002222@s.whatsapp.net";
const GROUP: &str = "120363000000000001@g.us";
const OWN: &str = "15550009999@s.whatsapp.net";

/// The two Keychain items, each there or not.
struct Chain(Mutex<[Option<[u8; 32]>; 2]>);

impl Chain {
    fn new() -> Chain {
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

fn names() -> Key {
    Chain::new().get(Item::Names).unwrap()
}

fn hash(chat: &str) -> [u8; 32] {
    chat_hash(&names(), &chat.parse().unwrap())
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

struct Home {
    data: tempfile::TempDir,
    chain: Chain,
}

/// A store with one vault, as setup leaves it, and no chat.
fn home() -> Home {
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
    fn conn(&self) -> Connection {
        Connection::open(self.data.path().join(files::STORE)).unwrap()
    }

    fn run(&self, sql: &str) {
        self.conn().execute_batch(sql).unwrap();
    }

    fn store(&self) -> Store {
        Store::open(self.data.path()).unwrap()
    }

    fn session(&self) -> SessionStore {
        let key = |item| self.chain.get(item).unwrap();
        SessionStore::new(self.store(), key(Item::Session), key(Item::Names)).unwrap()
    }

    /// A chat called `name` at `address`, with a line of its own words, a waiting edit and a
    /// written day.
    fn chat(&self, id: i64, address: &str, name: &str, words: &str) {
        let conn = self.conn();
        let group = address.ends_with("@g.us");
        conn.execute(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, dir, is_group)
             VALUES (?1, 'v', ?2, ?3, ?4, ?5)",
            rusqlite::params![id, hash(address), name, format!("dir-{id}"), group],
        )
        .unwrap();
        self.line(id, address, "m1", "2026-12-04", words);
        conn.execute(
            "INSERT INTO wa_pending(chat, sender, msg_id, kind, payload, at)
             VALUES (?1, ?2, 'm2', 'edit', ?3, 0)",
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

    fn text(&self, sql: &str) -> Vec<String> {
        let conn = self.conn();
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn count(&self, table: &str) -> i64 {
        self.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn held_by(&self, address: &str) -> Vec<(String, bool)> {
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

    /// Whether the store's database or its log holds `words`.
    fn on_disk(&self, words: &str) -> bool {
        [files::STORE.to_string(), format!("{}-wal", files::STORE)]
            .iter()
            .filter_map(|name| fs::read(self.data.path().join(name)).ok())
            .any(|bytes| bytes.windows(words.len()).any(|w| w == words.as_bytes()))
    }

    fn set(&self, chat: &str, by: HeldBy, delete: Delete) -> HoldOutcome {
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
    fn drops(&self, chat: &str, sender: &str) -> bool {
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

fn done(waits: bool) -> HoldOutcome {
    HoldOutcome::Held { waits }
}

fn mapping(lid: &str, phone: &str) -> LidPnMappingEntry {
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
             AND delete_pending = 0 AND lift_at IS NULL AND lift_tail IS NULL",
            [hash(PN)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((rows, h.count("wa_holds")), (1, 1));
    assert!(!h.on_disk("Quokka Person"));
    assert!(!h.on_disk("15550001111"));
}

#[test]
fn the_files_and_folders_of_a_held_chat_are_queued_for_the_daemon() {
    let h = home();
    h.chat(1, PN, "Ada", "words");
    // A day with no path must not queue the folder every note is in.
    h.run(
        "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
         VALUES (1, '2026-12-03', 1, '', X'00', 'x')",
    );

    h.set("Ada", HeldBy::Person, Delete::Now);

    assert_eq!(
        h.text("SELECT path FROM wa_purge WHERE vault = 'v' ORDER BY path"),
        [
            "_archive/inbox/whatsapp/dir-1",
            "_archive/inbox/whatsapp/dir-1/2026-12-04.md",
            "inbox/whatsapp/dir-1",
            "inbox/whatsapp/dir-1/2026-12-04.md",
        ]
    );

    // Notes saved at the top of the vault.
    h.run("UPDATE vaults SET save_folder = ''; DELETE FROM wa_purge; DELETE FROM wa_holds");
    h.chat(2, OTHER, "Bo", "words");
    h.set("Bo", HeldBy::Person, Delete::Now);
    assert_eq!(
        h.text("SELECT path FROM wa_purge WHERE path LIKE '%dir-2' ORDER BY path"),
        ["_archive/whatsapp/dir-2", "whatsapp/dir-2"]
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
            h.run("UPDATE wa_chats SET dir = NULL");
        }

        let outcome = h.set("Ada", HeldBy::Person, Delete::OnAYes);

        assert_eq!(outcome, done(true), "{kept}");
        assert_eq!((h.count("wa_chats"), h.count("wa_purge")), (1, 0));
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
    h.chat(2, "999000333@lid", "Bo", "recorded before brain knew");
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
            "INSERT INTO wa_pending(chat, sender, msg_id, kind, payload, at)
             VALUES (1, ?1, 'm5', 'edit', 'quokka-group-edit', 0)",
            [hash(PN)],
        )
        .unwrap();

    h.set("+15550001111", HeldBy::Crm, Delete::Now);

    assert_eq!(
        h.text("SELECT text FROM wa_lines ORDER BY msg_id"),
        ["from somebody else", "the same day"]
    );
    assert_eq!(h.text("SELECT msg_id FROM wa_pending"), ["m2"]);
    // The day they were in is written again from what is left; the other day stands.
    assert_eq!(h.text("SELECT day FROM wa_days"), ["2026-12-04"]);
    assert_eq!(
        h.text("SELECT path FROM wa_purge ORDER BY path"),
        [
            "_archive/inbox/whatsapp/dir-1/2026-12-05.md",
            "inbox/whatsapp/dir-1/2026-12-05.md"
        ]
    );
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
    assert_eq!(h.count("wa_days"), 1);
    assert!(!h.drops(GROUP, PN));
}

#[tokio::test]
async fn held_chat_reaches_no_table() {
    let h = home();
    let session = h.session();
    h.set("+15550001111", HeldBy::Crm, Delete::Now);
    let before = h.count("wa_session");

    for (chat, sender) in [(PN, PN), (GROUP, PN)] {
        assert!(h.drops(chat, sender));
        pend(&session, chat, sender, "m1").await;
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
        .wa_pend_lid("999000444", &[&hash(PN)], at(1))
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
    // Others in the same group are still kept.
    pend(&session, GROUP, OTHER, "m1").await;
    assert_eq!(h.pending_rows(), 1);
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
    h.store().wa_pend_lid("999000111", &[], at(1)).unwrap();
    h.store().wa_pend_lid("999000333", &[], at(1)).unwrap();

    h.set("Ada", HeldBy::Person, Delete::Now);

    assert_eq!(h.text("SELECT lid FROM wa_pending_lids"), ["999000333"]);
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
    assert_eq!(h.count("wa_purge"), 4, "what was deleted stays owed");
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

#[test]
fn a_hold_before_any_link_makes_the_names_key_once() {
    let h = home();
    h.chain.set(Item::Session, None);
    h.chain.set(Item::Names, None);
    h.chat(1, PN, "Ada", "words");

    assert_eq!(h.set("Ada", HeldBy::Person, Delete::Now), done(false));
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
