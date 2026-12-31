//! brain's own message types, mapped from the library's events inside the helper, so brain never
//! depends on `whatsapp-rust`.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How long the helper waits for WhatsApp to take an unlink.
pub const UNLINK_WAIT: Duration = Duration::from_secs(25);
/// How long the helper, leaving, waits for the client to say goodbye to WhatsApp.
pub const DISCONNECT_WAIT: Duration = Duration::from_secs(10);
/// How long it then waits for what still runs before it deletes an ended session anyway.
pub const LEAVE_WAIT: Duration = Duration::from_secs(5);

/// One event, numbered by the helper's spool.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Envelope {
    pub seq: u64,
    pub event: Event,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    State {
        state: ConnState,
    },
    /// The account brain is linked to, as a phone JID.
    Paired {
        jid: String,
    },
    Chat {
        chat: ChatRef,
        is_group: bool,
        name: Option<String>,
        members: Option<Vec<Member>>,
    },
    Message {
        chat: ChatRef,
        id: String,
        sender: ChatRef,
        from_me: bool,
        at_ms: i64,
        push_name: Option<String>,
        body: Body,
        history: bool,
    },
    /// `sender` is who made the change; only the message's own sender may.
    Edit {
        chat: ChatRef,
        id: String,
        sender: String,
        text: String,
        at_ms: i64,
    },
    /// A delete for everyone, by `sender`. `author` is whose message it was, set only when
    /// `sender` deleted it as the group's admin.
    Revoke {
        chat: ChatRef,
        id: String,
        sender: String,
        #[serde(default)]
        author: Option<String>,
        at_ms: i64,
    },
    /// `emoji` is `None` when the sender took the reaction back.
    Reaction {
        chat: ChatRef,
        id: String,
        sender: String,
        emoji: Option<String>,
    },
    Receipt {
        chat: ChatRef,
        ids: Vec<String>,
        kind: ReceiptKind,
        at_ms: i64,
    },
    /// `lid` is a `@lid` JID and `phone` a `@s.whatsapp.net` JID.
    LidPn {
        lid: String,
        phone: String,
    },
    /// `old` and `new` are phone JIDs, and `new_lid` a `@lid` JID.
    NumberChanged {
        old: String,
        new: String,
        new_lid: Option<String>,
    },
    /// A download brain asked for landed. `chat_id` is brain's own, as the request named it.
    MediaReady {
        chat_id: String,
        id: String,
        path: String,
        bytes: u64,
    },
    /// `gone` when the media can never be fetched, such as an expired reference.
    MediaFailed {
        chat_id: String,
        id: String,
        gone: bool,
    },
    /// This envelope's `seq` and every one from `since` up to it are lost: dropped from a
    /// damaged spool, or acked by a brain that has since gone back to an older backup.
    Lost {
        since: u64,
    },
}

/// Where a message's media can be fetched from. The byte fields are base64 standard; brain keeps
/// the whole as text and sends it back with the download it asks for.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaRef {
    pub direct_path: String,
    pub media_key: String,
    pub file_sha256: String,
    pub file_enc_sha256: String,
    pub file_length: u64,
}

/// A JID with the other addressing form of the same chat or person, when the library knows it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ChatRef {
    pub jid: String,
    pub alt: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub jid: String,
    pub alt: Option<String>,
    pub push_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Body {
    Text {
        text: String,
    },
    Voice {
        seconds: u32,
        media: Option<MediaRef>,
    },
    Media {
        kind: MediaKind,
        caption: Option<String>,
        name: Option<String>,
        media: Option<MediaRef>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum MediaKind {
    Image,
    Video,
    Document,
    Sticker,
}

/// How far a message got, in the order it gets there.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum ReceiptKind {
    Sent,
    Delivered,
    Read,
    Played,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ConnState {
    Qr {
        code: String,
    },
    Pairing,
    Connected,
    Syncing {
        progress: Option<u32>,
    },
    Offline,
    LoggedOut {
        reason: String,
    },
    Banned {
        for_ms: i64,
    },
    /// WhatsApp turned the client away and the library will not ask again.
    Refused {
        reason: String,
    },
}

impl ConnState {
    /// The state's name alone: what brain stores, never a code or a reason.
    pub fn kind(&self) -> &'static str {
        match self {
            ConnState::Qr { .. } => "qr",
            ConnState::Pairing => "pairing",
            ConnState::Connected => "connected",
            ConnState::Syncing { .. } => "syncing",
            ConnState::Offline => "offline",
            ConnState::LoggedOut { .. } => "logged-out",
            ConnState::Banned { .. } => "banned",
            ConnState::Refused { .. } => "refused",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    /// brain's first line on a connection: the last sequence it stored.
    Hello {
        acked: u64,
    },
    Ack {
        seq: u64,
    },
    Unlink,
    /// Fetch one message's media into the chat's media directory.
    Download {
        chat_id: String,
        id: String,
        kind: DownloadKind,
        media: MediaRef,
    },
}

/// What a download is, which decides how the library decrypts it and the file's extension.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DownloadKind {
    Voice,
    Image,
    Video,
    Document,
    Sticker,
}
