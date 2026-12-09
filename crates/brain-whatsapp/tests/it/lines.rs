//! Messages becoming lines, over brain's store with a fake Keychain and synthetic addresses.

use std::io::Write;
use std::sync::Arc;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use brain_index::people::{Name, Scope, Source, note_decline};
use brain_whatsapp::SessionStore;
use brain_whatsapp::hold::{Delete, HeldBy};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use jiff::SignedDuration;
use jiff::civil::{Date, date};
use jiff::tz::{Offset, TimeZone};
use whatsapp_rust::Jid;
use whatsapp_rust::types::call::{CallAction, IncomingCall, MissedCall, MissedReason};
use whatsapp_rust::types::events::{
    ContactUpdate, DecryptFailMode, DeleteMessageForMeUpdate, Event, GroupUpdate, InboundMessage,
    UnavailableType, UndecryptableMessage,
};
use whatsapp_rust::wacore::stanza::call::parse_call_stanza;
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::{DeviceStore, ProtocolStore};
use whatsapp_rust::wacore::time::Timestamp;
use whatsapp_rust::wacore::types::message::{
    EditAttribute, MessageCategory, MessageInfo, MessageSource,
};
use whatsapp_rust::wacore_binary::{Node, builder::NodeBuilder};
use whatsapp_rust::waproto::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;

use crate::hold::{GROUP, Home, LID, OTHER, OWN, PN, at, hash, home, mapping};

/// Half past eleven at night in UTC, which two hours east is the fifth.
const AT: &str = "2026-12-04T23:30:00Z";
const OWN_LID: &str = "999000999@lid";

fn jid(address: &str) -> Jid {
    address.parse().unwrap()
}

fn zone() -> TimeZone {
    TimeZone::fixed(Offset::constant(2))
}

fn seconds() -> i64 {
    AT.parse::<jiff::Timestamp>().unwrap().as_second()
}

/// A linked account whose own number is `OWN`.
pub(crate) async fn linked() -> (Home, SessionStore) {
    let h = home();
    h.run("INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', 'linked')");
    let session = h.session();
    let mut device = Device::new();
    device.pn = Some("15550009999:3@s.whatsapp.net".parse().unwrap());
    device.lid = Some("999000999:3@lid".parse().unwrap());
    session.save(&device).await.unwrap();
    (h, session)
}

/// What the port knows of a message `sender` wrote in `chat`.
pub(crate) fn info(chat: &str, sender: &str, id: &str, push_name: &str) -> MessageInfo {
    let mut info = MessageInfo {
        source: MessageSource {
            chat: jid(chat),
            sender: jid(sender),
            is_group: chat.ends_with("@g.us"),
            ..Default::default()
        },
        ..Default::default()
    };
    info.id = id.into();
    info.push_name = push_name.into();
    info.timestamp = Timestamp::from_secs(seconds()).unwrap();
    info
}

fn mine(chat: &str, id: &str) -> MessageInfo {
    let mut info = info(chat, OWN, id, "Own Push");
    info.source.is_from_me = true;
    info
}

pub(crate) fn words(text: &str) -> wa::Message {
    let mut message = wa::Message::default();
    message.conversation = Some(text.into());
    message
}

fn heard(info: MessageInfo, message: wa::Message) -> InboundMessage {
    InboundMessage::builder()
        .message(Arc::new(message))
        .info(Arc::new(info))
        .build()
}

pub(crate) async fn keep(session: &SessionStore, info: MessageInfo, message: wa::Message) {
    session
        .keep_messages(&[heard(info, message)], &zone())
        .await
        .unwrap();
}

async fn undecryptable(session: &SessionStore, info: MessageInfo, mode: DecryptFailMode) {
    let event = Event::UndecryptableMessage(
        UndecryptableMessage::builder()
            .info(Arc::new(info))
            .is_unavailable(false)
            .unavailable_type(UnavailableType::Unknown)
            .decrypt_fail_mode(mode)
            .build(),
    );
    session.keep_event(&event, &zone()).await.unwrap();
}

async fn contact(session: &SessionStore, address: &str, full: &str, first: &str) {
    let mut action = wa::sync_action_value::ContactAction::default();
    action.full_name = (!full.is_empty()).then(|| full.to_owned());
    action.first_name = (!first.is_empty()).then(|| first.to_owned());
    let event = Event::ContactUpdate(
        ContactUpdate::builder()
            .jid(jid(address))
            .timestamp(Timestamp::from_secs(seconds()).unwrap())
            .action(Box::new(action))
            .from_full_sync(true)
            .build(),
    );
    session.keep_event(&event, &zone()).await.unwrap();
}

/// Each line as its chat's name, its sender's name, its id, its kind and its words.
pub(crate) fn lines(h: &Home) -> Vec<String> {
    h.text(
        "SELECT c.name || '|' || l.sender_name || '|' || l.msg_id || '|' || l.kind || '|'
             || coalesce(l.text, '')
         FROM wa_lines l JOIN wa_chats c ON c.id = l.chat ORDER BY l.msg_id, c.name",
    )
}

fn chat_names(h: &Home) -> Vec<String> {
    h.text("SELECT name FROM wa_chats ORDER BY name")
}

