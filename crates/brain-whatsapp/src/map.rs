//! The library's events as brain's protocol. A live message and history's copy of it meet in
//! `Incoming`, and nothing below it knows which it came from.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use brain_whatsapp_wire::proto::{
    self, Body, ChatRef, ConnState, MediaKind, MediaRef, ReceiptKind,
};
use wa::message::protocol_message::Type;
use whatsapp_rust::Jid;
use whatsapp_rust::proto_helpers::MessageExt;
use whatsapp_rust::wacore::download::Downloadable;
use whatsapp_rust::wacore::types::events::{ConnectFailureReason, Event};
use whatsapp_rust::wacore::types::message::{EditAttribute, MessageInfo};
use whatsapp_rust::wacore::types::presence::ReceiptType;
use whatsapp_rust::wacore_binary::jid::JidExt;
use whatsapp_rust::waproto::whatsapp as wa;

pub struct Incoming<'a> {
    pub chat: ChatRef,
    pub id: String,
    pub sender: ChatRef,
    pub from_me: bool,
    pub at_ms: i64,
    pub push_name: Option<String>,
    pub message: &'a wa::Message,
    /// The envelope says the sender acted as the group's admin.
    pub admin: bool,
    /// The envelope or history's copy says it was sent to disappear.
    pub timed: bool,
}

impl<'a> Incoming<'a> {
    pub fn live(info: &MessageInfo, message: &'a wa::Message) -> Incoming<'a> {
        let s = &info.source;
        // A 1:1 chat is the other person, so a line they sent carries the chat's other address.
        // On the own line the library gives the own alt, never the chat's.
        let chat_alt = s
            .sender_alt
            .as_ref()
            .filter(|_| !s.chat.is_group() && !s.is_from_me);
        Incoming {
            chat: ChatRef {
                jid: s.chat.to_non_ad_string(),
                alt: chat_alt.map(Jid::to_non_ad_string),
            },
            id: info.id.clone(),
            sender: ChatRef {
                jid: s.sender.to_non_ad_string(),
                alt: s.sender_alt.as_ref().map(Jid::to_non_ad_string),
            },
            from_me: s.is_from_me,
            at_ms: info.timestamp.timestamp_millis(),
            push_name: Some(info.push_name.clone()).filter(|n| !n.is_empty()),
            message,
            admin: info.edit == EditAttribute::AdminRevoke,
            timed: info.ephemeral_expiration.is_some_and(|s| s > 0),
        }
    }

    /// History's copy names no sender for the own lines, so they take `me`; without it, or
    /// without a key, an id or a body, there is no message.
    pub fn history(
        chat: &ChatRef,
        m: &'a wa::WebMessageInfo,
        me: Option<&Jid>,
    ) -> Option<Incoming<'a>> {
        let key = m.key.as_option()?;
        let from_me = key.from_me.unwrap_or(false);
        let sender = if from_me {
            ChatRef {
                jid: me?.to_non_ad_string(),
                alt: None,
            }
        } else {
            let named = [key.participant.as_deref(), m.participant.as_deref()]
                .into_iter()
                .flatten()
                .find(|p| !p.is_empty());
            match named {
                Some(p) => ChatRef {
                    jid: plain(p),
                    alt: None,
                },
                // A group is not a person, so a line that names none has no sender.
                None if chat.jid.ends_with("@g.us") => return None,
                None => chat.clone(),
            }
        };
        let seconds = i64::try_from(m.message_timestamp?).ok()?;
        Some(Incoming {
            chat: chat.clone(),
            id: key.id.clone()?,
            sender,
            from_me,
            at_ms: seconds.saturating_mul(1000),
            push_name: m.push_name.clone().filter(|n| !n.is_empty()),
            message: m.message.as_option()?,
            admin: false,
            timed: m.ephemeral_duration.is_some_and(|s| s > 0)
                || m.ephemeral_start_timestamp.is_some_and(|s| s > 0)
                || m.ephemeral_expiration_timestamp.is_some_and(|s| s > 0),
        })
    }
}

/// A JID without its device, or as it came when it doesn't read as one.
pub(crate) fn plain(jid: &str) -> String {
    jid.parse::<Jid>()
        .map_or_else(|_| jid.to_string(), |j| j.to_non_ad_string())
}

fn state(state: ConnState) -> Vec<proto::Event> {
    vec![proto::Event::State { state }]
}

