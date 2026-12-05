//! What brain recalls of WhatsApp: messages kept as the link keeps them, written into day notes
//! by the daemon from those rows alone, indexed and embedded with the stand-in model, and asked
//! for by their words. The Keychain is a folder of the made-up home.

use std::fs;

use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::keychain::{Item, Keychain};
use brain_whatsapp::SessionStore;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::json;
use whatsapp_rust::types::events::{Event, GroupUpdate, InboundMessage};
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::time::Timestamp as PortTimestamp;
use whatsapp_rust::wacore::types::message::{EditAttribute, MessageInfo, MessageSource};
use whatsapp_rust::waproto::whatsapp as wa;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::mcp::{Mcp, indexed};
use crate::whatsapp_hold::Keys;

const DAY: &str = "2026-12-04";
const ANA: &str = "15550001111@s.whatsapp.net";
const BO: &str = "15550002222@s.whatsapp.net";
const CLUB: &str = "120363000000000001@g.us";

/// A linked and reviewed account of a home's notes, and the link's way into its store.
struct Link {
    h: Home,
    session: SessionStore,
    runtime: tokio::runtime::Runtime,
}

impl Link {
    fn new() -> Link {
        let h = indexed(&[("a.md", "pelican elsewhere\n")]);
        rusqlite::Connection::open(h.store_db())
            .unwrap()
            .execute_batch(
                "INSERT INTO wa_account(id, vault, state, reviewed)
                 SELECT 1, id, 'linked', 1 FROM vaults",
            )
            .unwrap();
        // The Names key alone: a hold hashes as the link does, and with no Session key the
        // daemon dials nothing.
        let chain = h.user.path().join("keychain");
        fs::create_dir_all(&chain).unwrap();
        fs::write(
            chain.join(Item::Names.service()),
            Keys.read(Item::Names).unwrap(),
        )
        .unwrap();
        let session = SessionStore::new(
            Store::open(&h.home.path().join("data")).unwrap(),
            Keys.get(Item::Session).unwrap(),
            Keys.get(Item::Names).unwrap(),
        )
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        Link {
            h,
            session,
            runtime,
        }
    }

    /// The message `id` of `from` in `chat`, kept as the port's hook keeps it.
    fn keep(&self, chat: &str, from: &str, id: &str, edit: EditAttribute, message: wa::Message) {
        let mut info = MessageInfo {
            source: MessageSource {
                chat: chat.parse().unwrap(),
                sender: from.parse().unwrap(),
                is_group: chat == CLUB,
                ..Default::default()
            },
            ..Default::default()
        };
        info.id = id.into();
        info.edit = edit;
        info.push_name = match from {
            BO => "Bo",
            _ => "Ana",
        }
        .into();
        let at: Timestamp = format!("{DAY}T07:00:00Z").parse().unwrap();
        info.timestamp = PortTimestamp::from_secs(at.as_second()).unwrap();
        let heard = InboundMessage::builder()
            .message(message.into())
            .info(info.into())
            .build();
        self.runtime
            .block_on(self.session.keep_messages(&[heard], &TimeZone::UTC))
            .unwrap();
    }

    /// `from` says `text` in their own chat.
    fn say(&self, from: &str, id: &str, text: &str) {
        self.keep(from, from, id, EditAttribute::Empty, words(text));
    }

    /// `from` changes their message `target`: to `text`, or with none deletes it for everyone.
    fn change(&self, from: &str, target: &str, text: Option<&str>) {
        use wa::message::protocol_message::Type;
        let mut key = wa::MessageKey::default();
        key.id = Some(target.into());
        key.from_me = Some(true);
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.key = Some(key).into();
        let (kind, attribute) = match text {
            Some(_) => (Type::MESSAGE_EDIT, EditAttribute::MessageEdit),
            None => (Type::REVOKE, EditAttribute::SenderRevoke),
        };
        protocol.r#type = Some(kind);
        protocol.edited_message = text.map(words).into();
        let mut message = wa::Message::default();
        message.protocol_message = Some(protocol).into();
        self.keep(from, from, &format!("change-{target}"), attribute, message);
    }

    fn name_group(&self, subject: &str) {
        let action = GroupNotificationAction::subject()
            .subject(subject.to_string())
            .build();
        let event = Event::GroupUpdate(
            GroupUpdate::builder()
                .group_jid(CLUB.parse().unwrap())
                .timestamp(PortTimestamp::from_secs(0).unwrap())
                .is_lid_addressing_mode(false)
                .action(Box::new(action))
                .build(),
        );
        self.runtime
            .block_on(self.session.keep_event(&event, &TimeZone::UTC))
            .unwrap();
    }

    fn daemon(&self) -> Daemon {
        Daemon::start_with(
            &self.h,
            &[
                ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
                ("BRAIN_TEST_EMBEDDER", "1"),
                // A held chat's delete is asked about in a window, and this one says no.
                ("BRAIN_TEST_DIALOG", "false"),
            ],
        )
    }