fn sender_of(h: &Home, id: &str) -> Vec<u8> {
    h.conn()
        .query_row("SELECT sender FROM wa_lines WHERE msg_id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap()
}

fn chat_of(h: &Home, id: &str) -> Vec<u8> {
    h.conn()
        .query_row(
            "SELECT c.jid_hash FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
             WHERE l.msg_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

/// The days `work` marks to be written again, each as its chat and day.
async fn marks<T>(h: &Home, work: impl Future<Output = T>) -> Vec<(i64, Date)> {
    h.run("DELETE FROM wa_stale");
    work.await;
    let marked = h.text("SELECT chat || ' ' || day FROM wa_stale ORDER BY chat, day");
    marked
        .iter()
        .map(|row| {
            let (chat, day) = row.split_once(' ').unwrap();
            (chat.parse().unwrap(), day.parse().unwrap())
        })
        .collect()
}

#[tokio::test]
async fn a_message_becomes_a_line_of_its_chat_on_the_day_it_arrived() {
    let (h, session) = linked().await;

    let changed = marks(
        &h,
        keep(
            &session,
            info(
                "15550001111:4@s.whatsapp.net",
                "15550001111:4@s.whatsapp.net",
                "m1",
                "Pat",
            ),
            words("see you at eight"),
        ),
    )
    .await;

    assert_eq!(changed, [(1, date(2026, 12, 5))]);
    assert_eq!(lines(&h), ["Pat|Pat|m1|text|see you at eight"]);
    assert_eq!(sender_of(&h, "m1"), hash(PN));
    assert_eq!(chat_of(&h, "m1"), hash(PN));
    assert_eq!(
        h.text(
            "SELECT c.vault || '|' || c.is_group || '|' || l.day || '|' || l.at || '|' || l.voice
                 || '|' || l.state || '|' || (l.quote IS NULL) || '|' ||
                 NOT EXISTS(SELECT 1 FROM wa_folders f WHERE f.jid_hash = c.jid_hash)
             FROM wa_lines l JOIN wa_chats c ON c.id = l.chat"
        ),
        [format!("v|0|2026-12-05|{}|none|live|1|1", seconds())]
    );
}

#[tokio::test]
async fn a_group_line_names_its_sender_and_leaves_the_group_its_short_name() {
    let (h, session) = linked().await;

    keep(&session, info(GROUP, PN, "g1", "Pat"), words("one")).await;
    keep(&session, info(GROUP, OTHER, "g2", ""), words("two")).await;

    assert_eq!(
        lines(&h),
        [
            "120363000000000001|Pat|g1|text|one",
            "120363000000000001|+15550002222|g2|text|two",
        ]
    );
    assert_eq!(h.count("wa_chats WHERE is_group = 1"), 1);
    assert_eq!(chat_of(&h, "g1"), hash(GROUP));
    assert_eq!(sender_of(&h, "g2"), hash(OTHER));
}

/// In a note `Me` is the person, so no name another gives themselves reads as it.
#[tokio::test]
async fn no_name_another_gives_themselves_reads_as_me() {
    let (h, session) = linked().await;

    for (id, name) in [
        ("g1", "Me"),
        ("g2", " me "),
        ("g3", "ME."),
        ("g4", "M\u{200b}e"),
        ("g5", "Me: yes"),
        ("g6", "Mel"),
        ("g7", "Me Smith"),
    ] {
        keep(&session, info(GROUP, OTHER, id, name), words("sent")).await;
    }

    let names = h.text("SELECT sender_name FROM wa_lines ORDER BY msg_id");
    let number = "+15550002222";
    assert_eq!(
        names,
        [number, number, number, number, number, "Mel", "Me Smith"]
    );
}

/// The person's own words are `Me`, and never name the chat. The other side's name does, once
/// they write.
#[tokio::test]
async fn my_own_messages_are_me_and_the_chat_is_named_for_the_other_side() {
    let (h, session) = linked().await;

    keep(&session, mine(PN, "m1"), words("hello")).await;
    assert_eq!(lines(&h), ["+15550001111|Me|m1|text|hello"]);
    assert_eq!(sender_of(&h, "m1"), hash(OWN));

    keep(&session, info(PN, PN, "m2", "Pat"), words("hi")).await;
    keep(&session, info(PN, PN, "m3", "Patricia"), words("again")).await;

    assert_eq!(chat_names(&h), ["Pat"]);
}

#[tokio::test]
async fn only_direct_chats_and_groups_become_lines() {
    let (h, session) = linked().await;
    let mut status = info("status@broadcast", PN, "s", "Pat");
    status.source.is_group = true;
    let mut stanza = info(PN, PN, "t", "Pat");
    stanza.is_status_stanza = true;
    let mut react = wa::message::ReactionMessage::default();
    react.text = Some("quokka-reaction".into());
    let mut reaction = wa::Message::default();
    reaction.reaction_message = Some(react).into();

    for (info, message) in [
        (status, words("a status")),
        (
            info("120363000000000002@newsletter", PN, "n", ""),
            words("news"),
        ),
        (
            info("1600000000@broadcast", PN, "b", ""),
            words("to a list"),
        ),
        (stanza, words("a status too")),
        (info(PN, PN, "r", "Pat"), reaction),
    ] {
        assert_eq!(marks(&h, keep(&session, info, message)).await, []);
    }

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// `message` as a client wraps it for another device, a disappearing chat and the like.
fn wrapped(message: wa::Message, how: &str) -> wa::Message {
    let mut outer = wa::Message::default();
    let mut future = wa::message::FutureProofMessage::default();
    future.message = Some(message.clone()).into();
    match how {
        "ephemeral" => outer.ephemeral_message = Some(future).into(),
        "view once" => outer.view_once_message = Some(future).into(),
        "view once 2" => outer.view_once_message_v2 = Some(future).into(),
        "view once 3" => outer.view_once_message_v2_extension = Some(future).into(),
        "captioned" => outer.document_with_caption_message = Some(future).into(),
        "sticker" => outer.lottie_sticker_message = Some(future).into(),
        "edited" => outer.edited_message = Some(future).into(),
        "sent" => {
            let mut sent = wa::message::DeviceSentMessage::default();
            sent.message = Some(message).into();
            outer.device_sent_message = Some(sent).into();
        }
        other => panic!("no wrapper {other}"),
    }
    outer
}

fn protocol(kind: wa::message::protocol_message::Type, text: &str) -> wa::Message {
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(kind);
    protocol.edited_message = Some(words(text)).into();
    let mut message = wa::Message::default();
    message.protocol_message = Some(protocol).into();
    message
}

#[tokio::test]
async fn an_edit_or_delete_that_names_no_message_reaches_no_row() {
    use wa::message::protocol_message::Type;
    let (h, session) = linked().await;
    let attributed = |attribute| {
        let mut info = info(PN, PN, "m1", "quokka-name");
        info.edit = attribute;
        info
    };
    let plain = || info(PN, PN, "m1", "quokka-name");
    // None of these says which message it is about.
    let edited = protocol(Type::MESSAGE_EDIT, "quokka-edit");
    let mut secret = wa::message::SecretEncryptedMessage::default();
    secret.secret_enc_type =
        Some(wa::message::secret_encrypted_message::SecretEncType::MESSAGE_EDIT);
    let mut sealed = wa::Message::default();
    sealed.secret_encrypted_message = Some(secret).into();

    for (info, message) in [
        (attributed(EditAttribute::MessageEdit), sealed),
        (attributed(EditAttribute::MessageEdit), words("quokka-edit")),
        (
            attributed(EditAttribute::SenderRevoke),
            words("quokka-edit"),
        ),
        (attributed(EditAttribute::AdminRevoke), words("quokka-edit")),
        (plain(), edited.clone()),
        (plain(), protocol(Type::REVOKE, "quokka-edit")),
        (plain(), wrapped(edited.clone(), "edited")),
        (plain(), wrapped(edited.clone(), "sent")),
        (plain(), wrapped(edited, "ephemeral")),
    ] {
        assert_eq!(marks(&h, keep(&session, info, message)).await, []);
    }
    // A delete for me is the phone's own record, not a message.
    let mut for_me = info(OWN, OWN, "d", "");
    for_me.category = MessageCategory::Peer;
    keep(&session, for_me, protocol(Type::REVOKE, "quokka-edit")).await;

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
    for words in ["quokka-edit", "quokka-name"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// The id a message of a change goes by: not the id of the line it changes.
const CHANGE: &str = "change";

/// A protocol message about the line `target`, as the sender's client makes it.
fn changes(
    kind: wa::message::protocol_message::Type,
    target: &str,
) -> wa::message::ProtocolMessage {
    let mut key = wa::MessageKey::default();
    key.id = Some(target.into());
    key.from_me = Some(true);
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(kind);
    protocol.key = Some(key).into();
    protocol
}

fn carrying(protocol: wa::message::ProtocolMessage) -> wa::Message {
    let mut message = wa::Message::default();
    message.protocol_message = Some(protocol).into();
    message
}

/// The edit of `target` to say `text`, made `later` seconds after `AT`.
fn edit_of(target: &str, text: &str, later: i64) -> wa::Message {
    let mut protocol = changes(wa::message::protocol_message::Type::MESSAGE_EDIT, target);
    protocol.edited_message = Some(words(text)).into();
    protocol.timestamp_ms = Some((seconds() + later) * 1000);
    carrying(protocol)
}

/// What the port knows of a stanza that changes a line, as `attribute` says it does.
fn changing(chat: &str, sender: &str, attribute: EditAttribute) -> MessageInfo {
    let mut info = info(chat, sender, CHANGE, "Pat");
    info.edit = attribute;
    info
}

/// Each line as its id, its state, its kind and its words.
fn states(h: &Home) -> Vec<String> {
    h.text(
        "SELECT msg_id || '|' || state || '|' || kind || '|' || coalesce(text, '-')
         FROM wa_lines ORDER BY msg_id, rowid",
    )
}

#[tokio::test]
async fn edit_replaces_the_line_and_marks_it() {
    let (h, session) = linked().await;
    keep(&session, info(PN, PN, "m1", "Pat"), words("quokka-first")).await;
    let edit = changing(PN, PN, EditAttribute::MessageEdit);

    let changed = marks(&h, keep(&session, edit, edit_of("m1", "second", 60))).await;

    assert_eq!(changed, [(1, date(2026, 12, 5))]);
    assert_eq!(states(&h), ["m1|edited|text|second"]);
    assert!(!h.on_disk("quokka-first"));

    // The port reads a protocol message with new words as an edit, whatever type it gives.
    said(&session, "m2", "quokka-untyped").await;
    let mut untyped = changes(wa::message::protocol_message::Type::MESSAGE_EDIT, "m2");
    untyped.r#type = None;
    untyped.edited_message = Some(words("third")).into();
    let edit = changing(PN, PN, EditAttribute::MessageEdit);
    keep(&session, edit, carrying(untyped)).await;
    // One with none, such as the setting for disappearing messages, is no edit.
    said(&session, "m3", "stays").await;
    let setting = changes(wa::message::protocol_message::Type::EPHEMERAL_SETTING, "m3");
    keep(&session, info(PN, PN, CHANGE, "Pat"), carrying(setting)).await;
    // An edited message as it now is, live: the line, marked.
    let whole = wrapped(words("as it now is"), "edited");
    keep(&session, info(PN, PN, "w1", "Pat"), whole).await;
    // In a chat with disappearing messages both come wrapped once more.
    said(&session, "m4", "quokka-fleeting").await;
    let edit = changing(PN, PN, EditAttribute::MessageEdit);
    let fleeting = wrapped(edit_of("m4", "fourth", 60), "ephemeral");
    keep(&session, edit, fleeting).await;
    said(&session, "m5", "quokka-within").await;
    let edit = changing(PN, PN, EditAttribute::MessageEdit);
    let within = wrapped(wrapped(edit_of("m5", "fifth", 60), "ephemeral"), "edited");
    keep(&session, edit, within).await;

    assert_eq!(
        states(&h),
        [
            "m1|edited|text|second",
            "m2|edited|text|third",
            "m3|live|text|stays",
            "m4|edited|text|fourth",
            "m5|edited|text|fifth",
            "w1|edited|text|as it now is",
        ]
    );
    assert!(!h.on_disk("quokka-untyped"));
}

/// A status or a channel is no chat, so nothing is set aside for one.
#[tokio::test]
async fn a_change_in_what_is_no_chat_keeps_nothing() {
    let (h, session) = linked().await;
    let channel = "120363000000000009@newsletter";

    let info = changing(channel, PN, EditAttribute::SenderRevoke);
    keep(&session, info, revoke_of("m1", None)).await;

    assert_eq!((h.count("wa_chats"), h.count("wa_lines")), (0, 0));
}

/// The delete of `target` for everyone, as its sender's client makes it, or with `author` as a
/// group's admin does of another's.
fn revoke_of(target: &str, author: Option<&str>) -> wa::Message {
    let mut protocol = changes(wa::message::protocol_message::Type::REVOKE, target);
    let key = protocol.key.as_option_mut().unwrap();
    key.from_me = Some(author.is_none());
    key.participant = author.map(str::to_owned);
    carrying(protocol)
}

/// Its sender deletes `target` in the direct chat with `PN`.
async fn revoke(session: &SessionStore, target: &str) {
    let info = changing(PN, PN, EditAttribute::SenderRevoke);
    keep(session, info, revoke_of(target, None)).await;
}

/// Its sender edits `target` in the direct chat with `PN`.
async fn edit(session: &SessionStore, target: &str, text: &str, later: i64) {
    let info = changing(PN, PN, EditAttribute::MessageEdit);
    keep(session, info, edit_of(target, text, later)).await;
}

/// The message `id` of `PN` in their chat with the person.
async fn said(session: &SessionStore, id: &str, text: &str) {
    keep(session, info(PN, PN, id, "Pat"), words(text)).await;
}

fn parked(h: &Home) -> Vec<String> {
    h.text("SELECT msg_id || '|' || text FROM wa_pending ORDER BY msg_id")
}

#[tokio::test]
async fn delete_for_everyone_takes_the_words_out_of_the_line() {
    let (h, session) = linked().await;
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    let mut voice = wa::Message::default();
    voice.audio_message = Some(audio).into();
    said(&session, "m1", "quokka-words").await;
    keep(&session, info(PN, PN, "v1", "Pat"), voice).await;
    // A reply goes with what it quoted.
    let quoting = reply(words("quokka-quoted"), OTHER, None);
    keep(&session, info(PN, PN, "r1", "Pat"), quoting).await;

    assert_eq!(
        marks(&h, revoke(&session, "m1")).await,
        [(1, date(2026, 12, 5))]
    );
    revoke(&session, "v1").await;
    revoke(&session, "r1").await;

    assert_eq!(
        states(&h),
        [
            "m1|deleted|deleted|",
            "r1|deleted|deleted|",
            "v1|deleted|deleted|"
        ]
    );
    assert!(!h.on_disk("quokka-quoted"));
    assert_eq!(
        h.text(
            "SELECT voice || (media_ref IS NULL) || (edited_at IS NULL) FROM wa_lines
             WHERE msg_id = 'v1'"
        ),
        ["none11"]
    );
    assert!(!h.on_disk("quokka-words"));
}

/// Nothing replaces a delete: no edit, no resend, no later delete by another hand.
#[tokio::test]
async fn nothing_brings_a_deleted_line_back() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-words").await;
    revoke(&session, "m1").await;

    assert_eq!(marks(&h, edit(&session, "m1", "quokka-edit", 60)).await, []);
    assert_eq!(marks(&h, said(&session, "m1", "quokka-words")).await, []);
    assert_eq!(marks(&h, revoke(&session, "m1")).await, []);

    assert_eq!(states(&h), ["m1|deleted|deleted|"]);
    assert_eq!(parked(&h), Vec::<String>::new());
    for words in ["quokka-words", "quokka-edit"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

#[tokio::test]
async fn an_older_edit_replaces_no_newer_one_and_the_same_one_changes_nothing() {
    let (h, session) = linked().await;
    said(&session, "m1", "first").await;
    edit(&session, "m1", "third", 120).await;

    assert_eq!(
        marks(&h, edit(&session, "m1", "quokka-second", 60)).await,
        []
    );
    assert_eq!(marks(&h, edit(&session, "m1", "third", 120)).await, []);

    assert_eq!(states(&h), ["m1|edited|text|third"]);
    assert!(!h.on_disk("quokka-second"));
}

#[tokio::test]
async fn edit_or_delete_before_the_original_is_parked_or_tombstoned() {
    let (h, session) = linked().await;
    // The edits come in the wrong order.
    assert_eq!(marks(&h, edit(&session, "m1", "third", 120)).await, []);
    assert_eq!(
        marks(&h, edit(&session, "m1", "quokka-second", 60)).await,
        []
    );
    assert_eq!(parked(&h), ["m1|third"]);
    // A delete takes what was set aside, and no edit is set aside after it.
    edit(&session, "m2", "quokka-parked", 60).await;
    revoke(&session, "m2").await;
    edit(&session, "m2", "quokka-late", 90).await;
    assert_eq!(parked(&h), ["m1|third"]);
    assert_eq!(states(&h), ["m2|deleted|deleted|-"]);
    for words in ["quokka-second", "quokka-parked", "quokka-late"] {
        assert!(!h.on_disk(words), "{words}");
    }

    // The originals come, and one comes again.
    assert_eq!(
        marks(&h, said(&session, "m1", "quokka-first")).await,
        [(1, date(2026, 12, 5))]
    );
    assert_eq!(marks(&h, said(&session, "m2", "quokka-deleted")).await, []);
    assert_eq!(marks(&h, said(&session, "m1", "quokka-first")).await, []);

    assert_eq!(states(&h), ["m1|edited|text|third", "m2|deleted|deleted|-"]);
    assert_eq!(parked(&h), Vec::<String>::new());
    for words in ["quokka-first", "quokka-deleted"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

#[tokio::test]
async fn an_edit_that_comes_before_a_voice_note_leaves_no_way_to_its_audio() {
    let (h, session) = linked().await;
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    let mut voice = wa::Message::default();
    voice.audio_message = Some(audio).into();
    edit(&session, "v1", "written", 60).await;

    keep(&session, info(PN, PN, "v1", "Pat"), voice.clone()).await;
    // And one that comes after it.
    keep(&session, info(PN, PN, "v2", "Pat"), voice).await;
    edit(&session, "v2", "written", 60).await;

    assert_eq!(
        h.text("SELECT voice || (media_ref IS NULL) || text FROM wa_lines"),
        ["none1written", "none1written"]
    );
}

/// The delete of a line that has not arrived is made on the day it was made.
#[tokio::test]
async fn a_tombstone_has_the_day_and_zone_of_the_delete() {
    let (h, session) = linked().await;

    revoke(&session, "m1").await;

    assert_eq!(
        h.text(
            "SELECT day || ' ' || utc_offset || ' ' || at || ' ' || (sender_name IS NULL)
             FROM wa_lines"
        ),
        [format!("2026-12-05 7200 {} 1", seconds())]
    );
    assert_eq!(chat_names(&h), ["+15550001111"]);
}

/// A delete or an edit applies to the sender's own message, whoever names its id. An admin's
/// delete in a group is the one thing done to another's.
#[tokio::test]
async fn another_persons_stanza_naming_the_id_changes_nothing() {
    let (h, session) = linked().await;
    let theirs = |attribute| changing(GROUP, OTHER, attribute);
    keep(&session, info(GROUP, PN, "g1", "Pat"), words("one")).await;
    keep(&session, info(GROUP, PN, "g2", "Pat"), words("two")).await;
    said(&session, "m1", "direct").await;
    keep(&session, mine(PN, "own"), words("mine")).await;
    let before = states(&h);
    // As the other member: their own delete and edit, a delete that claims to be an admin's in
    // the message and not in the stanza, and one that is an admin's by its stanza only.
    let attempts = [
        (theirs(EditAttribute::SenderRevoke), revoke_of("g1", None)),
        (
            theirs(EditAttribute::MessageEdit),
            edit_of("g1", "forged", 60),
        ),
        (
            theirs(EditAttribute::SenderRevoke),
            revoke_of("g1", Some(PN)),
        ),
        (theirs(EditAttribute::AdminRevoke), revoke_of("g1", None)),
        // In a direct chat there is no admin: the other side takes none of the person's.
        (
            changing(PN, PN, EditAttribute::AdminRevoke),
            revoke_of("own", Some(OWN)),
        ),
        // Nor does a chat's stanza reach a line of another chat.
        (
            changing(GROUP, PN, EditAttribute::SenderRevoke),
            revoke_of("m1", None),
        ),
        // An admin takes another's line and writes none of it.
        (theirs(EditAttribute::AdminRevoke), {
            let mut forged = edit_of("g2", "forged", 60);
            let protocol = forged.protocol_message.as_option_mut().unwrap();
            let key = protocol.key.as_option_mut().unwrap();
            (key.from_me, key.participant) = (Some(false), Some(PN.to_owned()));
            forged
        }),
    ];

    for (info, message) in attempts {
        keep(&session, info, message).await;
    }

    let after: Vec<String> = states(&h)
        .into_iter()
        .filter(|line| !line.ends_with('-'))
        .collect();
    assert_eq!(after, before);

    keep(
        &session,
        theirs(EditAttribute::AdminRevoke),
        revoke_of("g1", Some(PN)),
    )
    .await;

    assert_eq!(
        h.text("SELECT state || kind FROM wa_lines WHERE msg_id = 'g1' AND text = ''"),
        ["deletedremoved"]
    );
}

/// An admin takes the person's own message, named by either of their addresses.
#[tokio::test]
async fn an_admin_takes_the_persons_own_message() {
    let (h, session) = linked().await;
    keep(&session, mine(GROUP, "g1"), words("mine")).await;

    keep(
        &session,
        changing(GROUP, OTHER, EditAttribute::AdminRevoke),
        revoke_of("g1", Some(OWN_LID)),
    )
    .await;

    assert_eq!(states(&h), ["g1|deleted|removed|"]);
}

/// A key that says its sender wrote the line names no other author, whatever its participant. And
/// the person's own delete is theirs from a device under an address brain has no pair for.
#[tokio::test]
async fn a_delete_of_ones_own_line_is_a_senders() {
    let (h, session) = linked().await;
    keep(&session, info(GROUP, PN, "g1", "Pat"), words("one")).await;
    keep(&session, info(GROUP, OTHER, "g1", "Sam"), words("two")).await;
    keep(&session, mine(GROUP, "g2"), words("mine")).await;
    let mut own = revoke_of("g1", None);
    let protocol = own.protocol_message.as_option_mut().unwrap();
    protocol.key.as_option_mut().unwrap().participant = Some(OTHER.to_owned());

    let admins = changing(GROUP, PN, EditAttribute::AdminRevoke);
    keep(&session, admins, own).await;
    let mut from_phone = changing(GROUP, "777000777@lid", EditAttribute::SenderRevoke);
    from_phone.source.is_from_me = true;
    keep(&session, from_phone, revoke_of("g2", None)).await;

    assert_eq!(
        h.text("SELECT msg_id || kind || text FROM wa_lines ORDER BY msg_id, rowid"),
        ["g1deleted", "g1texttwo", "g2deleted"]
    );
}

/// An admin's delete whose author does not read is its sender's own delete, and reaches nobody
/// else's line.
#[tokio::test]
async fn an_admin_delete_with_an_unreadable_author_takes_nobody_elses_line() {
    let (h, session) = linked().await;
    keep(&session, info(GROUP, PN, "g1", "Pat"), words("one")).await;
    keep(&session, info(GROUP, OTHER, "g1", "Sam"), words("two")).await;

    let admins = changing(GROUP, OTHER, EditAttribute::AdminRevoke);
    keep(&session, admins, revoke_of("g1", Some("nonsense@@"))).await;

    assert_eq!(
        h.text("SELECT state || ' ' || kind || ' ' || text FROM wa_lines ORDER BY rowid"),
        ["live text one", "deleted deleted "]
    );
}

#[tokio::test]
async fn delete_for_me_changes_nothing() {
    let (h, session) = linked().await;
    said(&session, "m1", "kept").await;
    let mut action = wa::sync_action_value::DeleteMessageForMeAction::default();
    action.delete_media = Some(true);
    let for_me = Event::DeleteMessageForMeUpdate(
        DeleteMessageForMeUpdate::builder()
            .chat_jid(jid(PN))
            .message_id("m1".to_owned())
            .from_me(false)
            .timestamp(Timestamp::from_secs(seconds()).unwrap())
            .action(Box::new(action))
            .from_full_sync(false)
            .build(),
    );

    assert_eq!(
        marks(&h, async {
            session.keep_event(&for_me, &zone()).await.unwrap();
        })
        .await,
        []
    );

    assert_eq!(states(&h), ["m1|live|text|kept"]);
}

/// An edit the port could not open, and one whose new content brain does not read, still take
/// the words the line had.
#[tokio::test]
async fn an_edit_that_cannot_be_read_still_takes_the_earlier_words() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-one").await;
    said(&session, "m2", "quokka-two").await;
    let mut target = wa::MessageKey::default();
    target.id = Some("m1".into());
    let mut secret = wa::message::SecretEncryptedMessage::default();
    secret.secret_enc_type =
        Some(wa::message::secret_encrypted_message::SecretEncType::MESSAGE_EDIT);
    secret.target_message_key = Some(target).into();
    let mut sealed = wa::Message::default();
    sealed.secret_encrypted_message = Some(secret).into();
    let mut unknown = changes(wa::message::protocol_message::Type::MESSAGE_EDIT, "m2");
    unknown.edited_message = Some(wa::Message::default()).into();

    let stanza = || changing(PN, PN, EditAttribute::MessageEdit);
    keep(&session, stanza(), sealed.clone()).await;
    keep(&session, stanza(), carrying(unknown)).await;
    said(&session, "m4", "quokka-four").await;
    let nothing = changes(wa::message::protocol_message::Type::MESSAGE_EDIT, "m4");
    keep(&session, stanza(), carrying(nothing)).await;
    // An edit of an event, sealed the same way, is of no line.
    said(&session, "m3", "stays").await;
    let secret = sealed.secret_encrypted_message.as_option_mut().unwrap();
    secret.secret_enc_type = Some(wa::message::secret_encrypted_message::SecretEncType::EVENT_EDIT);
    secret.target_message_key.as_option_mut().unwrap().id = Some("m3".into());
    keep(&session, stanza(), sealed).await;

    assert_eq!(
        states(&h),
        [
            "m1|edited|unread|[could not read this edit]",
            "m2|edited|unread|[could not read this edit]",
            "m3|live|text|stays",
            "m4|edited|unread|[could not read this edit]",
        ]
    );
    for words in ["quokka-one", "quokka-two", "quokka-four"] {
        assert!(!h.on_disk(words), "{words}");
    }
    // The original sent again does not bring them back, as it would a message not read.
    said(&session, "m1", "quokka-one").await;
    assert!(!h.on_disk("quokka-one"));
}

#[tokio::test]
async fn an_edit_replaces_a_line_that_could_not_be_read() {
    let (h, session) = linked().await;
    undecryptable(&session, info(PN, PN, "m1", ""), DecryptFailMode::Show).await;

    edit(&session, "m1", "second", 60).await;
    said(&session, "m1", "quokka-first").await;

    assert_eq!(states(&h), ["m1|edited|text|second"]);
    assert!(!h.on_disk("quokka-first"));
}

/// A held chat keeps what it had until the person says yes, so a delete there still takes its
/// words, and an edit takes the old ones and stores no new ones.
#[tokio::test]
async fn a_held_chat_takes_no_new_words_and_still_gives_up_old_ones() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-one").await;
    said(&session, "m2", "quokka-two").await;
    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);

    edit(&session, "m1", "quokka-new", 60).await;
    revoke(&session, "m2").await;
    edit(&session, "m3", "quokka-parked", 60).await;
    revoke(&session, "m4").await;

    assert_eq!(states(&h), ["m1|edited|text|", "m2|deleted|deleted|"]);
    assert_eq!(parked(&h), Vec::<String>::new());
    for words in ["quokka-one", "quokka-two", "quokka-new", "quokka-parked"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// An edit that waits is emptied by a newer one that a hold lets store nothing of, so the
/// original that comes after an unhold shows neither.
#[tokio::test]
async fn a_newer_edit_in_a_held_chat_takes_the_parked_words() {
    let (h, session) = linked().await;
    edit(&session, "m1", "quokka-a", 60).await;
    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);

    edit(&session, "m1", "quokka-b", 120).await;

    assert_eq!(parked(&h), ["m1|"]);
    for words in ["quokka-a", "quokka-b"] {
        assert!(!h.on_disk(words), "{words}");
    }
    h.run("DELETE FROM wa_holds");
    said(&session, "m1", "quokka-first").await;
    assert_eq!(states(&h), ["m1|edited|text|"]);
    assert!(!h.on_disk("quokka-first"));
}

/// An edit brought again says nothing new, though a hold keeps its words from being stored to
/// compare: the line and the waiting edit keep what they say, and no day is written for it.
#[tokio::test]
async fn the_same_edit_brought_again_to_a_held_chat_keeps_its_words() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-first").await;
    edit(&session, "m1", "second", 60).await;
    edit(&session, "m2", "waiting", 60).await;
    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);

    let changed = marks(&h, edit(&session, "m1", "second", 60)).await;
    edit(&session, "m2", "waiting", 60).await;

    assert_eq!(states(&h), ["m1|edited|text|second"]);
    assert_eq!(parked(&h), ["m2|waiting"]);
    assert_eq!(changed, []);
}

/// A line a hold left without its edit's words has none to tell that edit from another by, so
/// the edit brought again after the hold changes nothing.
#[tokio::test]
async fn an_edit_a_hold_emptied_brought_again_after_it_changes_nothing() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-first").await;
    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);
    edit(&session, "m1", "quokka-second", 60).await;
    h.run("DELETE FROM wa_holds");

    let changed = marks(&h, edit(&session, "m1", "quokka-second", 60)).await;

    assert_eq!(states(&h), ["m1|edited|text|"]);
    assert_eq!(changed, []);
}

/// An edit that cannot be read says nothing that differs from one made at the same time: for all
/// brain can tell it is that one brought again.
#[tokio::test]
async fn an_unreadable_edit_of_the_same_time_takes_no_words() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-first").await;
    edit(&session, "m1", "second", 60).await;
    let mut unreadable = changes(wa::message::protocol_message::Type::MESSAGE_EDIT, "m1");
    unreadable.edited_message = Some(wa::Message::default()).into();
    unreadable.timestamp_ms = Some((seconds() + 60) * 1000);

    let info = changing(PN, PN, EditAttribute::MessageEdit);
    let changed = marks(&h, keep(&session, info, carrying(unreadable))).await;

    assert_eq!(states(&h), ["m1|edited|text|second"]);
    assert_eq!(changed, []);
}

/// A held delete takes the waiting edit that kept the first words out, so it leaves the
/// message's place deleted: the original that comes after an unhold shows nothing.
#[tokio::test]
async fn a_held_delete_of_a_waiting_edit_keeps_the_original_out() {
    let (h, session) = linked().await;
    edit(&session, "m1", "quokka-a", 60).await;
    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);

    revoke(&session, "m1").await;

    assert_eq!(parked(&h), Vec::<String>::new());
    h.run("DELETE FROM wa_holds");
    said(&session, "m1", "quokka-first").await;
    assert_eq!(states(&h), ["m1|deleted|deleted|-"]);
    for words in ["quokka-a", "quokka-first"] {
        assert!(!h.on_disk(words), "{words}");
    }
    // Dated by the delete, as one that is not held is.
    assert_eq!(
        h.text("SELECT day || ' ' || utc_offset || ' ' || at FROM wa_lines"),
        [format!("2026-12-05 7200 {}", seconds())]
    );
}

/// A waiting edit's seven days run from the newest one heard.
#[tokio::test]
async fn a_newer_waiting_edit_starts_its_seven_days_again() {
    let (h, session) = linked().await;
    let waiting = |h: &Home| h.text("SELECT text || (parked_at > 0) FROM wa_pending");
    edit(&session, "m1", "second", 60).await;
    h.run("UPDATE wa_pending SET parked_at = 0");

    edit(&session, "m1", "first", 30).await;
    assert_eq!(waiting(&h), ["second0"]);
    edit(&session, "m1", "third", 90).await;
    assert_eq!(waiting(&h), ["third1"]);
}

/// History gives an edited message no time of its edit, so two that differ cannot be ordered:
/// one of them was withdrawn, and neither is kept.
#[tokio::test]
async fn two_history_forms_that_differ_keep_neither_text() {
    let (h, session) = linked().await;
    let chunk = |text| {
        let now = saying(PN, "m1", wrapped(words(text), "edited"));
        synced(vec![conversation(PN, None, vec![now])])
    };
    let one = chunk("quokka-one");
    session.keep_history(&one, &zone()).await.unwrap();
    assert_eq!(
        marks(&h, async {
            session.keep_history(&one, &zone()).await.unwrap();
        })
        .await,
        []
    );
    assert_eq!(states(&h), ["m1|edited|text|quokka-one"]);

    let two = chunk("quokka-two");
    session.keep_history(&two, &zone()).await.unwrap();

    let neither = ["m1|edited|unread|[could not read this edit]"];
    assert_eq!(states(&h), neither);
    for words in ["quokka-one", "quokka-two"] {
        assert!(!h.on_disk(words), "{words}");
    }
    // Brought again, neither comes back, and no day is written again for it.
    for again in [&one, &two] {
        assert_eq!(
            marks(&h, async {
                session.keep_history(again, &zone()).await.unwrap();
            })
            .await,
            []
        );
        assert_eq!(states(&h), neither);
    }
    // An edit with a time of its own is later than the message.
    edit(&session, "m1", "since", 60).await;
    assert_eq!(states(&h), ["m1|edited|text|since"]);
}

/// History can have an admin's delete as the protocol says it, with no stanza to say whose line
/// it takes: the phone it comes from took it, so the author it names is believed.
#[tokio::test]
async fn a_history_admin_delete_in_protocol_form_takes_the_authors_line() {
    let (h, session) = linked().await;
    keep(
        &session,
        info(GROUP, PN, "g1", "Pat"),
        words("quokka-group"),
    )
    .await;
    keep(&session, info(GROUP, PN, "g2", "Pat"), words("two")).await;
    let by = |participant, id, message| {
        let mut past = past(GROUP, id, false, Some(participant), "");
        past.message.as_option_mut().unwrap().message = Some(message).into();
        past
    };
    // The second names its own sender as the author: that is their own delete.
    let chunk = synced(vec![conversation(
        GROUP,
        None,
        vec![
            by(OTHER, "r1", revoke_of("g1", Some(PN))),
            by(PN, "r2", revoke_of("g2", Some(PN))),
        ],
    )]);

    session.keep_history(&chunk, &zone()).await.unwrap();

    assert_eq!(states(&h), ["g1|deleted|removed|", "g2|deleted|deleted|"]);
    assert!(!h.on_disk("quokka-group"));
}

/// A person's own delete may name them by their other address, in history, which has no stanza
/// to say whether it was an admin's.
#[tokio::test]
async fn a_history_delete_naming_the_senders_other_address_is_their_own() {
    let (h, session) = linked().await;
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    for id in ["g1", "g2"] {
        keep(&session, info(GROUP, PN, id, "Pat"), words("quokka-group")).await;
    }
    let by = |participant, id, target, author| {
        let mut past = past(GROUP, id, false, Some(participant), "");
        past.message.as_option_mut().unwrap().message =
            Some(revoke_of(target, Some(author))).into();
        past
    };
    let chunk = synced(vec![conversation(
        GROUP,
        None,
        vec![by(PN, "r1", "g1", LID), by(LID, "r2", "g2", PN)],
    )]);

    session.keep_history(&chunk, &zone()).await.unwrap();

    let group = h.text(
        "SELECT msg_id || '|' || state || '|' || kind FROM wa_lines
         WHERE msg_id LIKE 'g%' ORDER BY msg_id",
    );
    assert_eq!(group, ["g1|deleted|deleted", "g2|deleted|deleted"]);
}

async fn renamed(session: &SessionStore, group: &str, subject: &str) {
    let action = GroupNotificationAction::subject()
        .subject(subject.to_owned())
        .build();
    let event = Event::GroupUpdate(
        GroupUpdate::builder()
            .group_jid(jid(group))
            .timestamp(Timestamp::from_secs(seconds()).unwrap())
            .is_lid_addressing_mode(false)
            .action(Box::new(action))
            .build(),
    );
    session.keep_event(&event, &zone()).await.unwrap();
}

/// A group's new subject renames the chat brain has of it. It makes no chat, and renames no held
/// one: a subject is words of the chat.
#[tokio::test]
async fn a_new_subject_renames_only_a_chat_brain_keeps() {
    let (h, session) = linked().await;
    let held = "120363000000000002@g.us";
    keep(&session, info(GROUP, PN, "g1", "Pat"), words("one")).await;
    keep(&session, info(held, PN, "g2", "Pat"), words("two")).await;
    // A group has no number, so it is held by what it is called.
    h.set("120363000000000002", HeldBy::Person, Delete::OnAYes);
    assert_eq!(h.count("wa_holds"), 1);

    renamed(&session, GROUP, "Book club").await;
    renamed(&session, GROUP, "").await;
    renamed(&session, held, "quokka-subject").await;
    renamed(&session, "120363000000000003@g.us", "Never heard of").await;

    assert_eq!(chat_names(&h), ["120363000000000002", "Book club"]);
    assert!(!h.on_disk("quokka-subject"));
}

/// A message of a history chunk that is a notice where a deleted one was.
fn notice(
    chat: &str,
    id: &str,
    from_me: bool,
    participant: Option<&str>,
    stub: wa::web_message_info::StubType,
) -> wa::HistorySyncMsg {
    let mut message = past(chat, id, from_me, participant, "");
    let info = message.message.as_option_mut().unwrap();
    info.message = None.into();
    info.message_stub_type = Some(stub);
    message
}

/// A message of a history chunk that says `message`.
fn saying(chat: &str, id: &str, message: wa::Message) -> wa::HistorySyncMsg {
    let mut past = past(chat, id, false, None, "");
    past.message.as_option_mut().unwrap().message = Some(message).into();
    past
}

fn synced(conversations: Vec<wa::Conversation>) -> Vec<u8> {
    let mut sync = wa::HistorySync::default();
    sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
    sync.conversations = conversations;
    zipped(&sync)
}

#[tokio::test]
async fn history_says_edits_and_deletes_in_its_own_shapes() {
    use wa::web_message_info::StubType;
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-one").await;
    said(&session, "m2", "quokka-two").await;
    keep(
        &session,
        info(GROUP, PN, "g1", "Pat"),
        words("quokka-group"),
    )
    .await;
    let chunk = synced(vec![
        conversation(
            PN,
            None,
            vec![
                notice(PN, "m1", false, None, StubType::REVOKE),
                // An edit as a message of its own, under its own id.
                saying(PN, "e2", edit_of("m2", "edited two", 60)),
                // An edited message as it now is, plain and as the protocol says it.
                saying(PN, "m3", wrapped(words("edited three"), "edited")),
                saying(
                    PN,
                    "m4",
                    wrapped(edit_of("m4", "edited four", 60), "edited"),
                ),
                notice(PN, "m5", false, None, StubType::REVOKE),
            ],
        ),
        conversation(
            GROUP,
            None,
            vec![notice(GROUP, "g1", false, Some(PN), StubType::ADMIN_REVOKE)],
        ),
    ]);

    session.keep_history(&chunk, &zone()).await.unwrap();

    assert_eq!(
        states(&h),
        [
            "g1|deleted|removed|",
            "m1|deleted|deleted|",
            "m2|edited|text|edited two",
            "m3|edited|text|edited three",
            "m5|deleted|deleted|-",
        ]
    );
    // The protocol's form of `m4` came with no line of it: it waits for one.
    assert_eq!(parked(&h), ["m4|edited four"]);
    for words in ["quokka-one", "quokka-two", "quokka-group"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// A chunk with what the messages first said, brought again after they were edited and deleted,
/// undoes neither.
#[tokio::test]
async fn a_replayed_history_sync_undoes_no_edit_and_no_delete() {
    let (h, session) = linked().await;
    let first = synced(vec![conversation(
        PN,
        None,
        vec![
            past(PN, "m1", false, None, "quokka-one"),
            past(PN, "m2", false, None, "quokka-two"),
            saying(PN, "m3", wrapped(words("as history had it"), "edited")),
        ],
    )]);
    session.keep_history(&first, &zone()).await.unwrap();
    edit(&session, "m1", "second", 60).await;
    revoke(&session, "m2").await;
    edit(&session, "m3", "edited since", 60).await;
    let after = states(&h);

    session.keep_history(&first, &zone()).await.unwrap();

    assert_eq!(states(&h), after);
    assert_eq!(
        after,
        [
            "m1|edited|text|second",
            "m2|deleted|deleted|",
            "m3|edited|text|edited since",
        ]
    );
    for words in ["quokka-one", "quokka-two", "as history had it"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// Words quoted from a message leave with it, whenever the reply comes.
#[tokio::test]
async fn a_quote_leaves_with_what_it_quotes() {
    let (h, session) = linked().await;
    let quoting = |target: &str, quoted: &str| {
        let mut reply = reply(words(quoted), PN, None);
        let text = reply.extended_text_message.as_option_mut().unwrap();
        text.context_info.as_option_mut().unwrap().stanza_id = Some(target.into());
        reply
    };
    let send =
        async |id: &str, reply: wa::Message| keep(&session, info(PN, PN, id, "Pat"), reply).await;
    for id in ["m1", "m2", "m5", "m6"] {
        said(&session, id, "x").await;
    }
    send("r1", quoting("m1", "quokka-edited")).await;
    send("r2", quoting("m2", "quokka-deleted")).await;
    send("r5", quoting("m5", "stays")).await;
    // Another's edit of the id takes nothing.
    keep(
        &session,
        changing(PN, OTHER, EditAttribute::MessageEdit),
        edit_of("m5", "forged", 60),
    )
    .await;
    // Quoted before it arrived, then taken back before it arrived.
    send("r3", quoting("m3", "quokka-unseen")).await;

    edit(&session, "m1", "second", 60).await;
    revoke(&session, "m2").await;
    revoke(&session, "m3").await;
    edit(&session, "m4", "second", 60).await;
    // Replies that come after.
    for (id, target) in [("s1", "m1"), ("s2", "m2"), ("s4", "m4")] {
        send(id, quoting(target, "quokka-after")).await;
    }
    // The same ids of another author, and of another chat, quote what nobody took back.
    let other_authors = |id: &str, target: &str| {
        let mut reply = reply(words("stays"), OTHER, None);
        let text = reply.extended_text_message.as_option_mut().unwrap();
        text.context_info.as_option_mut().unwrap().stanza_id = Some(target.into());
        (id.to_owned(), reply)
    };
    let elsewhere = |id: &str, target: &str| {
        let mut reply = reply(words("stays"), PN, Some(GROUP));
        let text = reply.extended_text_message.as_option_mut().unwrap();
        text.context_info.as_option_mut().unwrap().stanza_id = Some(target.into());
        (id.to_owned(), reply)
    };
    for (id, quoted) in [
        other_authors("t1", "m1"),
        other_authors("t4", "m4"),
        elsewhere("u1", "m1"),
        elsewhere("u4", "m4"),
        elsewhere("u6", "m6"),
    ] {
        send(&id, quoted).await;
    }
    edit(&session, "m6", "second", 60).await;
    // A reply that does not say which message it quotes could never be emptied.
    let mut unnamed = reply(words("quokka-unnamed"), PN, None);
    let text = unnamed.extended_text_message.as_option_mut().unwrap();
    text.context_info.as_option_mut().unwrap().stanza_id = None;
    send("n1", unnamed).await;

    assert_eq!(
        h.text(
            "SELECT msg_id || coalesce(' ' || quote, '') FROM wa_lines WHERE text = 'yes'
                ORDER BY msg_id"
        ),
        [
            "n1", "r1", "r2", "r3", "r5 stays", "s1", "s2", "s4", "t1 stays", "t4 stays",
            "u1 stays", "u4 stays", "u6 stays",
        ]
    );
    for words in [
        "quokka-edited",
        "quokka-deleted",
        "quokka-unseen",
        "quokka-after",
        "quokka-unnamed",
    ] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// A reply that could not be read until it was sent again says what it quotes as any other.
#[tokio::test]
async fn a_resent_replys_quote_leaves_with_what_it_quotes() {
    let (h, session) = linked().await;
    said(&session, "m1", "first").await;
    undecryptable(&session, info(PN, PN, "r1", ""), DecryptFailMode::Show).await;
    let mut quoting = reply(words("quokka-quoted"), PN, None);
    let text = quoting.extended_text_message.as_option_mut().unwrap();
    text.context_info.as_option_mut().unwrap().stanza_id = Some("m1".into());
    keep(&session, info(PN, PN, "r1", "Pat"), quoting).await;
    assert!(h.on_disk("quokka-quoted"));

    edit(&session, "m1", "second", 60).await;

    assert!(!h.on_disk("quokka-quoted"));
}

/// What a reply under the number quoted from a line edited under the linked id leaves at the
/// pair.
#[tokio::test]
async fn a_quote_of_a_line_edited_under_the_other_address_leaves_at_the_pair() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "m1", "Pat"), words("first")).await;
    let by_id = changing(LID, LID, EditAttribute::MessageEdit);
    keep(&session, by_id, edit_of("m1", "second", 60)).await;
    let mut quoting = reply(words("quokka-quoted"), PN, None);
    let text = quoting.extended_text_message.as_option_mut().unwrap();
    text.context_info.as_option_mut().unwrap().stanza_id = Some("m1".into());
    keep(&session, info(PN, PN, "r1", "Pat"), quoting).await;
    assert!(h.on_disk("quokka-quoted"));

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert_eq!(
        h.text("SELECT msg_id FROM wa_lines WHERE quote IS NOT NULL"),
        Vec::<String>::new()
    );
    assert!(!h.on_disk("quokka-quoted"));
}

/// A delete made under a linked id before brain knew whose it is takes the words when the port
/// says.
#[tokio::test]
async fn a_pair_the_port_says_takes_what_was_deleted_under_the_other_address() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-words").await;
    let by_id = changing(LID, LID, EditAttribute::SenderRevoke);
    keep(&session, by_id, revoke_of("m1", None)).await;
    // Remembered, so the pair is asked for.
    assert_eq!(h.count("wa_pending_lids"), 1);
    assert!(h.on_disk("quokka-words"));

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert_eq!(states(&h), ["m1|deleted|deleted|"]);
    assert!(!h.on_disk("quokka-words"));
}

/// An edit or a delete under a linked id nobody has paired finds its line once the pair is
/// learned.
#[tokio::test]
async fn what_waits_under_a_linked_id_finds_its_line_once_the_pair_is_learned() {
    let (h, session) = linked().await;
    let by_id = |attribute| changing(LID, LID, attribute);
    // Waiting, then paired, then the originals.
    keep(
        &session,
        by_id(EditAttribute::MessageEdit),
        edit_of("m1", "edited one", 60),
    )
    .await;
    keep(
        &session,
        by_id(EditAttribute::SenderRevoke),
        revoke_of("m2", None),
    )
    .await;
    // The originals under the number first, then what waits meets them at the pair.
    said(&session, "m3", "quokka-three").await;
    said(&session, "m4", "quokka-four").await;
    keep(
        &session,
        by_id(EditAttribute::MessageEdit),
        edit_of("m3", "edited three", 60),
    )
    .await;
    keep(
        &session,
        by_id(EditAttribute::SenderRevoke),
        revoke_of("m4", None),
    )
    .await;
    assert_eq!(parked(&h), ["m1|edited one", "m3|edited three"]);

    let mut paired = info(PN, PN, "p", "Pat");
    paired.source.sender_alt = Some(jid(LID));
    keep(&session, paired, words("paired")).await;
    said(&session, "m1", "quokka-one").await;
    said(&session, "m2", "quokka-two").await;

    assert_eq!(
        states(&h),
        [
            "m1|edited|text|edited one",
            "m2|deleted|deleted|-",
            "m3|edited|text|edited three",
            "m4|deleted|deleted|",
            "p|live|text|paired",
        ]
    );
    assert_eq!(parked(&h), Vec::<String>::new());
    assert_eq!(h.count("wa_chats"), 1);
    for words in ["quokka-one", "quokka-two", "quokka-three", "quokka-four"] {
        assert!(!h.on_disk(words), "{words}");
    }
}

/// A linked id's chat that stayed beside its number's, with a note of its own, still has what
/// waits there for the line.
#[tokio::test]
async fn an_edit_waiting_in_a_chat_that_stayed_finds_its_line() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "old", "Pat"), words("old")).await;
    keep(
        &session,
        changing(LID, LID, EditAttribute::MessageEdit),
        edit_of("m1", "edited one", 60),
    )
    .await;
    said(&session, "new", "new").await;
    h.run(
        "INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT vault, 'Pat', jid_hash FROM wa_chats WHERE id = 1",
    );
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    said(&session, "m1", "quokka-one").await;

    assert_eq!(
        h.text("SELECT chat || text FROM wa_lines WHERE msg_id = 'm1'"),
        ["1edited one"]
    );
    assert!(!h.on_disk("quokka-one"));
    // A delete under the number takes the line still in the linked id's chat.
    revoke(&session, "old").await;
    assert_eq!(
        h.text("SELECT chat || state FROM wa_lines WHERE msg_id = 'old'"),
        ["1deleted"]
    );
}