pub fn event(e: &Event, me: Option<&Jid>) -> Vec<proto::Event> {
    match e {
        Event::PairingQrCode(q) => state(ConnState::Qr {
            code: q.code.clone(),
        }),
        Event::PairSuccess(p) => {
            let phone = p.id.to_non_ad_string();
            vec![
                proto::Event::Paired { jid: phone.clone() },
                proto::Event::LidPn {
                    lid: p.lid.to_non_ad_string(),
                    phone,
                },
            ]
        }
        // Each connection names the account, so a store that lost it (a restored backup)
        // learns it again.
        Event::Connected(_) => me
            .map(|j| proto::Event::Paired {
                jid: j.to_non_ad_string(),
            })
            .into_iter()
            .chain(state(ConnState::Connected))
            .collect(),
        Event::Disconnected(_) => state(ConnState::Offline),
        Event::LoggedOut(l) => state(ConnState::LoggedOut {
            reason: match l.reason {
                ConnectFailureReason::AccountLocked => "locked",
                _ => "logged-out",
            }
            .into(),
        }),
        Event::StreamReplaced(_) => state(ConnState::LoggedOut {
            reason: "replaced".into(),
        }),
        Event::PairingQrCodesExhausted(_) => state(ConnState::Offline),
        Event::ClientOutdated(_) => state(ConnState::Refused {
            reason: "outdated".into(),
        }),
        // The library asks again by itself after some failures, and those are not refusals.
        Event::ConnectFailure(f) if !f.reason.should_reconnect() => state(ConnState::Refused {
            reason: "failed".into(),
        }),
        Event::TemporaryBan(b) => state(ConnState::Banned {
            for_ms: b.expire.num_milliseconds(),
        }),
        Event::HistorySync(lazy) => {
            // A chunk without a progress says nothing of where syncing stands, and saying
            // "syncing" would leave brain there until the next connection.
            let mut out = match lazy.progress() {
                Some(n) => state(ConnState::Syncing { progress: Some(n) }),
                None => Vec::new(),
            };
            match lazy.get() {
                Some(h) => out.extend(crate::history::events(h, me)),
                None => log::warn!("a history chunk did not decode"),
            }
            if lazy.progress() == Some(100) {
                out.extend(state(ConnState::Connected));
            }
            out
        }
        // The durability hook spooled these already.
        Event::Messages(batch) if batch.hook_committed => Vec::new(),
        Event::Messages(batch) => batch
            .messages
            .iter()
            .flat_map(|m| message(&Incoming::live(&m.info, &m.message), false))
            .collect(),
        Event::Receipt(r) => {
            let kind = match r.r#type {
                ReceiptType::Sent => ReceiptKind::Sent,
                ReceiptType::Delivered => ReceiptKind::Delivered,
                ReceiptType::Read => ReceiptKind::Read,
                ReceiptType::Played => ReceiptKind::Played,
                _ => return Vec::new(),
            };
            vec![proto::Event::Receipt {
                chat: ChatRef {
                    jid: r.source.chat.to_non_ad_string(),
                    alt: None,
                },
                ids: r.message_ids.clone(),
                kind,
                at_ms: r.timestamp.timestamp_millis(),
            }]
        }
        Event::ContactNumberChanged(c) => vec![proto::Event::NumberChanged {
            old: c.old_jid.to_non_ad_string(),
            new: c.new_jid.to_non_ad_string(),
            new_lid: c.new_lid.as_ref().map(Jid::to_non_ad_string),
        }],
        _ => Vec::new(),
    }
}

/// Whether an id is a LID, hosted or not.
pub(crate) fn is_lid(id: &str) -> bool {
    id.ends_with("@lid") || id.ends_with("@hosted.lid")
}

/// The pair a LID and a phone JID make, whichever side names which.
pub(crate) fn lid_pn(a: &str, b: &str) -> Option<proto::Event> {
    let (lid, phone) = match (is_lid(a), is_lid(b)) {
        (true, false) => (a, b),
        (false, true) => (b, a),
        _ => return None,
    };
    Some(proto::Event::LidPn {
        lid: lid.into(),
        phone: phone.into(),
    })
}

/// Whether the sender meant these words to go: a disappearing message, or one to view once.
/// Judged by each message's own marks, since a chat's setting changes halfway.
fn disappears(m: &wa::Message) -> bool {
    // Our own other device's message arrives wrapped once more.
    let sent = m
        .device_sent_message
        .as_option()
        .and_then(|d| d.message.as_option());
    // The base is peeled once, so a wrapper under an edit is still on it.
    let base = m.get_base_message();
    m.is_ephemeral()
        || sent.is_some_and(MessageExt::is_ephemeral)
        || base.is_ephemeral()
        || m.is_view_once()
        || base.is_view_once()
        || base.get_ephemeral_expiration().is_some()
}