    /// The notes the index holds `word` in, by path: a search with no model, so by words alone.
    fn found(&self, word: &str) -> Vec<String> {
        let hits = self.h.json(&["search", word, "--json"]);
        hits["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["path"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Waits until `word` is answered with the day note of `chat` and nothing else.
    fn recalls(&self, daemon: &Daemon, word: &str, chat: &str) {
        let note = [note(chat)];
        until(
            &format!("{word} to be recalled"),
            || self.found(word) == note,
            || format!("{:?}\n{}", self.found(word), daemon.stderr()),
        );
    }

    /// What the AI tool is told, searching with the stand-in model, which brings every note there
    /// is to bring.
    fn told(&self) -> String {
        Mcp::start_with(&self.h, &[("BRAIN_TEST_EMBEDDER", "1")])
            .text(
                "search_my_brain",
                json!({ "query": "what was said at noon" }),
            )
            .0
    }

    fn file(&self, chat: &str) -> String {
        fs::read_to_string(self.h.vault.path().join(note(chat))).unwrap_or_default()
    }
}

fn words(text: &str) -> wa::Message {
    let mut message = wa::Message::default();
    message.conversation = Some(text.into());
    message
}

fn note(chat: &str) -> String {
    format!("0-inbox/whatsapp/{chat}/{DAY}.md")
}

#[test]
fn a_day_note_an_edit_a_voice_note_and_a_group_are_recalled_by_their_words() {
    let link = Link::new();
    link.say(ANA, "m1", "the quokkaword is booked");
    link.say(ANA, "m2", "numbatword at noon");
    link.change(ANA, "m2", Some("bilbyword at noon"));
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    audio.seconds = Some(23);
    let mut voice = wa::Message::default();
    voice.audio_message = Some(audio).into();
    link.keep(BO, BO, "v1", EditAttribute::Empty, voice);
    link.keep(
        CLUB,
        ANA,
        "g1",
        EditAttribute::Empty,
        words("echidnaword on friday"),
    );
    link.name_group("Book club");
    // The words of the voice note, as they are put on its line once heard.
    let store = Store::open(&link.h.home.path().join("data")).unwrap();
    let vault = store.wa_account().unwrap().unwrap().vault;
    let note = store
        .wa_voice_next(&vault, SystemClock.now())
        .unwrap()
        .expect("a voice note waits");
    store
        .wa_voice_said(&note.media_ref, "[voice, 0:23] platypusword")
        .unwrap();

    let daemon = link.daemon();

    link.recalls(&daemon, "quokkaword", "Ana");
    link.recalls(&daemon, "bilbyword", "Ana");
    link.recalls(&daemon, "platypusword", "Bo");
    link.recalls(&daemon, "echidnaword", "Book club");
    assert_eq!(link.found("numbatword"), Vec::<String>::new());
    let told = link.told();
    for line in [
        "07:00 Ana: the quokkaword is booked",
        "07:00 Ana: bilbyword at noon (edited)",
        // A mark's bracket is escaped, as any bracket in what another says.
        r"07:00 Bo: \[voice, 0:23] platypusword",
        "07:00 Ana: echidnaword on friday",
    ] {
        assert!(told.contains(line), "{line}: {told}");
    }
    assert!(!told.contains("numbatword"), "{told}");
}

/// Each word is recalled first, so that its silence afterwards is the change's doing.
#[test]
fn deleted_edited_away_and_held_words_are_not_recalled() {
    let link = Link::new();
    link.say(ANA, "m1", "the quokkaword is booked");
    link.say(ANA, "m2", "wombatword at nine");
    link.say(ANA, "m3", "numbatword at noon");
    link.say(BO, "m4", "dingoword tonight");
    let daemon = link.daemon();
    let gone = ["wombatword", "numbatword", "dingoword"];
    link.recalls(&daemon, "wombatword", "Ana");
    link.recalls(&daemon, "numbatword", "Ana");
    link.recalls(&daemon, "dingoword", "Bo");
    let told = link.told();
    for word in gone {
        assert!(told.contains(word), "{word}: {told}");
    }

    link.change(ANA, "m2", None);
    link.change(ANA, "m3", Some("bilbyword at noon"));
    let hold = json!({"action": "hold", "chat": "Bo"});
    let (said, err) = Mcp::start(&link.h).text("whatsapp", hold);
    assert!(!err, "{said}");

    link.recalls(&daemon, "bilbyword", "Ana");
    for word in gone {
        until(
            &format!("{word} to leave"),
            || link.found(word).is_empty(),
            || format!("{:?}\n{}", link.found(word), daemon.stderr()),
        );
    }
    let told = link.told();
    assert!(told.contains("quokkaword"), "{told}");
    for word in gone {
        assert!(!told.contains(word), "{word}: {told}");
    }
    assert!(link.file("Ana").contains("07:00 Ana: [deleted by sender]"));
    // The window said no: the held chat's file stays, out of every answer.
    assert!(link.file("Bo").contains("dingoword"));
}

/// A limit: a held chat whose delete was refused is not written again, so its file keeps words
/// their sender has since deleted. They have left the store.
#[test]
fn a_held_chat_answered_no_keeps_deleted_words_in_its_files() {
    let link = Link::new();
    link.say(BO, "m1", "dingoword tonight");
    let daemon = link.daemon();
    link.recalls(&daemon, "dingoword", "Bo");
    let hold = json!({"action": "hold", "chat": "Bo"});
    let (said, err) = Mcp::start(&link.h).text("whatsapp", hold);
    assert!(!err, "{said}");

    link.change(BO, "m1", None);
    // Two writes of another chat, which are a second apart: by the second, the deleted line's day
    // has had its turn, whenever its chat was last written.
    for (id, word) in [("m2", "quokkaword"), ("m3", "bilbyword")] {
        link.say(ANA, id, word);
        link.recalls(&daemon, word, "Ana");
    }

    assert!(link.file("Bo").contains("dingoword"));
    assert_eq!(link.found("dingoword"), Vec::<String>::new());
    let text: String = rusqlite::Connection::open(link.h.store_db())
        .unwrap()
        .query_row("SELECT text FROM wa_lines WHERE msg_id = 'm1'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(text, "");
}