/// A reply under the number that quotes the message `id` of theirs as `text`.
fn reply_to(id: &str, text: &str) -> wa::Message {
    let mut reply = reply(words(text), PN, None);
    let said = reply.extended_text_message.as_option_mut().unwrap();
    said.context_info.as_option_mut().unwrap().stanza_id = Some(id.into());
    reply
}

/// The linked id's chat stays beside the number's, and what is quoted of it later still leaves
/// with what was taken back there.
#[tokio::test]
async fn a_reply_quoting_a_line_deleted_in_a_stayed_chat_keeps_no_quote() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "old", "Pat"), words("old")).await;
    said(&session, "new", "new").await;
    h.run(
        "INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT vault, 'Pat', jid_hash FROM wa_chats WHERE id = 1",
    );
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    revoke(&session, "old").await;

    let late = reply_to("old", "quokka-quoted");
    keep(&session, info(PN, PN, "r1", "Pat"), late).await;

    assert_eq!(h.count("wa_chats"), 2);
    assert!(!h.on_disk("quokka-quoted"));
}

/// A quote kept before the pair, of a line edited in the chat that then stays, leaves at the
/// pair.
#[tokio::test]
async fn a_quote_of_a_line_in_a_stayed_chat_leaves_at_the_pair() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "old", "Pat"), words("first")).await;
    let by_id = changing(LID, LID, EditAttribute::MessageEdit);
    keep(&session, by_id, edit_of("old", "second", 60)).await;
    let quoting = reply_to("old", "quokka-quoted");
    keep(&session, info(PN, PN, "r1", "Pat"), quoting).await;
    h.run(
        "INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT vault, 'Pat', jid_hash FROM wa_chats WHERE id = 1",
    );
    assert!(h.on_disk("quokka-quoted"));

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert_eq!(h.count("wa_chats"), 2);
    assert!(!h.on_disk("quokka-quoted"));
}