pub fn message(m: &Incoming, history: bool) -> Vec<proto::Event> {
    // A status post or a broadcast list is not a chat.
    if m.chat.jid.ends_with("@broadcast") {
        return Vec::new();
    }
    let mut out: Vec<proto::Event> = m
        .sender
        .alt
        .as_deref()
        .and_then(|alt| lid_pn(&m.sender.jid, alt))
        .into_iter()
        .collect();
    let base = m.message.get_base_message();
    let gone = m.timed || disappears(m.message);
    let chat = m.chat.clone();
    let target = |key: &wa::MessageKey| key.id.clone();
    if let Some(p) = base.protocol_message.as_option() {
        let Some(id) = p.key.as_option().and_then(target) else {
            return out;
        };
        match p.r#type {
            Some(Type::REVOKE) => {
                // An admin's delete names the member whose message it was.
                let author = p
                    .key
                    .as_option()
                    .filter(|k| m.admin && chat.jid.ends_with("@g.us") && k.from_me != Some(true))
                    .and_then(|k| k.participant.as_deref())
                    .filter(|p| !p.is_empty())
                    .map(plain);
                out.push(proto::Event::Revoke {
                    chat,
                    id,
                    sender: m.sender.jid.clone(),
                    author,
                    at_ms: m.at_ms,
                });
            }
            Some(Type::MESSAGE_EDIT) => {
                let edited = p.edited_message.as_option();
                // Words marked to go are passed on nowhere, and those they replaced go too.
                if gone || edited.is_some_and(disappears) {
                    out.push(proto::Event::Revoke {
                        chat,
                        id,
                        sender: m.sender.jid.clone(),
                        author: None,
                        at_ms: m.at_ms,
                    });
                } else if let Some(text) = edited
                    .map(MessageExt::get_base_message)
                    .and_then(|e| e.text_content().or_else(|| e.get_caption()))
                {
                    out.push(proto::Event::Edit {
                        chat,
                        id,
                        sender: m.sender.jid.clone(),
                        text: text.into(),
                        at_ms: p.timestamp_ms.unwrap_or(m.at_ms),
                    });
                }
            }
            _ => {}
        }
        return out;
    }
    if let Some(r) = base.reaction_message.as_option() {
        if let Some(id) = r.key.as_option().and_then(target) {
            out.push(proto::Event::Reaction {
                chat,
                id,
                sender: m.sender.jid.clone(),
                emoji: r.text.clone().filter(|t| !t.is_empty()),
            });
        }
        return out;
    }
    let media =
        |kind, caption: Option<&String>, name: Option<&String>, d: &dyn Downloadable| Body::Media {
            kind,
            caption: caption.cloned(),
            name: name.cloned(),
            media: media_ref(d),
        };
    let body = if let Some(text) = base.text_content() {
        Body::Text { text: text.into() }
    } else if let Some(a) = base.audio_message.as_option() {
        Body::Voice {
            seconds: a.seconds.unwrap_or(0),
            media: media_ref(a),
        }
    } else if let Some(i) = base.image_message.as_option() {
        media(MediaKind::Image, i.caption.as_ref(), None, i)
    } else if let Some(v) = base.video_message.as_option() {
        media(MediaKind::Video, v.caption.as_ref(), None, v)
    } else if let Some(d) = base.document_message.as_option() {
        media(
            MediaKind::Document,
            d.caption.as_ref(),
            d.file_name.as_ref(),
            d,
        )
    } else if let Some(s) = base.sticker_message.as_option() {
        media(MediaKind::Sticker, None, None, s)
    } else {
        return out;
    };
    // Its words are stored nowhere. The delete takes an edit of it that carried no mark.
    if gone {
        out.push(proto::Event::Revoke {
            chat,
            id: m.id.clone(),
            sender: m.sender.jid.clone(),
            author: None,
            at_ms: m.at_ms,
        });
        return out;
    }
    out.push(proto::Event::Message {
        chat,
        id: m.id.clone(),
        sender: m.sender.clone(),
        from_me: m.from_me,
        at_ms: m.at_ms,
        push_name: m.push_name.clone(),
        body,
        history,
    });
    out
}

/// Where the media can be fetched from, or none when the message lacks a part of it.
fn media_ref(d: &dyn Downloadable) -> Option<MediaRef> {
    Some(MediaRef {
        direct_path: d.direct_path()?.into(),
        media_key: STANDARD.encode(d.media_key()?),
        file_sha256: STANDARD.encode(d.file_sha256()?),
        file_enc_sha256: STANDARD.encode(d.file_enc_sha256()?),
        file_length: d.file_length().unwrap_or(0),
    })
}