/// A quote of a message whose edit still waits under the other address leaves at the pair.
#[tokio::test]
async fn a_quote_of_a_line_whose_edit_waits_leaves_at_the_pair() {
    let (h, session) = linked().await;
    let by_id = changing(LID, LID, EditAttribute::MessageEdit);
    keep(&session, by_id, edit_of("m1", "second", 60)).await;
    let quoting = reply_to("m1", "quokka-quoted");
    keep(&session, info(PN, PN, "r1", "Pat"), quoting).await;
    assert!(h.on_disk("quokka-quoted"));

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert!(!h.on_disk("quokka-quoted"));
}

#[tokio::test]
async fn parked_edits_expire_after_seven_days_and_go_with_a_hold() {
    let (h, session) = linked().await;
    let week = SignedDuration::from_hours(7 * 24);
    edit(&session, "m1", "quokka-old", 60).await;
    let set_aside: i64 = h
        .conn()
        .query_row("SELECT parked_at FROM wa_pending", [], |r| r.get(0))
        .unwrap();
    let seven_days_on = jiff::Timestamp::from_second(set_aside).unwrap() + week;

    h.store().wa_expire_pending(seven_days_on).unwrap();
    assert_eq!(parked(&h), ["m1|quokka-old"]);
    h.store()
        .wa_expire_pending(seven_days_on + SignedDuration::from_secs(1))
        .unwrap();
    assert_eq!(parked(&h), Vec::<String>::new());
    assert!(!h.on_disk("quokka-old"));

    // A chat the person holds, and a sender the company holds in a group of others.
    edit(&session, "m2", "quokka-chat", 60).await;
    keep(
        &session,
        changing(GROUP, OTHER, EditAttribute::MessageEdit),
        edit_of("g1", "quokka-sender", 60),
    )
    .await;
    keep(
        &session,
        changing(
            GROUP,
            "15550003333@s.whatsapp.net",
            EditAttribute::MessageEdit,
        ),
        edit_of("g2", "stays", 60),
    )
    .await;

    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.set("+15550002222", HeldBy::Crm, Delete::Now);

    assert_eq!(parked(&h), ["g2|stays"]);
    for words in ["quokka-chat", "quokka-sender"] {
        assert!(!h.on_disk(words), "{words}");
    }
    // And nothing is set aside for them after.
    edit(&session, "m3", "quokka-later", 60).await;
    keep(
        &session,
        changing(GROUP, OTHER, EditAttribute::MessageEdit),
        edit_of("g3", "quokka-later", 60),
    )
    .await;
    assert_eq!(parked(&h), ["g2|stays"]);
    assert!(!h.on_disk("quokka-later"));
}

fn media() -> Vec<(wa::Message, &'static str, &'static str)> {
    let mut all = Vec::new();
    let mut add = |kind, text, set: &dyn Fn(&mut wa::Message)| {
        let mut message = wa::Message::default();
        set(&mut message);
        all.push((message, kind, text));
    };
    let photo = |caption: Option<&str>| {
        let mut image = wa::message::ImageMessage::default();
        image.caption = caption.map(str::to_owned);
        image
    };
    add("photo", "[photo]", &|m| {
        m.image_message = Some(photo(None)).into()
    });
    add("photo", "[photo]", &|m| {
        m.image_message = Some(photo(Some(""))).into();
    });
    add("photo", "[photo: our dog]", &|m| {
        m.image_message = Some(photo(Some("our dog"))).into();
    });
    let video = |seconds, caption: Option<&str>| {
        let mut video = wa::message::VideoMessage::default();
        video.seconds = Some(seconds);
        video.caption = caption.map(str::to_owned);
        video
    };
    add("video", "[video, 0:31]", &|m| {
        m.video_message = Some(video(31, None)).into();
    });
    add("video", "[video, 61:05: the launch]", &|m| {
        m.video_message = Some(video(3665, Some("the launch"))).into();
    });
    add("video", "[video, 0:07]", &|m| {
        m.ptv_message = Some(video(7, None)).into();
    });
    let audio = |ptt| {
        let mut audio = wa::message::AudioMessage::default();
        audio.seconds = Some(23);
        audio.ptt = Some(ptt);
        audio
    };
    add("voice", "[voice, 0:23, not transcribed]", &|m| {
        m.audio_message = Some(audio(true)).into();
    });
    add("audio", "[audio, 0:23]", &|m| {
        m.audio_message = Some(audio(false)).into();
    });
    let document = |name: Option<&str>, size: Option<u64>, caption: Option<&str>| {
        let mut document = wa::message::DocumentMessage::default();
        document.file_name = name.map(str::to_owned);
        document.file_length = size;
        document.caption = caption.map(str::to_owned);
        document
    };
    add("document", "[document: plan.pdf, 240 KB]", &|m| {
        m.document_message = Some(document(Some("plan.pdf"), Some(245_760), None)).into();
    });
    add("document", "[document: a.txt, 1 KB] read this", &|m| {
        let one = document(Some("a.txt"), Some(300), Some("read this"));
        m.document_message = Some(one).into();
    });
    add("document", "[document: big.zip, 2.5 MB]", &|m| {
        m.document_message = Some(document(Some("big.zip"), Some(2_621_440), None)).into();
    });
    add("document", "[document: edge.bin, 1.0 MB]", &|m| {
        m.document_message = Some(document(Some("edge.bin"), Some(1_048_576), None)).into();
    });
    add("document", "[document: file]", &|m| {
        m.document_message = Some(document(None, None, None)).into();
    });
    add("sticker", "[sticker]", &|m| {
        m.sticker_message = Some(wa::message::StickerMessage::default()).into();
    });
    let location = |name: Option<&str>| {
        let mut location = wa::message::LocationMessage::default();
        location.name = name.map(str::to_owned);
        location
    };
    add("location", "[location: Old Town]", &|m| {
        m.location_message = Some(location(Some("Old Town"))).into();
    });
    add("location", "[location]", &|m| {
        m.location_message = Some(location(None)).into();
    });
    // Another's name inside a mark neither closes it nor says what brain would.
    add("document", "[document: a.pdf; 900.0 MB) (b, 1 KB]", &|m| {
        let one = document(Some("a.pdf, 900.0 MB] [b"), Some(300), None);
        m.document_message = Some(one).into();
    });
    add("location", "[location: Pier 4) (deleted; 2]", &|m| {
        m.location_message = Some(location(Some("Pier 4] [deleted, 2"))).into();
    });
    add("text", "a link https://example.org", &|m| {
        let mut text = wa::message::ExtendedTextMessage::default();
        text.text = Some("a link https://example.org".into());
        m.extended_text_message = Some(text).into();
    });
    all
}

#[tokio::test]
async fn media_is_a_reference_and_a_wrapped_message_is_what_it_wraps() {
    let (h, session) = linked().await;
    let mut cases = media();
    for how in [
        "ephemeral",
        "view once",
        "view once 2",
        "view once 3",
        "captioned",
        "sent",
    ] {
        cases.push((wrapped(words("inside"), how), "text", "inside"));
    }
    let mut sticker = wa::Message::default();
    sticker.sticker_message = Some(wa::message::StickerMessage::default()).into();
    cases.push((wrapped(sticker, "sticker"), "sticker", "[sticker]"));
    cases.push((
        wrapped(wrapped(words("twice"), "sent"), "ephemeral"),
        "text",
        "twice",
    ));

    for (n, (message, _, _)) in cases.iter().enumerate() {
        keep(
            &session,
            info(PN, PN, &format!("m{n:02}"), "Pat"),
            message.clone(),
        )
        .await;
    }
    // Nothing a person said or sent: no line.
    keep(
        &session,
        info(PN, PN, "none", "Pat"),
        wa::Message::default(),
    )
    .await;
    keep(&session, info(PN, PN, "empty", "Pat"), words("")).await;

    let expected: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(n, (_, kind, text))| format!("Pat|Pat|m{n:02}|{kind}|{text}"))
        .collect();
    assert_eq!(lines(&h), expected);
    assert_eq!(
        h.text("SELECT msg_id || '|' || voice FROM wa_lines WHERE voice <> 'none' OR media_ref IS NOT NULL"),
        ["m06|pending"]
    );
}

/// A voice note's way to its audio is sealed under the Session key, bound to its message, and
/// nothing else of the message goes with it.
#[tokio::test]
async fn a_voice_notes_way_to_its_audio_is_kept_sealed() {
    let (h, session) = linked().await;
    let mut context = wa::ContextInfo::default();
    context.quoted_message = Some(words("quokka-quoted")).into();
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    audio.seconds = Some(5);
    audio.media_key = Some(b"quokka-media-key-quokka-media-ke".to_vec());
    audio.direct_path = Some("/v/quokka-direct-path".into());
    audio.context_info = Some(context).into();
    let mut message = wa::Message::default();
    message.audio_message = Some(audio.clone()).into();

    keep(&session, info(PN, PN, "v1", "Pat"), message).await;

    let sealed: Vec<u8> = h
        .conn()
        .query_row("SELECT media_ref FROM wa_lines", [], |r| r.get(0))
        .unwrap();
    for secret in ["quokka-media-key", "quokka-direct-path"] {
        assert!(!h.on_disk(secret), "{secret}");
    }
    let (nonce, sealed) = sealed.split_first_chunk::<12>().unwrap();
    // The Session key of the fake Keychain, `Chain`.
    let opened = Aes256Gcm::new(&[0x11; 32].into())
        .decrypt(
            &(*nonce).into(),
            Payload {
                msg: sealed,
                aad: b"mediav1",
            },
        )
        .unwrap();
    // Four bytes of the empty name every sealed value carries come first.
    assert_eq!(opened[..4], [0; 4]);
    let kept = wa::message::AudioMessage::decode_from_slice(&opened[4..]).unwrap();
    audio.context_info = None.into();
    assert_eq!(kept, audio);
}

/// A reply carrying `quoted` as written by `participant`, in the chat `remote` names when it is
/// another one.
fn reply(quoted: wa::Message, participant: &str, remote: Option<&str>) -> wa::Message {
    let mut context = wa::ContextInfo::default();
    context.quoted_message = Some(quoted).into();
    context.stanza_id = Some("quoted".into());
    context.participant = Some(participant.to_owned()).filter(|p| !p.is_empty());
    context.remote_jid = remote.map(str::to_owned);
    let mut text = wa::message::ExtendedTextMessage::default();
    text.text = Some("yes".into());
    text.context_info = Some(context).into();
    let mut message = wa::Message::default();
    message.extended_text_message = Some(text).into();
    message
}

/// A line keeps how far ahead of UTC its zone was, so its note shows the time it was there.
#[tokio::test]
async fn a_line_keeps_the_offset_its_day_was_fixed_in() {
    let (h, session) = linked().await;

    keep(&session, info(PN, PN, "m1", ""), words("one")).await;

    assert_eq!(
        h.text("SELECT day || ' ' || utc_offset FROM wa_lines"),
        ["2026-12-05 7200"]
    );
}

fn quotes(h: &Home) -> Vec<String> {
    h.text("SELECT msg_id || '|' || coalesce(quote, 'none') FROM wa_lines ORDER BY msg_id")
}

#[tokio::test]
async fn a_reply_carries_the_first_eighty_characters_of_what_it_quotes() {
    let (h, session) = linked().await;
    let long = "é".repeat(100);
    let mut image = wa::message::ImageMessage::default();
    image.caption = Some("the map".into());
    let mut photo = wa::Message::default();
    photo.image_message = Some(image).into();

    for (id, quoted) in [
        ("r1", words(&long)),
        ("r2", photo),
        ("r3", wrapped(words("gone by tomorrow"), "ephemeral")),
        (
            "r4",
            protocol(wa::message::protocol_message::Type::MESSAGE_EDIT, "no"),
        ),
    ] {
        keep(&session, info(PN, PN, id, "Pat"), reply(quoted, PN, None)).await;
    }

    assert_eq!(
        quotes(&h),
        [
            format!("r1|{}", "é".repeat(80)),
            "r2|[photo: the map]".into(),
            "r3|gone by tomorrow".into(),
            "r4|none".into(),
        ]
    );
}

/// What a held chat or a company's person said is quoted nowhere.
#[tokio::test]
async fn a_quote_of_held_words_is_left_off() {
    let (h, session) = linked().await;
    h.set("+15550002222", HeldBy::Person, Delete::Now);
    h.set("+15550003333", HeldBy::Crm, Delete::Now);
    let company = "15550003333@s.whatsapp.net";
    let said = || words("quokka-held-words");

    for (id, chat, quoted) in [
        // A company's person, quoted in a group.
        ("q1", GROUP, reply(said(), company, None)),
        // A reply in private to what was said in a held chat.
        ("q2", PN, reply(said(), OTHER, Some(OTHER))),
        // A held chat quoted by one who is not named.
        ("q3", PN, reply(said(), "", Some(OTHER))),
        // A status: not a chat brain reads.
        ("q4", PN, reply(said(), PN, Some("status@broadcast"))),
        // Nothing that says where it is from, or who wrote it.
        ("q5", PN, reply(said(), PN, Some("@@"))),
        ("q7", GROUP, reply(said(), "@@", None)),
        // In a group, a quote that names no author could be anyone's.
        ("q8", GROUP, reply(said(), "", None)),
    ] {
        keep(&session, info(chat, PN, id, "Pat"), quoted).await;
    }
    // The person's own hold is of the chat: in a group their words stay.
    keep(
        &session,
        info(GROUP, PN, "q6", "Pat"),
        reply(words("in the group"), OTHER, None),
    )
    .await;

    assert_eq!(
        quotes(&h),
        [
            "q1|none",
            "q2|none",
            "q3|none",
            "q4|none",
            "q5|none",
            "q6|in the group",
            "q7|none",
            "q8|none"
        ]
    );
    assert!(!h.on_disk("quokka-held-words"));
}

/// A number's hold covers a message that shows the linked id with it for the first time, and
/// the linked id is held from then on.
#[tokio::test]
async fn a_hold_by_number_covers_the_linked_id_a_message_first_shows() {
    let (h, session) = linked().await;
    h.set("+15550001111", HeldBy::Person, Delete::Now);
    h.set("+15550002222", HeldBy::Crm, Delete::Now);

    let mut first = info(LID, LID, "m1", "Pat");
    first.source.sender_alt = Some(jid(PN));
    let mut sent = mine("999000222@lid", "m2");
    sent.source.recipient_alt = Some(jid(OTHER));
    let mut group = info(GROUP, "999000222@lid", "m3", "Bo");
    group.source.sender_alt = Some(jid(OTHER));
    for info in [first, sent, group] {
        assert_eq!(
            marks(&h, keep(&session, info, words("quokka-held"))).await,
            []
        );
    }
    // Later with the linked id alone.
    keep(&session, info(LID, LID, "m4", "Pat"), words("quokka-held")).await;

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
    assert_eq!(h.count("wa_pending_lids"), 0);
    assert!(!h.on_disk("quokka-held"));
    assert_eq!(h.held_by(LID), [("person".to_owned(), false)]);
    assert_eq!(h.held_by("999000222@lid"), [("crm".to_owned(), false)]);
}

/// What a company's hold deletes as a pair is learned leaves the files too, and what waits to
/// be read with it.
#[tokio::test]
async fn a_pair_learned_from_a_message_takes_what_the_linked_id_had() {
    let (h, session) = linked().await;
    keep(
        &session,
        info(LID, LID, "m1", "Pat"),
        words("quokka-early-words"),
    )
    .await;
    session
        .store_pending_inbound(LID, LID, "p1", b"waiting")
        .await
        .unwrap();
    h.run(&format!(
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'{}', 'crm')",
        hex(&hash(PN))
    ));
    // Another has the store open, as the daemon does, so no close empties the log.
    let daemon = h.store();
    daemon.wa_chats().unwrap();
    assert!(h.on_disk("quokka-early-words"));

    let mut with_number = info(LID, LID, "m2", "Pat");
    with_number.source.sender_alt = Some(jid(PN));
    keep(&session, with_number, words("later")).await;

    assert_eq!(h.count("wa_lines"), 0);
    assert!(!h.on_disk("quokka-early-words"));
    assert!(
        session
            .get_pending_inbound(LID, LID, "p1")
            .await
            .unwrap()
            .is_none()
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Until brain knows the number a line shows the linked id's short form, and is kept to be
/// looked up. Once a message carries the number, what was kept under the id is that number's.
#[tokio::test]
async fn a_linked_id_shows_its_short_form_until_its_number_is_learned() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "m1", ""), words("one")).await;
    keep(&session, info(GROUP, LID, "g1", ""), words("two")).await;
    assert_eq!(
        lines(&h),
        [
            "120363000000000001|999000111|g1|text|two",
            "999000111|999000111|m1|text|one",
        ]
    );
    let waits = session.pending_lids().await.unwrap();
    let waits: Vec<&str> = waits.iter().map(|(_, lid, _)| lid.as_str()).collect();
    assert_eq!(waits, ["999000111"]);

    let mut with_number = info(LID, LID, "m2", "");
    with_number.source.sender_alt = Some(jid(PN));
    keep(&session, with_number, words("three")).await;

    assert_eq!(
        lines(&h),
        [
            "120363000000000001|+15550001111|g1|text|two",
            "+15550001111|+15550001111|m1|text|one",
            "+15550001111|+15550001111|m2|text|three",
        ]
    );
    for id in ["g1", "m1", "m2"] {
        assert_eq!(sender_of(&h, id), hash(PN), "{id}");
    }
    assert_eq!(chat_of(&h, "m1"), hash(PN));
}

/// The number the link already knows names a linked id's line from the start.
#[tokio::test]
async fn a_linked_id_the_link_knows_is_its_number() {
    let (h, session) = linked().await;
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    keep(&session, info(LID, LID, "m1", ""), words("one")).await;

    assert_eq!(lines(&h), ["+15550001111|+15550001111|m1|text|one"]);
    assert_eq!(chat_of(&h, "m1"), hash(PN));
    assert_eq!(h.count("wa_pending_lids"), 0);
}

/// A number and a linked id are of two kinds though their digits are the same, and two
/// numbers on one message are not one person.
#[tokio::test]
async fn only_a_number_and_a_linked_id_make_a_person() {
    let (h, session) = linked().await;
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    let same_digits = "999000111@s.whatsapp.net";
    keep(
        &session,
        info(same_digits, same_digits, "m1", ""),
        words("one"),
    )
    .await;
    assert_eq!(chat_of(&h, "m1"), hash(same_digits));

    h.set("+15550002222", HeldBy::Person, Delete::Now);
    let holds = h.count("wa_holds");
    let mut two = info(PN, PN, "m2", "");
    two.source.sender_alt = Some(jid(OTHER));
    keep(&session, two, words("two")).await;
    assert_eq!(h.count("wa_holds"), holds);
}

/// What the link learns moves what brain kept, whichever of the port's calls learns it.
#[tokio::test]
async fn a_mapping_the_port_stores_renames_what_was_kept() {
    let (h, session) = linked().await;
    keep(&session, info(LID, LID, "m1", ""), words("one")).await;

    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();

    assert_eq!(lines(&h), ["+15550001111|+15550001111|m1|text|one"]);
}

/// A note to oneself, however the port addresses it, is the one chat of the own number.
#[tokio::test]
async fn the_own_chat_is_one_chat_by_either_address() {
    let (h, session) = linked().await;

    keep(&session, mine(OWN, "m1"), words("buy bread")).await;
    keep(&session, mine(OWN_LID, "m2"), words("and milk")).await;

    assert_eq!(h.count("wa_chats"), 1);
    assert_eq!(chat_of(&h, "m2"), hash(OWN));
    assert_eq!(h.count("wa_pending_lids"), 0);
}

#[tokio::test]
async fn a_line_that_cannot_be_read_is_replaced_by_the_resend_once() {
    let (h, session) = linked().await;

    undecryptable(&session, info(PN, PN, "m1", "Pat"), DecryptFailMode::Show).await;
    assert_eq!(
        lines(&h),
        ["Pat|Pat|m1|unreadable|[could not read this message]"]
    );
    let again = marks(
        &h,
        undecryptable(&session, info(PN, PN, "m1", "Pat"), DecryptFailMode::Show),
    )
    .await;
    assert_eq!(again, []);

    let changed = marks(
        &h,
        keep(&session, info(PN, PN, "m1", "Pat"), words("here it is")),
    )
    .await;
    assert_eq!(changed, [(1, date(2026, 12, 5))]);
    assert_eq!(lines(&h), ["Pat|Pat|m1|text|here it is"]);

    assert_eq!(
        marks(
            &h,
            keep(&session, info(PN, PN, "m1", "Pat"), words("other"))
        )
        .await,
        []
    );
    undecryptable(&session, info(PN, PN, "m1", "Pat"), DecryptFailMode::Show).await;
    assert_eq!(lines(&h), ["Pat|Pat|m1|text|here it is"]);
}

/// The resend takes the place of everything the unreadable line had.
#[tokio::test]
async fn a_resent_voice_reply_replaces_all_of_the_unreadable_line() {
    let (h, session) = linked().await;
    undecryptable(&session, info(PN, PN, "m1", ""), DecryptFailMode::Show).await;
    let mut context = wa::ContextInfo::default();
    context.quoted_message = Some(words("when?")).into();
    context.stanza_id = Some("quoted".into());
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    audio.context_info = Some(context).into();
    let mut message = wa::Message::default();
    message.audio_message = Some(audio).into();

    keep(&session, info(PN, PN, "m1", "Pat"), message).await;

    assert_eq!(
        h.text(
            "SELECT sender_name || '|' || kind || '|' || text || '|' || quote || '|' || voice
                 || '|' || (media_ref IS NOT NULL) || (quote_chat IS NOT NULL)
                 || (quote_author IS NOT NULL) FROM wa_lines"
        ),
        ["Pat|voice|[voice, 0:00, not transcribed]|when?|pending|111"]
    );
}

/// A reaction, an edit or the phone's own traffic that did not decrypt is no lost message.
#[tokio::test]
async fn what_is_no_message_to_read_leaves_no_unreadable_line() {
    let (h, session) = linked().await;
    let mut peer = info(OWN, OWN, "p", "");
    peer.category = MessageCategory::Peer;
    let mut edit = info(PN, PN, "e", "Pat");
    edit.edit = EditAttribute::MessageEdit;

    undecryptable(&session, info(PN, PN, "r", "Pat"), DecryptFailMode::Hide).await;
    undecryptable(&session, peer, DecryptFailMode::Show).await;
    undecryptable(&session, edit, DecryptFailMode::Show).await;

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// Messages the port hands on without its hook are kept from their event. The hook's own are not
/// kept twice.
#[tokio::test]
async fn a_message_no_hook_saw_is_kept_from_its_event() {
    use whatsapp_rust::types::events::{BatchOrigin, MessageBatch};
    let (h, session) = linked().await;
    let batch = |id: &str, committed| {
        let messages = [heard(info(PN, PN, id, "Pat"), words("recovered"))];
        Event::Messages(
            MessageBatch::builder()
                .messages(Arc::from(messages))
                .origin(BatchOrigin::Live)
                .hook_committed(committed)
                .build(),
        )
    };

    session
        .keep_event(&batch("m1", false), &zone())
        .await
        .unwrap();
    session
        .keep_event(&batch("m2", true), &zone())
        .await
        .unwrap();

    assert_eq!(lines(&h), ["Pat|Pat|m1|text|recovered"]);
}

#[tokio::test]
async fn a_saved_name_wins_and_renames_what_was_kept() {
    let (h, session) = linked().await;
    keep(&session, info(PN, PN, "m1", "Pat"), words("one")).await;
    keep(&session, info(GROUP, PN, "g1", "Pat"), words("two")).await;

    contact(&session, PN, "Patricia Quill", "Patricia").await;
    keep(&session, info(PN, PN, "m2", "Pat"), words("three")).await;
    contact(&session, OTHER, "", "Bo").await;
    keep(&session, mine(OTHER, "m3"), words("four")).await;

    assert_eq!(
        lines(&h),
        [
            "120363000000000001|Patricia Quill|g1|text|two",
            "Patricia Quill|Patricia Quill|m1|text|one",
            "Patricia Quill|Patricia Quill|m2|text|three",
            "Bo|Me|m3|text|four",
        ]
    );

    // A later name replaces it. One with no name changes nothing.
    contact(&session, PN, "Trish", "").await;
    contact(&session, PN, "", "").await;
    assert_eq!(chat_names(&h), ["120363000000000001", "Bo", "Trish"]);
}

/// The address book entry of a linked id is its number's, and neither a held person's nor the
/// own is kept.
#[tokio::test]
async fn no_saved_name_is_kept_of_a_held_person_or_of_oneself() {
    let (h, session) = linked().await;
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    contact(&session, PN, "quokka-held-name", "").await;
    contact(&session, OWN, "quokka-own-name", "").await;
    contact(&session, GROUP, "quokka-group-name", "").await;

    let mut action = wa::sync_action_value::ContactAction::default();
    action.full_name = Some("quokka-held-name".into());
    action.pn_jid = Some(PN.into());
    action.lid_jid = Some(LID.into());
    let by_lid = Event::ContactUpdate(
        ContactUpdate::builder()
            .jid(jid(LID))
            .timestamp(Timestamp::from_secs(seconds()).unwrap())
            .action(Box::new(action))
            .from_full_sync(true)
            .build(),
    );
    session.keep_event(&by_lid, &zone()).await.unwrap();

    assert_eq!(h.count("wa_contacts"), 0);
    assert_eq!(h.held_by(LID), [("person".to_owned(), false)]);
}

/// The person's yes to every delete that waits.
fn yes(h: &Home) {
    let store = h.store();
    let asked: Vec<Vec<u8>> = store
        .wa_deletes_asked()
        .unwrap()
        .into_iter()
        .map(|(_, address)| address)
        .collect();
    store.wa_answer_delete(&asked, true, at(200)).unwrap();
}

/// A message that says its sender is `chat` and also `other`.
async fn show_pair(session: &SessionStore, chat: &str, other: &str) {
    let mut shown = info(chat, chat, "pair", "");
    shown.source.sender_alt = Some(jid(other));
    keep(session, shown, words("later")).await;
}

/// Whatever address of a person a hold was asked of, what waits for its yes under the other is
/// gone after it: nothing follows the pair to where the delete does not look.
#[tokio::test]
async fn a_saved_name_is_not_moved_onto_a_held_number() {
    for (held, by, delete, shown) in [
        // The number held before brain knew the linked id is its.
        ("+15550001111", HeldBy::Person, Delete::Now, (LID, PN)),
        // The linked id's chat held, its delete waiting. The number has nothing to wait for.
        ("#1", HeldBy::Person, Delete::OnAYes, (PN, LID)),
        // A company's hold takes the person's lines in groups too.
        ("#1", HeldBy::Crm, Delete::OnAYes, (PN, LID)),
    ] {
        let case = format!("{held} {by:?}");
        let (h, session) = linked().await;
        contact(&session, LID, "quokka-saved", "").await;
        keep(&session, info(LID, LID, "m1", ""), words("quokka-words")).await;
        if by == HeldBy::Crm {
            keep(&session, info(GROUP, LID, "g1", ""), words("quokka-words")).await;
        }
        h.set(held, by, delete);

        show_pair(&session, shown.0, shown.1).await;
        yes(&h);

        assert_eq!(h.count("wa_contacts"), 0, "{case}");
        assert_eq!(h.count("wa_lines"), 0, "{case}");
        for words in ["quokka-saved", "quokka-words"] {
            assert!(!h.on_disk(words), "{case}: {words}");
        }
    }
}

/// A hold takes what it holds out of the replies that quote it, wherever they are and whichever
/// of the person's addresses they named.
#[tokio::test]
async fn a_hold_takes_the_quotes_of_what_it_holds() {
    let said = || words("quokka-quoted");

    // A company's person, quoted in a group before the hold. A person's hold of their own is of
    // the chat, and leaves what was quoted in a group.
    for (by, left) in [(HeldBy::Crm, "q|none"), (HeldBy::Person, "q|quokka-quoted")] {
        let (h, session) = linked().await;
        let quoted = reply(said(), OTHER, None);
        keep(&session, info(GROUP, PN, "q", ""), quoted).await;
        h.set("+15550002222", by, Delete::Now);
        assert_eq!(quotes(&h), [left], "{by:?}");
        assert_eq!(h.on_disk("quokka-quoted"), by == HeldBy::Person, "{by:?}");
    }

    // A held chat, quoted in private.
    let (h, session) = linked().await;
    keep(&session, info(GROUP, OTHER, "g", ""), words("one")).await;
    let quoted = reply(said(), OTHER, Some(GROUP));
    keep(&session, info(PN, PN, "q", ""), quoted).await;
    h.set("#1", HeldBy::Person, Delete::Now);
    assert_eq!(quotes(&h), ["q|none"]);
    assert!(!h.on_disk("quokka-quoted"));

    // The number held while the quote named a linked id brain did not know for its.
    for (by, chat, quoted) in [
        (HeldBy::Crm, GROUP, reply(said(), LID, None)),
        (HeldBy::Person, OTHER, reply(said(), LID, Some(LID))),
    ] {
        let (h, session) = linked().await;
        h.set("+15550001111", by, Delete::Now);
        keep(&session, info(chat, OTHER, "q", ""), quoted).await;
        assert_eq!(quotes(&h), ["q|quokka-quoted"], "{by:?}");

        show_pair(&session, LID, PN).await;

        // A person's hold reaches the other address by a pair someone else said, so it asks.
        if by == HeldBy::Person {
            assert_eq!(quotes(&h), ["q|quokka-quoted"]);
            yes(&h);
        }
        assert_eq!(quotes(&h), ["q|none"], "{by:?}");
        assert!(!h.on_disk("quokka-quoted"), "{by:?}");
    }
}

/// A quote follows its author and its chat to their number, so a hold asked of the number alone
/// finds it.
#[tokio::test]
async fn a_quote_follows_its_person_to_their_number() {
    for (by, chat, quoted) in [
        (HeldBy::Crm, GROUP, reply(words("quokka-quoted"), LID, None)),
        (
            HeldBy::Person,
            OTHER,
            reply(words("quokka-quoted"), LID, Some(LID)),
        ),
    ] {
        let (h, session) = linked().await;
        keep(&session, info(chat, OTHER, "q", ""), quoted).await;
        // Learned from a message, so the link keeps no mapping for the hold to spread by.
        show_pair(&session, LID, PN).await;

        h.set("+15550001111", by, Delete::Now);

        assert_eq!(quotes(&h), ["q|none"], "{by:?}");
        assert!(!h.on_disk("quokka-quoted"), "{by:?}");
    }
}

/// A quote naming a linked id whose number came with the same batch is the number's from the
/// start.
#[tokio::test]
async fn a_quote_naming_a_pair_just_said_is_the_numbers() {
    for (by, quoted) in [
        (HeldBy::Crm, reply(words("quokka-quoted"), LID, None)),
        (
            HeldBy::Person,
            reply(words("quokka-quoted"), OTHER, Some(LID)),
        ),
    ] {
        let (h, session) = linked().await;
        let mut shown = info(LID, LID, "pair", "");
        shown.source.sender_alt = Some(jid(PN));
        let batch = [
            heard(shown, words("hi")),
            heard(info(GROUP, OTHER, "q", ""), quoted),
        ];
        session.keep_messages(&batch, &zone()).await.unwrap();

        h.set("+15550001111", by, Delete::Now);

        assert_eq!(quotes(&h), ["q|none"], "{by:?}");
        assert!(!h.on_disk("quokka-quoted"), "{by:?}");
    }
}

/// While a delete waits, the quotes it will take stay where its yes looks for them.
#[tokio::test]
async fn a_quote_waiting_for_its_yes_is_not_moved() {
    for (by, chat, quoted) in [
        (HeldBy::Crm, GROUP, reply(words("quokka-quoted"), LID, None)),
        (
            HeldBy::Person,
            OTHER,
            reply(words("quokka-quoted"), LID, Some(LID)),
        ),
    ] {
        let (h, session) = linked().await;
        keep(&session, info(LID, LID, "m1", "Lu"), words("one")).await;
        keep(&session, info(chat, OTHER, "q", ""), quoted).await;
        h.set("Lu", by, Delete::OnAYes);

        show_pair(&session, PN, LID).await;
        assert!(quotes(&h).contains(&"q|quokka-quoted".to_owned()), "{by:?}");
        yes(&h);

        assert_eq!(quotes(&h), ["q|none"], "{by:?}");
        assert!(!h.on_disk("quokka-quoted"), "{by:?}");
    }
}

/// A chat of a linked id that has notes stays beside its number's. A message it has, brought
/// again, is still that one line.
#[tokio::test]
async fn a_replay_lands_on_the_line_a_linked_ids_chat_keeps() {
    for stored in [true, false] {
        let (h, session) = linked().await;
        undecryptable(&session, info(LID, LID, "m0", ""), DecryptFailMode::Show).await;
        keep(&session, info(LID, LID, "m1", ""), words("one")).await;
        keep(&session, info(PN, PN, "m2", ""), words("two")).await;
        h.run(
            "INSERT INTO wa_folders(vault, dir, jid_hash)
             SELECT vault, 'notes', jid_hash FROM wa_chats WHERE id = 1",
        );
        if stored {
            session
                .put_lid_mapping(&mapping("999000111", "15550001111"))
                .await
                .unwrap();
        }
        // By number, saying the linked id itself when the link has not stored the pair.
        let again = |id| {
            let mut again = info(PN, PN, id, "");
            again.source.sender_alt = (!stored).then(|| jid(LID));
            again
        };

        keep(&session, again("m1"), words("one")).await;
        let resent = marks(&h, keep(&session, again("m0"), words("zero"))).await;

        assert_eq!(resent, [(1, date(2026, 12, 5))], "stored: {stored}");
        // Another message, and the person's own under an id of theirs, are not those lines.
        keep(&session, again("m3"), words("three")).await;
        let mut own = mine(PN, "m1");
        own.source.recipient_alt = (!stored).then(|| jid(LID));
        keep(&session, own, words("mine")).await;
        assert_eq!(
            h.text("SELECT chat || msg_id || text FROM wa_lines ORDER BY msg_id, chat"),
            ["1m0zero", "1m1one", "2m1mine", "2m2two", "2m3three"],
            "stored: {stored}"
        );
    }
}

/// A message of a history chunk, as `participant` or the chat's other side wrote it.
fn past(
    chat: &str,
    id: &str,
    from_me: bool,
    participant: Option<&str>,
    text: &str,
) -> wa::HistorySyncMsg {
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(chat.into());
    key.from_me = Some(from_me);
    key.id = Some(id.into());
    key.participant = participant.map(str::to_owned);
    let mut info = wa::WebMessageInfo::default();
    info.key = Some(key).into();
    info.message = Some(words(text)).into();
    info.message_timestamp = Some(seconds() as u64);
    let mut message = wa::HistorySyncMsg::default();
    message.message = Some(info).into();
    message
}

fn conversation(
    id: &str,
    name: Option<&str>,
    messages: Vec<wa::HistorySyncMsg>,
) -> wa::Conversation {
    let mut chat = wa::Conversation::default();
    chat.id = id.into();
    chat.name = name.map(str::to_owned);
    chat.messages = messages;
    chat
}

pub(crate) fn zipped(sync: &wa::HistorySync) -> Vec<u8> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
    zlib.write_all(&sync.encode_to_vec()).unwrap();
    zlib.finish().unwrap()
}

fn chunk() -> Vec<u8> {
    let mut sync = wa::HistorySync::default();
    sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
    let mut stub = past(PN, "stub", false, None, "x");
    stub.message.as_option_mut().unwrap().message = None.into();
    let mut by_name = past(GROUP, "g2", false, Some(OTHER), "named by the message");
    by_name.message.as_option_mut().unwrap().push_name = Some("Own Name".into());
    // As some chunks say it: beside the key, not in it.
    let mut beside = past(GROUP, "g3", false, None, "participant beside the key");
    beside.message.as_option_mut().unwrap().participant = Some(OTHER.into());
    let mut linked_chat = conversation(
        "999000333@lid",
        None,
        vec![past("999000333@lid", "l1", false, None, "by linked id")],
    );
    linked_chat.pn_jid = Some("15550003333@s.whatsapp.net".into());
    let pushed_by = linked_chat.messages[0].message.as_option_mut().unwrap();
    pushed_by.push_name = Some("Lu Pushed".into());
    sync.conversations = vec![
        conversation(
            PN,
            Some("Ana Saved"),
            vec![
                past(PN, "m1", false, None, "from them"),
                past(PN, "m2", true, None, "from me"),
                stub,
            ],
        ),
        conversation(
            GROUP,
            Some("Club"),
            vec![
                past(GROUP, "g1", false, Some("999000444@lid"), "in the group"),
                by_name,
                beside,
            ],
        ),
        conversation(
            "status@broadcast",
            None,
            vec![past("status@broadcast", "s", false, Some(PN), "a status")],
        ),
        linked_chat,
    ];
    let mut linked_too = conversation(
        "15550005555@s.whatsapp.net",
        None,
        vec![
            past("15550005555@s.whatsapp.net", "o1", true, None, "from me"),
            past("15550005555@s.whatsapp.net", "", false, None, "no id"),
        ],
    );
    linked_too.lid_jid = Some("999000555@lid".into());
    linked_too.messages[0]
        .message
        .as_option_mut()
        .unwrap()
        .push_name = Some("Own Push".into());
    sync.conversations.push(linked_too);
    sync.conversations.push(conversation(
        "120363000000000009@g.us",
        None,
        vec![past("120363000000000009@g.us", "o2", true, None, "mine")],
    ));
    let mut pushed = wa::Pushname::default();
    pushed.id = Some(OTHER.into());
    pushed.pushname = Some("Bo Pushed".into());
    sync.pushnames = vec![pushed];
    let mut pair = wa::PhoneNumberToLIDMapping::default();
    pair.pn_jid = Some("15550004444@s.whatsapp.net".into());
    pair.lid_jid = Some("999000444@lid".into());
    sync.phone_number_to_lid_mappings = vec![pair];
    zipped(&sync)
}

#[tokio::test]
async fn history_becomes_lines_and_a_replay_changes_nothing() {
    let (h, session) = linked().await;
    let chunk = chunk();
    // Kept under a linked id before the history says whose it is.
    let by_id = "999000555@lid";
    keep(&session, info(by_id, by_id, "o3", ""), words("earlier")).await;

    let changed = marks(&h, async {
        session.keep_history(&chunk, &zone()).await.unwrap();
    })
    .await;

    assert_eq!(chat_of(&h, "o3"), hash("15550005555@s.whatsapp.net"));
    h.run("DELETE FROM wa_lines WHERE msg_id = 'o3'");

    let expected = [
        "Club|+15550004444|g1|text|in the group",
        "Club|Own Name|g2|text|named by the message",
        "Club|Bo Pushed|g3|text|participant beside the key",
        "Lu Pushed|Lu Pushed|l1|text|by linked id",
        "Ana Saved|Ana Saved|m1|text|from them",
        "Ana Saved|Me|m2|text|from me",
        "+15550005555|Me|o1|text|from me",
        "120363000000000009|Me|o2|text|mine",
    ];
    assert_eq!(lines(&h), expected);
    assert_eq!(sender_of(&h, "g1"), hash("15550004444@s.whatsapp.net"));
    assert_eq!(chat_of(&h, "l1"), hash("15550003333@s.whatsapp.net"));
    assert_eq!(sender_of(&h, "m2"), hash(OWN));
    assert_eq!(h.text("SELECT DISTINCT day FROM wa_lines"), ["2026-12-05"]);
    assert_eq!(h.count("wa_chats"), 5);
    // One key a day of a chat, however many of its lines changed.
    assert_eq!(changed.len(), 5);

    let rows = || {
        [
            "SELECT quote(chat) || quote(msg_id) || quote(sender_name) || quote(at) || quote(text)
             FROM wa_lines ORDER BY msg_id",
            "SELECT quote(id) || quote(jid_hash) || quote(name) FROM wa_chats
             ORDER BY id",
            "SELECT quote(jid_hash) || quote(name) FROM wa_contacts ORDER BY jid_hash",
            "SELECT quote(lid) || quote(first_seen) || quote(tries) FROM wa_pending_lids
             ORDER BY lid",
        ]
        .map(|sql| h.text(sql))
    };
    let before = rows();
    assert_eq!(
        marks(&h, async {
            session.keep_history(&chunk, &zone()).await.unwrap();
        })
        .await,
        []
    );
    assert_eq!(rows(), before);
}

/// A linked id waiting for its number is somebody's address: the row that waits keeps it sealed,
/// under the hash a hold is matched on.
#[tokio::test]
async fn a_waiting_linked_id_is_not_kept_as_itself() {
    let (h, session) = linked().await;

    keep(&session, info(LID, LID, "m1", ""), words("one")).await;

    assert_eq!(h.count("wa_pending_lids"), 1);
    assert_eq!(
        h.count("wa_pending_lids WHERE instr(CAST(lid AS BLOB), CAST('999000111' AS BLOB))"),
        0
    );
}

#[tokio::test]
async fn history_of_a_held_chat_leaves_nothing_of_it() {
    let (h, session) = linked().await;
    // By number: the chunk says the linked id of the group's first sender is this one's.
    h.set("+15550004444", HeldBy::Crm, Delete::Now);
    h.set("+15550001111", HeldBy::Person, Delete::Now);

    session.keep_history(&chunk(), &zone()).await.unwrap();

    assert_eq!(
        lines(&h),
        [
            "Club|Own Name|g2|text|named by the message",
            "Club|Bo Pushed|g3|text|participant beside the key",
            "Lu Pushed|Lu Pushed|l1|text|by linked id",
            "+15550005555|Me|o1|text|from me",
            "120363000000000009|Me|o2|text|mine",
        ]
    );
    for words in ["from them", "in the group", "Ana Saved"] {
        assert!(!h.on_disk(words), "{words}");
    }
    assert_eq!(h.count("wa_contacts"), 0);
}

/// The phone's name for a chat does not take the place of the address book's.
#[tokio::test]
async fn history_does_not_replace_a_saved_name() {
    let (h, session) = linked().await;
    contact(&session, PN, "Trish", "").await;

    session.keep_history(&chunk(), &zone()).await.unwrap();

    assert_eq!(h.text("SELECT name FROM wa_contacts"), ["Trish"]);
    assert_eq!(
        h.text("SELECT sender_name FROM wa_lines WHERE msg_id = 'm1'"),
        ["Trish"]
    );
}

/// A chunk is inflated no further than the port's own limit, however little of it was sent.
#[tokio::test]
async fn a_history_chunk_that_inflates_past_the_ports_limit_is_an_error() {
    let (_h, session) = linked().await;
    // A `HistorySync` that reads: one field it does not know, of 65 MiB (the varint) of zeros.
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::fast());
    zlib.write_all(&[0xa2, 0x06, 0x80, 0x80, 0xc0, 0x20])
        .unwrap();
    zlib.write_all(&vec![0; 65 << 20]).unwrap();

    let kept = session.keep_history(&zlib.finish().unwrap(), &zone()).await;

    assert!(kept.is_err(), "{kept:?}");
}

/// A chunk that cannot be read is an error, so no receipt says it was stored.
#[tokio::test]
async fn a_history_chunk_that_does_not_read_is_an_error() {
    let (_h, session) = linked().await;
    assert!(session.keep_history(b"not zlib", &zone()).await.is_err());
}

/// A limit: the port skips a conversation it cannot decode, so the chunk is kept without it and
/// nothing says so.
#[tokio::test]
async fn a_conversation_that_does_not_decode_is_skipped_without_a_word() {
    let (h, session) = linked().await;
    let mut sync = wa::HistorySync::default();
    sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
    sync.conversations = vec![conversation(
        PN,
        None,
        vec![past(PN, "m1", false, None, "the one that reads")],
    )];
    // A conversation of two bytes, whose id claims 127 more than there are.
    let mut chunk = vec![0x12, 0x02, 0x0a, 0x7f];
    chunk.extend(sync.encode_to_vec());
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
    zlib.write_all(&chunk).unwrap();

    let kept = session.keep_history(&zlib.finish().unwrap(), &zone()).await;

    kept.unwrap();
    assert_eq!(states(&h), ["m1|live|text|the one that reads"]);
    assert_eq!(h.store().wa_unreadable().unwrap(), 0);
}

/// A limit: the address book's names are kept as they are, for people there is no chat with too.
#[tokio::test]
async fn a_saved_name_is_kept_in_plain_text_with_no_chat() {
    let (h, session) = linked().await;

    contact(&session, PN, "quokka-saved-name", "").await;

    assert!(h.on_disk("quokka-saved-name"));
    assert_eq!(h.count("wa_chats"), 0);
}

// Calls.

/// The `<call>` wrapper of a stanza `from` sends, which gives the name Pat.
fn stanza(from: &str) -> NodeBuilder {
    NodeBuilder::new("call")
        .attr("from", jid(from))
        .attr("id", "STANZA")
        .attr("t", seconds().to_string())
        .attr("notify", "Pat")
}

/// `stanza` doing `action`, as the port reads it and tells of it.
fn doing(stanza: NodeBuilder, action: Node) -> Event {
    let node = stanza.children([action]).build();
    let call = parse_call_stanza(&node.as_node_ref()).unwrap().unwrap();
    Event::IncomingCall(Box::new(call))
}

fn call(from: &str, action: Node) -> Event {
    doing(stanza(from), action)
}

/// The action `tag` on the call `id` that `creator` started.
fn action(tag: &'static str, id: &str, creator: &str) -> NodeBuilder {
    NodeBuilder::new(tag)
        .attr("call-id", id.to_owned())
        .attr("call-creator", jid(creator))
}

fn offer(id: &str, creator: &str) -> Node {
    action("offer", id, creator).build()
}

fn video_offer(id: &str, creator: &str) -> Node {
    let video = NodeBuilder::new("video").build();
    action("offer", id, creator).children([video]).build()
}

/// A hang-up that says the call lasted `seconds`.
fn ended(id: &str, creator: &str, seconds: &str) -> Node {
    action("terminate", id, creator)
        .attr("duration", seconds.to_owned())
        .build()
}

/// What an offer says of a call among several people.
fn group_info() -> NodeBuilder {
    NodeBuilder::new("group_info")
        .attr("media", "audio")
        .attr("transaction-id", "1")
        .attr("connected-limit", "32")
}

/// An offer of a call among several people, in the group `group` when it names one.
fn several(id: &str, creator: &str, group: Option<&str>) -> Node {
    let mut info = group_info();
    if let Some(group) = group {
        info = info.attr("group-jid", jid(group));
    }
    action("offer", id, creator)
        .children([info.build()])
        .build()
}

/// An offer of a call in `GROUP` that lists `user` as one of those in it.
fn listing(creator: &str, user: Node) -> Node {
    let info = group_info().attr("group-jid", jid(GROUP)).children([user]);
    action("offer", "c1", creator)
        .children([info.build()])
        .build()
}

/// One of those a group's call lists.
fn user(address: &str) -> NodeBuilder {
    NodeBuilder::new("user").attr("jid", jid(address))
}

async fn ring(session: &SessionStore, event: Event) {
    session.keep_event(&event, &zone()).await.unwrap();
}

/// Each line as its id and its words.
fn words_of(h: &Home) -> Vec<String> {
    h.text("SELECT msg_id || '|' || text FROM wa_lines ORDER BY msg_id")
}

#[tokio::test]
async fn an_incoming_call_is_a_line_of_the_callers_chat() {
    let (h, session) = linked().await;

    let device = "15550001111:2@s.whatsapp.net";
    let changed = marks(&h, ring(&session, call(PN, offer("c1", device)))).await;
    ring(&session, call(PN, video_offer("c2", PN))).await;

    assert_eq!(changed, [(1, date(2026, 12, 5))]);
    assert_eq!(
        lines(&h),
        ["Pat|Pat|c1|call: voice|", "Pat|Pat|c2|call: video|"]
    );
    assert_eq!(sender_of(&h, "c1"), hash(PN));
    assert_eq!(chat_of(&h, "c1"), hash(PN));
    assert_eq!(
        h.count("wa_lines WHERE voice = 'none' AND media_ref IS NULL AND state = 'live'"),
        2
    );
}

/// A length is the one thing said of a call after its offer. Brought again, or said otherwise,
/// it changes nothing, and neither does the offer brought again.
#[tokio::test]
async fn incoming_call_is_a_log_line_with_duration_when_known() {
    let (h, session) = linked().await;
    ring(&session, call(PN, offer("c1", PN))).await;
    ring(&session, call(PN, video_offer("c2", PN))).await;

    let changed = marks(&h, ring(&session, call(PN, ended("c1", PN, "754")))).await;
    ring(&session, call(PN, ended("c2", PN, "9"))).await;

    assert_eq!(changed, [(1, date(2026, 12, 5))]);
    let said = [
        "Pat|Pat|c1|call: voice|12:34",
        "Pat|Pat|c2|call: video|0:09",
    ];
    assert_eq!(lines(&h), said);
    for again in [
        ended("c1", PN, "754"),
        ended("c1", PN, "60"),
        offer("c1", PN),
        video_offer("c1", PN),
    ] {
        assert_eq!(marks(&h, ring(&session, call(PN, again))).await, []);
    }
    assert_eq!(lines(&h), said);
}

/// With call control off no event says a call was missed, so a line says only that one came.
#[tokio::test]
async fn a_call_nobody_answered_is_a_line_that_does_not_say_missed() {
    let (h, session) = linked().await;
    ring(&session, call(PN, offer("c1", PN))).await;

    let timeout = action("terminate", "c1", PN)
        .attr("reason", "timeout")
        .build();
    assert_eq!(marks(&h, ring(&session, call(PN, timeout))).await, []);

    assert_eq!(lines(&h), ["Pat|Pat|c1|call: voice|"]);
}

/// Of all a call says, only an offer is a line: not what a call does later, nor the notice of
/// one, which names no group.
#[tokio::test]
async fn only_an_offer_makes_a_call_line() {
    let (h, session) = linked().await;

    let notice = action("offer_notice", "c1", PN)
        .attr("media", "video")
        .build();
    for said in [
        action("preaccept", "c1", PN).build(),
        action("accept", "c1", PN).build(),
        action("reject", "c1", PN).build(),
        action("terminate", "c1", PN).build(),
        action("transport", "c1", PN).build(),
        action("relaylatency", "c1", PN).build(),
        ended("c1", PN, "60"),
        notice,
    ] {
        assert_eq!(marks(&h, ring(&session, call(PN, said))).await, []);
    }

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// An offer replayed from the offline queue reaches brain only as this, which says neither voice
/// nor video, nor whether it was a group's, nor that the person did not answer on their phone.
#[tokio::test]
async fn a_call_offered_while_brain_was_away_is_no_line() {
    let (h, session) = linked().await;

    let missed = Event::MissedCall(MissedCall::new(
        jid(PN),
        "c1".into(),
        Timestamp::from_secs(seconds()).unwrap(),
        MissedReason::Offline,
    ));
    assert_eq!(marks(&h, ring(&session, missed)).await, []);

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

#[tokio::test]
async fn a_call_with_no_time_is_no_line() {
    let (h, session) = linked().await;
    let action = CallAction::Offer {
        call_id: "c1".into(),
        call_creator: jid(PN),
        caller_pn: None,
        caller_country_code: None,
        device_class: None,
        joinable: false,
        is_video: false,
        audio: Vec::new(),
        group_jid: None,
    };
    let untimed = IncomingCall::builder()
        .from(jid(PN))
        .stanza_id("STANZA".into())
        .offline(false)
        .action(action)
        .build();

    let event = Event::IncomingCall(Box::new(untimed));
    assert_eq!(marks(&h, ring(&session, event)).await, []);

    assert_eq!(h.count("wa_lines"), 0);
}

#[tokio::test]
async fn a_group_call_is_a_line_of_its_group() {
    let (h, session) = linked().await;

    let named = action("offer", "c1", OTHER)
        .attr("group-jid", jid(GROUP))
        .build();
    ring(&session, call(OTHER, named)).await;
    ring(&session, call(OTHER, several("c2", OTHER, Some(GROUP)))).await;

    assert_eq!(
        lines(&h),
        [
            "120363000000000001|Pat|c1|call: voice|",
            "120363000000000001|Pat|c2|call: voice|",
        ]
    );
    for id in ["c1", "c2"] {
        assert_eq!(chat_of(&h, id), hash(GROUP));
        assert_eq!(sender_of(&h, id), hash(OTHER));
    }
    assert_eq!(h.count("wa_chats WHERE is_group = 1"), 1);
}

/// No group's hold could be asked of it, and it is nobody's own chat.
#[tokio::test]
async fn a_group_call_that_names_no_group_chat_is_no_line() {
    let (h, session) = linked().await;

    let notice = action("offer_notice", "c1", OTHER)
        .attr("media", "audio")
        .attr("type", "group")
        .build();
    for said in [several("c2", OTHER, None), notice] {
        assert_eq!(marks(&h, ring(&session, call(OTHER, said))).await, []);
    }

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

#[tokio::test]
async fn my_own_call_is_no_line() {
    let (h, session) = linked().await;

    let group = action("offer", "c3", OWN)
        .attr("group-jid", jid(GROUP))
        .build();
    for (from, said) in [
        (PN, offer("c1", "15550009999:4@s.whatsapp.net")),
        (PN, offer("c2", OWN_LID)),
        (OWN, group),
    ] {
        assert_eq!(marks(&h, ring(&session, call(from, said))).await, []);
    }

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// The port learns the number an offer says before it tells of the call, and not where it must
/// not (`src/handlers/call.rs:1468-1498`), so brain takes none from the offer itself.
#[tokio::test]
async fn a_call_takes_no_number_from_the_offer_itself() {
    let (h, session) = linked().await;
    let said = action("offer", "c1", LID).attr("caller_pn", jid(PN));

    ring(&session, call(LID, said.build())).await;

    assert_eq!(chat_of(&h, "c1"), hash(LID));
    assert_eq!(sender_of(&h, "c1"), hash(LID));
}

#[tokio::test]
async fn any_hold_of_anyone_a_call_names_keeps_it_out() {
    let (h, session) = linked().await;
    let in_group = |id, creator| call(creator, several(id, creator, Some(GROUP)));

    h.set("+15550001111", HeldBy::Person, Delete::Now);
    assert_eq!(
        marks(&h, ring(&session, call(PN, offer("c1", PN)))).await,
        []
    );
    // Held by the person themselves, the caller is kept out of a group's call too.
    assert_eq!(marks(&h, ring(&session, in_group("c2", PN))).await, []);
    // And so is one the company holds.
    h.set("+15550002222", HeldBy::Crm, Delete::Now);
    assert_eq!(marks(&h, ring(&session, in_group("c3", OTHER))).await, []);
    assert_eq!(
        marks(&h, ring(&session, call(OTHER, offer("c4", OTHER)))).await,
        []
    );
    // Nor from the other address of a held chat, once the store knows whose it is.
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    assert_eq!(
        marks(&h, ring(&session, call(LID, offer("c5", LID)))).await,
        []
    );

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// The one who rings the account into a call need not be the one who started it.
#[tokio::test]
async fn a_call_rung_by_a_held_person_into_anothers_call_is_no_line() {
    let (h, session) = linked().await;
    h.set("+15550002222", HeldBy::Crm, Delete::Now);

    let rung = stanza(OTHER).attr("participant", jid(OTHER));
    let offered = action("offer", "c1", PN)
        .attr("group-jid", jid(GROUP))
        .build();
    assert_eq!(marks(&h, ring(&session, doing(rung, offered))).await, []);

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// Every place an offer names someone, each with nobody else there held.
#[tokio::test]
async fn a_call_that_names_a_held_address_anywhere_is_no_line() {
    let in_group = |creator| {
        action("offer", "c1", creator)
            .attr("group-jid", jid(GROUP))
            .build()
    };
    let device = NodeBuilder::new("device")
        .attr("jid", jid("15550002222:7@s.whatsapp.net"))
        .build();
    let said = action("offer", "c1", LID)
        .attr("caller_pn", jid(OTHER))
        .build();
    let numbered = user(LID).attr("user_pn", jid(OTHER)).build();
    let places = [
        ("from", call(OTHER, in_group(PN))),
        (
            "participant",
            doing(stanza(PN).attr("participant", jid(OTHER)), in_group(PN)),
        ),
        (
            "recipient",
            doing(stanza(PN).attr("recipient", jid(OTHER)), in_group(PN)),
        ),
        ("call-creator", call(PN, in_group(OTHER))),
        ("caller_pn", call(LID, said)),
        ("a listed jid", call(PN, listing(PN, user(OTHER).build()))),
        ("a listed number", call(PN, listing(PN, numbered))),
        (
            "a listed device",
            call(PN, listing(PN, user(LID).children([device]).build())),
        ),
    ];
    for (place, event) in places {
        let (h, session) = linked().await;
        h.set("+15550002222", HeldBy::Person, Delete::Now);

        assert_eq!(marks(&h, ring(&session, event)).await, [], "{place}");

        let kept = (h.count("wa_lines"), h.count("wa_chats"));
        assert_eq!(kept, (0, 0), "{place}");
    }
}

/// The account is in every call it is offered, so a hold on the chat with oneself is of no call.
#[tokio::test]
async fn my_own_address_in_an_offer_holds_no_call() {
    let (h, session) = linked().await;
    // The hold covers the account's linked id too.
    session
        .put_lid_mapping(&mapping("999000999", "15550009999"))
        .await
        .unwrap();
    h.set("+15550009999", HeldBy::Person, Delete::Now);

    let mine = user(OWN_LID).attr("user_pn", jid(OWN)).build();
    let rung = stanza(PN).attr("recipient", jid(OWN_LID));
    let changed = marks(&h, ring(&session, doing(rung, listing(PN, mine)))).await;

    assert_eq!(changed.len(), 1);
}

/// The name on a stanza is its sender's, so it names a caller only when they sent it.
#[tokio::test]
async fn a_call_takes_its_name_only_from_the_callers_own_stanza() {
    let (h, session) = linked().await;
    let in_group = |id| {
        action("offer", id, PN)
            .attr("group-jid", jid(GROUP))
            .build()
    };

    ring(&session, call(OTHER, offer("c1", PN))).await;
    ring(&session, call(OTHER, in_group("c2"))).await;
    let rung = stanza(PN).attr("participant", jid(OTHER));
    ring(&session, doing(rung, in_group("c3"))).await;
    assert_eq!(
        h.text("SELECT sender_name FROM wa_lines ORDER BY msg_id"),
        ["+15550001111", "+15550001111", "+15550001111"]
    );
    assert_eq!(h.count("wa_chats WHERE name = 'Pat'"), 0);

    let rung = stanza(OTHER).attr("participant", jid("15550001111:2@s.whatsapp.net"));
    ring(&session, doing(rung, in_group("c4"))).await;
    assert_eq!(
        h.text("SELECT sender_name FROM wa_lines WHERE msg_id = 'c4'"),
        ["Pat"]
    );
}

/// A hold stores nothing new, while what brain had waits for the person's yes.
#[tokio::test]
async fn a_call_a_hold_waits_on_is_given_no_length() {
    let (h, session) = linked().await;
    ring(&session, call(PN, offer("c1", PN))).await;
    ring(&session, call(OTHER, several("c2", OTHER, Some(GROUP)))).await;
    let second = "120363000000000002@g.us";
    ring(&session, call(LID, several("c3", LID, Some(second)))).await;

    h.set("+15550001111", HeldBy::Person, Delete::OnAYes);
    h.set("+15550002222", HeldBy::Crm, Delete::OnAYes);
    h.set("120363000000000002", HeldBy::Person, Delete::OnAYes);
    for (from, id) in [(PN, "c1"), (OTHER, "c2"), (LID, "c3")] {
        assert_eq!(
            marks(&h, ring(&session, call(from, ended(id, from, "60")))).await,
            []
        );
    }

    assert_eq!(words_of(&h), ["c1|", "c2|", "c3|"]);
}

/// Only the line of the call that ended is given its length: not a line of the same id another
/// started, and not a message that has the id.
#[tokio::test]
async fn a_length_reaches_only_the_call_it_ends() {
    let (h, session) = linked().await;
    ring(&session, call(PN, offer("c1", PN))).await;
    keep(&session, info(PN, PN, "m1", "Pat"), words("gone")).await;
    keep(
        &session,
        changing(PN, PN, EditAttribute::SenderRevoke),
        carrying(changes(wa::message::protocol_message::Type::REVOKE, "m1")),
    )
    .await;

    for said in [
        ended("c1", OTHER, "60"),
        ended("c9", PN, "60"),
        ended("m1", PN, "60"),
    ] {
        assert_eq!(marks(&h, ring(&session, call(PN, said))).await, []);
    }

    assert_eq!(words_of(&h), ["c1|", "m1|"]);
}

/// A length said under the caller's linked id reaches the line kept under their number.
#[tokio::test]
async fn a_length_said_under_the_callers_other_address_reaches_the_line() {
    let (h, session) = linked().await;
    session
        .put_lid_mapping(&mapping("999000111", "15550001111"))
        .await
        .unwrap();
    ring(&session, call(PN, offer("c1", PN))).await;

    ring(&session, call(LID, ended("c1", LID, "60"))).await;

    assert_eq!(words_of(&h), ["c1|1:00"]);
}

/// Records that whoever goes by `name` said no to being recorded.
fn decline(h: &Home, name: &str) {
    note_decline(
        &h.store(),
        &[Name::new(name).unwrap()],
        Scope::Record,
        Source::Meet,
        "a-room-id",
        "2026-12-01T00:00:00Z".parse().unwrap(),
    )
    .unwrap();
}

/// Someone who said no is recorded no more, by the name they write under or by their number, and
/// what brain kept before the no stays.
#[tokio::test]
async fn an_author_who_said_no_to_being_recorded_has_no_new_line() {
    let (h, session) = linked().await;
    keep(
        &session,
        info(GROUP, OTHER, "g1", "Ana Example"),
        words("before"),
    )
    .await;
    keep(&session, info(GROUP, PN, "g2", "Pat"), words("pat, before")).await;
    decline(&h, "Ana Example");
    decline(&h, "+15550001111");

    keep(
        &session,
        info(GROUP, OTHER, "g3", "Ana Example"),
        words("after"),
    )
    .await;
    keep(&session, info(GROUP, PN, "g4", ""), words("by number")).await;
    keep(
        &session,
        info(GROUP, LID, "g5", "Lee"),
        words("someone else"),
    )
    .await;

    assert_eq!(
        words_of(&h),
        ["g1|before", "g2|pat, before", "g5|someone else"]
    );
}

/// A direct chat with someone who said no keeps nothing, of either side.
#[tokio::test]
async fn a_direct_chat_with_someone_who_said_no_keeps_nothing() {
    let (h, session) = linked().await;
    decline(&h, "+15550001111");

    keep(&session, info(PN, PN, "m1", "Pat"), words("theirs")).await;
    keep(&session, mine(PN, "m2"), words("mine")).await;

    assert_eq!((h.count("wa_lines"), h.count("wa_chats")), (0, 0));
}

/// The account's own words are never asked about, whoever shares their name.
#[tokio::test]
async fn the_persons_own_lines_are_not_asked_about() {
    let (h, session) = linked().await;
    decline(&h, "Own Push");
    decline(&h, "+15550009999");

    keep(&session, mine(GROUP, "o1"), words("mine")).await;

    assert_eq!(words_of(&h), ["o1|mine"]);
}

/// What an author who said no writes in an edit is new words too, set aside or not. An edit
/// names no one, so they are known by their number.
#[tokio::test]
async fn an_edit_by_someone_who_said_no_keeps_none_of_its_words() {
    let (h, session) = linked().await;
    said(&session, "m1", "quokka-first").await;
    decline(&h, "+15550001111");

    edit(&session, "m1", "quokka-edited", 5).await;
    edit(&session, "m2", "quokka-parked", 5).await;

    assert_eq!(parked(&h), Vec::<String>::new());
    assert!(!h.on_disk("quokka-edited"));
    assert!(!h.on_disk("quokka-parked"));
}

/// A reply carries no words of someone who said no.
#[tokio::test]
async fn a_quote_of_someone_who_said_no_is_left_off() {
    let (h, session) = linked().await;
    decline(&h, "+15550002222");

    let quoting = |who| reply(words("quokka-quoted"), who, None);
    keep(&session, info(GROUP, PN, "r1", "Pat"), quoting(OTHER)).await;
    keep(
        &session,
        info(GROUP, PN, "r2", "Pat"),
        quoting("15550004444@s.whatsapp.net"),
    )
    .await;

    assert_eq!(quotes(&h), ["r1|none", "r2|quokka-quoted"]);
}

/// A call names more people than its line does, and one who said no keeps the whole call out.
#[tokio::test]
async fn a_call_that_names_someone_who_said_no_is_no_line() {
    for (place, event) in [
        ("from", call(OTHER, offer("c1", OTHER))),
        ("a listed jid", call(PN, listing(PN, user(OTHER).build()))),
    ] {
        let (h, session) = linked().await;
        decline(&h, "+15550002222");

        ring(&session, event).await;

        assert_eq!(
            (h.count("wa_lines"), h.count("wa_chats")),
            (0, 0),
            "{place}"
        );
    }
}

/// A record brain cannot read is no answer, and no answer is no.
#[tokio::test]
async fn nothing_is_recorded_while_the_record_of_people_cannot_be_read() {
    let (h, session) = linked().await;
    h.run("DROP TABLE person_names");

    said(&session, "m1", "quokka-words").await;

    assert_eq!(h.count("wa_lines"), 0);
    assert!(!h.on_disk("quokka-words"));
}
