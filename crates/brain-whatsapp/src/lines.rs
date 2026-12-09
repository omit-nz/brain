//! Messages and calls becoming lines of `wa_lines`: through the port's durability hooks, so a
//! message is stored before it is acknowledged and a history chunk before its receipt, and from
//! the events no hook is given, calls among them.
//!
//! A line is kept under a person's number, whichever address the message used, and under their
//! linked id until brain knows the number.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use brain_index::people::{Name, Verdict};
use brain_index::whatsapp::{
    DELETED, REMOVED, UNREAD, UNREADABLE, VIDEO_CALL, VOICE_CALL, WaChange, WaLine, WaMissing,
    WaNamed, WaQuote, in_mark,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use tokio::sync::mpsc::UnboundedSender;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::call::{CallAction, IncomingCall};
use whatsapp_rust::types::events::{DecryptFailMode, Event as PortEvent, InboundMessage};
use whatsapp_rust::wacore::history_sync::{HistorySyncStream, MAX_DECOMPRESSED};
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore::types::message::{EditAttribute, MessageCategory, MessageInfo};
use whatsapp_rust::waproto::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::web_message_info::StubType;
use whatsapp_rust::{HistorySyncCaptureHook, HookResult, InboundDurabilityHook, Jid, Server};

use crate::session::{self, Tx};
use crate::{Event, SessionStore, chat_hash, hold};

/// How much of what a reply quotes its line carries, in characters.
const QUOTED: usize = 80;

/// A message as brain heard it, live or from history, or a call that came in.
struct Heard<'a> {
    chat: Jid,
    sender: Jid,
    from_me: bool,
    id: &'a str,
    at: Timestamp,
    push_name: &'a str,
    /// What the message calls its chat.
    chat_name: Option<&'a str>,
    said: Said<'a>,
}

#[derive(Clone, Copy)]
enum Said<'a> {
    Message(&'a wa::Message),
    /// A message that could not be decrypted.
    Lost,
    Call {
        offer: &'a IncomingCall,
        video: bool,
    },
}

/// What is done to a line already said.
#[derive(Clone, Copy)]
enum Change<'a> {
    /// What it says now: `None` when that could not be read.
    Edit(Option<&'a wa::Message>),
    /// By whoever wrote it.
    Delete,
    /// By an admin of the group.
    Remove,
}

/// A change to a line, as brain heard it.
struct Changed<'a> {
    chat: Jid,
    /// Who wrote the line it names.
    sender: Jid,
    from_me: bool,
    id: &'a str,
    /// When it was made.
    at: Timestamp,
    change: Change<'a>,
    /// Who made it, where it names an author who may be that same person by another address.
    by: Option<Jid>,
}

/// What the address book, or the phone's history in its stead, calls an address.
struct Named<'a> {
    address: Jid,
    name: &'a str,
    /// Whether it takes the place of an older name.
    replace: bool,
}

/// What the port brought at once.
#[derive(Default)]
struct Brought<'a> {
    /// Two addresses of one person each, as a message or the history says them.
    pairs: Vec<(Jid, Jid)>,
    names: Vec<Named<'a>>,
    heard: Vec<Heard<'a>>,
    changed: Vec<Changed<'a>>,
}

/// What a message puts on a line.
struct Content<'a> {
    kind: &'static str,
    text: String,
    context: Option<&'a wa::ContextInfo>,
    voice: Option<&'a wa::message::AudioMessage>,
}

/// Whether a chat at this address is one with a person.
fn direct(chat: &Jid) -> bool {
    chat.server.is_pn_family() || chat.server.is_lid_family()
}

/// Direct chats and groups: no status posts, no newsletters, no broadcast lists.
fn read(chat: &Jid) -> bool {
    direct(chat) || chat.server == Server::Group
}

/// What an address is called when nothing names it: a number, or the short form of a linked id
/// or a group.
pub(crate) fn short(address: &Jid) -> String {
    match address.server.is_pn_family() {
        true => format!("+{}", address.user),
        false => address.user.to_string(),
    }
}

/// The message inside what a client wraps one in. An edit is not unwrapped: `done` reads those.
fn inner(mut message: &wa::Message) -> &wa::Message {
    loop {
        let wrapped = [
            &message.ephemeral_message,
            &message.view_once_message,
            &message.view_once_message_v2,
            &message.view_once_message_v2_extension,
            &message.document_with_caption_message,
            &message.lottie_sticker_message,
        ]
        .into_iter()
        .find_map(|wrapper| wrapper.as_option()?.message.as_option());
        let sent = || message.device_sent_message.as_option()?.message.as_option();
        match wrapped.or_else(sent) {
            Some(within) => message = within,
            None => return message,
        }
    }
}

/// What a message does to a line already said.
struct Done<'a> {
    /// The line it names: `None` when that is the message's own.
    key: Option<&'a wa::MessageKey>,
    change: Change<'a>,
    /// When it says it was done, in milliseconds.
    at: Option<i64>,
}

/// What `message` does to a line already said, if it is an edit or a delete.
fn done(message: &wa::Message) -> Option<Done<'_>> {
    use wa::message::protocol_message::Type;
    use wa::message::secret_encrypted_message::SecretEncType;
    let mut message = inner(message);
    let mut wrapped = false;
    while let Some(within) = message
        .edited_message
        .as_option()
        .and_then(|wrapper| wrapper.message.as_option())
    {
        (message, wrapped) = (inner(within), true);
    }
    if let Some(protocol) = message.protocol_message.as_option() {
        let new = protocol.edited_message.as_option();
        let change = match protocol.r#type {
            Some(Type::REVOKE) => Change::Delete,
            Some(Type::MESSAGE_EDIT) => Change::Edit(new),
            _ => Change::Edit(Some(new?)),
        };
        return Some(Done {
            key: Some(protocol.key.as_option()?),
            change,
            at: protocol.timestamp_ms,
        });
    }
    // An edit the port could not open: what the line said before goes all the same.
    if let Some(secret) = message.secret_encrypted_message.as_option() {
        if secret.secret_enc_type != Some(SecretEncType::MESSAGE_EDIT) {
            return None;
        }
        return Some(Done {
            key: Some(secret.target_message_key.as_option()?),
            change: Change::Edit(None),
            at: None,
        });
    }
    // As history has an edited message: as it now is, under its own id.
    wrapped.then_some(Done {
        key: None,
        change: Change::Edit(Some(message)),
        at: None,
    })
}

/// `[kind, rest]`, or `[kind]` with no rest.
fn reference(kind: &str, rest: Option<String>) -> String {
    match rest {
        Some(rest) => format!("[{kind}: {rest}]"),
        None => format!("[{kind}]"),
    }
}

fn given(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

/// Whether the name another gives themselves would read as `Me`, which in a note is the person:
/// what comes before a colon is read as who spoke.
fn reads_as_me(name: &str) -> bool {
    let speaker = name.split(':').next().unwrap_or_default();
    speaker
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .eq("me".chars())
}

pub(crate) fn length(seconds: Option<u32>) -> String {
    let seconds = seconds.unwrap_or(0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn size(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    match bytes < MB {
        true => format!("{} KB", bytes.div_ceil(1024)),
        false => format!("{:.1} MB", bytes as f64 / MB as f64),
    }
}

/// What `message` puts on a line, or `None` when it is nothing a person said or sent: an edit, a
/// delete, a reaction and the protocol's own traffic are among those.
fn content(message: &wa::Message) -> Option<Content<'_>> {
    let message = inner(message);
    let said = |kind, text, context| Content {
        kind,
        text,
        context,
        voice: None,
    };
    if let Some(text) = given(&message.conversation) {
        return Some(said("text", text.to_owned(), None));
    }
    if let Some(m) = message.extended_text_message.as_option() {
        let text = given(&m.text)?.to_owned();
        return Some(said("text", text, m.context_info.as_option()));
    }
    if let Some(m) = message.image_message.as_option() {
        let text = reference("photo", given(&m.caption).map(str::to_owned));
        return Some(said("photo", text, m.context_info.as_option()));
    }
    let video = message.video_message.as_option();
    if let Some(m) = video.or(message.ptv_message.as_option()) {
        let caption = given(&m.caption).map(|c| format!(": {c}"));
        let text = format!(
            "[video, {}{}]",
            length(m.seconds),
            caption.unwrap_or_default()
        );
        return Some(said("video", text, m.context_info.as_option()));
    }
    if let Some(m) = message.audio_message.as_option() {
        let context = m.context_info.as_option();
        let long = length(m.seconds);
        if m.ptt != Some(true) {
            return Some(said("audio", format!("[audio, {long}]"), context));
        }
        let text = format!("[voice, {long}, not transcribed]");
        return Some(Content {
            voice: Some(m),
            ..said("voice", text, context)
        });
    }
    if let Some(m) = message.document_message.as_option() {
        let named = in_mark(given(&m.file_name).unwrap_or("file"));
        let long = m.file_length.map(|bytes| format!(", {}", size(bytes)));
        let mut text = reference(
            "document",
            Some(format!("{named}{}", long.unwrap_or_default())),
        );
        if let Some(caption) = given(&m.caption) {
            text = format!("{text} {caption}");
        }
        return Some(said("document", text, m.context_info.as_option()));
    }
    if let Some(m) = message.sticker_message.as_option() {
        let text = reference("sticker", None);
        return Some(said("sticker", text, m.context_info.as_option()));
    }
    let m = message.location_message.as_option()?;
    let text = reference("location", given(&m.name).map(in_mark));
    Some(said("location", text, m.context_info.as_option()))
}

/// What a line keeps of what it replies to.
struct Quoted {
    text: String,
    chats: [[u8; 32]; 2],
    author: [u8; 32],
    id: String,
}

/// What one transaction knows of who is who.
struct Who<'a, 'b> {
    tx: &'a Tx<'b>,
    /// The numbers of the linked ids the call itself named.
    said: HashMap<String, Jid>,
    own: Option<Jid>,
    own_linked: Option<Jid>,
}

impl<'a, 'b> Who<'a, 'b> {
    /// Who is who as the store has it.
    fn of(tx: &'a Tx<'b>) -> anyhow::Result<Self> {
        let device = tx.device()?;
        Ok(Who {
            tx,
            said: HashMap::new(),
            own: device
                .as_ref()
                .and_then(|d| d.pn.as_ref())
                .map(Jid::to_user_jid),
            own_linked: device
                .as_ref()
                .and_then(|d| d.lid.as_ref())
                .map(Jid::to_user_jid),
        })
    }

    /// The address a line is kept under: a person's number when brain knows it.
    fn canonical(&self, address: &Jid) -> anyhow::Result<Jid> {
        let address = address.to_user_jid();
        if !address.server.is_lid_family() {
            return Ok(address);
        }
        if let Some(number) = self.said.get(address.user.as_str()) {
            return Ok(number.clone());
        }
        if let Some(number) = self.tx.number_of(&address.user)? {
            return Ok(Jid::new(number.as_str(), Server::Pn));
        }
        match &self.own {
            Some(own) if self.own_linked.as_ref() == Some(&address) => Ok(own.clone()),
            _ => Ok(address),
        }
    }

    /// The linked id of the number `address`, when brain knows it.
    fn linked(&self, address: &Jid) -> anyhow::Result<Option<Jid>> {
        let said = self.said.iter().find(|(_, number)| *number == address);
        let linked = match said {
            Some((linked, _)) => Some(linked.clone()),
            None => self.tx.linked_of(&address.user)?,
        };
        Ok(linked.map(|linked| Jid::new(linked.as_str(), Server::Lid)))
    }

    fn held(&self, chat: &Jid, sender: &Jid) -> anyhow::Result<bool> {
        hold::is_held_in(self.tx.wa, self.tx.names(), chat, sender)
    }

    /// Whether someone a line records said no to being recorded: its author, and in a direct
    /// chat the person on the other side, whose chat keeps nothing. The account's own address is
    /// never asked about. Only a yes from the record lets a line in, so a record that cannot be
    /// read keeps it out as a no does. `push` is the name the author writes under, when the
    /// message says it.
    fn declined(&self, chat: &Jid, sender: &Jid, push: Option<&str>) -> anyhow::Result<bool> {
        let peer = direct(chat)
            .then_some((chat, None))
            .filter(|(peer, _)| *peer != sender);
        for (person, push) in std::iter::once((sender, push)).chain(peer) {
            if self.own.as_ref() == Some(person) {
                continue;
            }
            let called = self.tx.wa.contact(&self.hash(person))?;
            let names: Vec<Name> = [called.as_deref(), push, Some(&short(person))]
                .into_iter()
                .flatten()
                .filter_map(Name::new)
                .collect();
            if self.tx.wa.may_record(&names) != Verdict::Allow {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn hash(&self, address: &Jid) -> [u8; 32] {
        chat_hash(self.tx.names(), address)
    }

    /// The start of what `reply`, written in `chat`, quotes, with the hashes of where it was
    /// said and by whom. Nothing of a held chat or a held sender is quoted, wherever the reply
    /// is.
    fn quote(&self, reply: &wa::ContextInfo, chat: &Jid) -> anyhow::Result<Option<Quoted>> {
        let Some(quoted) = reply.quoted_message.as_option().and_then(content) else {
            return Ok(None);
        };
        // One that does not say which message it quotes could not be emptied when that is edited
        // or deleted.
        let Some(id) = given(&reply.stanza_id) else {
            return Ok(None);
        };
        // An address that does not read cannot be checked, so nothing is quoted.
        let read_or = |said: &Option<String>, or: &Jid| match said {
            Some(said) => said.parse::<Jid>().ok(),
            None => Some(or.clone()),
        };
        let Some(from) = read_or(&reply.remote_jid, chat).filter(read) else {
            return Ok(None);
        };
        // A person wrote it: in a group, a quote that names none could be anyone's.
        let Some(author) = read_or(&reply.participant, &from).filter(direct) else {
            return Ok(None);
        };
        let [from, author] = [self.canonical(&from)?, self.canonical(&author)?];
        if self.held(&from, &author)? || self.declined(&from, &author, None)? {
            return Ok(None);
        }
        Ok(Some(Quoted {
            text: quoted.text.chars().take(QUOTED).collect(),
            chats: self.hashes(&from)?,
            author: self.hash(&author),
            id: id.to_owned(),
        }))
    }

    /// Both addresses `address` is known by, as the keyed hashes lines are kept under.
    fn hashes(&self, address: &Jid) -> anyhow::Result<[[u8; 32]; 2]> {
        let hash = self.hash(address);
        let linked = self.linked(address)?;
        Ok([hash, linked.map_or(hash, |linked| self.hash(&linked))])
    }

    /// Does what `changed` says to the line it names, or sets that aside for the line when it
    /// has not arrived. A hold sets nothing new aside and stores no new words: only what was
    /// said before goes.
    fn change(&self, changed: &Changed, zone: &TimeZone) -> anyhow::Result<()> {
        if !read(&changed.chat) {
            return Ok(());
        }
        let chat = self.canonical(&changed.chat)?;
        let sender = match &self.own {
            Some(own) if changed.from_me => own.clone(),
            _ => self.canonical(&changed.sender)?,
        };
        let held = self.held(&chat, &sender)? || self.declined(&chat, &sender, None)?;
        // A delete that names its sender by their other address is their own.
        let by = changed
            .by
            .as_ref()
            .map(|by| self.canonical(by))
            .transpose()?;
        let new = match changed.change {
            Change::Edit(said) => Some(said.and_then(content).map_or_else(
                || (UNREAD.0, UNREAD.1.to_owned()),
                |said| (said.kind, said.text),
            )),
            Change::Delete | Change::Remove => None,
        };
        let to = match &new {
            Some((kind, text)) => WaChange::Edit { kind, text, held },
            None => WaChange::Delete {
                kind: match changed.change {
                    Change::Remove if by.as_ref() != Some(&sender) => REMOVED,
                    _ => DELETED,
                },
                utc_offset: zone.to_offset(changed.at).seconds(),
            },
        };
        let wa = self.tx.wa;
        let [chats, senders] = [self.hashes(&chat)?, self.hashes(&sender)?];
        let of = WaNamed {
            chats: [&chats[0], &chats[1]],
            senders: [&senders[0], &senders[1]],
            msg_id: changed.id,
        };
        let at = changed.at.as_millisecond();
        wa.change(&of, to, at)?;
        if !held && !wa.has_line(&of)? {
            let [chat_hash, sender_hash] = [&chat, &sender].map(|a| self.hash(a));
            let id = wa.chat(&chat_hash, &short(&chat), chat.server == Server::Group)?;
            let now = Timestamp::from_second(now_secs())?;
            for linked in [&chat, &sender] {
                if linked.server.is_lid_family() {
                    self.tx
                        .pend_lid(&linked.user, &[&chat_hash, &sender_hash], now)?;
                }
            }
            let missing = WaMissing {
                chat: id,
                sender: &sender_hash,
                now,
            };
            wa.set_aside(&missing, changed.id, to, at)?;
        }
        Ok(())
    }

    /// Says on the line of the call `id` that `caller` started how long it lasted.
    fn lasted(&self, id: &str, caller: &Jid, seconds: u32) -> anyhow::Result<()> {
        let caller = self.hash(&self.canonical(caller)?);
        let lasted = length(Some(seconds));
        self.tx.wa.call_lasted(id, &caller, &lasted)
    }

    /// Keeps `heard` as a line, unless a hold drops it or it says nothing.
    fn line(&self, heard: &Heard, zone: &TimeZone) -> anyhow::Result<()> {
        if !read(&heard.chat) {
            return Ok(());
        }
        let bare = |kind, text: &str| Content {
            kind,
            text: text.to_owned(),
            context: None,
            voice: None,
        };
        let said = match heard.said {
            Said::Message(message) => content(message),
            Said::Lost => Some(bare(UNREADABLE, "[could not read this message]")),
            Said::Call { video: true, .. } => Some(bare(VIDEO_CALL, "")),
            Said::Call { video: false, .. } => Some(bare(VOICE_CALL, "")),
        };
        let Some(said) = said else {
            return Ok(());
        };
        let chat = self.canonical(&heard.chat)?;
        let sender = match &self.own {
            Some(own) if heard.from_me => own.clone(),
            _ => self.canonical(&heard.sender)?,
        };
        // A call the person makes is none that came in.
        if matches!(heard.said, Said::Call { .. }) && self.own.as_ref() == Some(&sender) {
            return Ok(());
        }
        // In the transaction that inserts, so a hold and an arriving message cannot pass each
        // other.
        if self.held(&chat, &sender)? || self.declined(&chat, &sender, Some(heard.push_name))? {
            return Ok(());
        }
        // A call names more people than its line does, and a hold of any of them, whoever
        // holds, keeps the whole call out. The account's own is in every call.
        if let Said::Call { offer, .. } = heard.said {
            for address in named(offer) {
                let address = self.canonical(address)?;
                if self.own.as_ref() != Some(&address)
                    && (self.held(&address, &address)?
                        || self.declined(&address, &address, None)?)
                {
                    return Ok(());
                }
            }
        }
        let wa = self.tx.wa;
        let [chat_hash, sender_hash] = [&chat, &sender].map(|a| self.hash(a));
        let group = chat.server == Server::Group;
        let pushed = Some(heard.push_name).filter(|name| !name.is_empty() && !reads_as_me(name));
        let sender_name = match heard.from_me {
            true => "Me".to_owned(),
            false => wa
                .contact(&sender_hash)?
                .or(pushed.map(str::to_owned))
                .unwrap_or_else(|| short(&sender)),
        };
        let fallback = short(&chat);
        // A linked id's chat that stayed beside its number's still has what it was brought.
        let kept = match self.linked(&chat)? {
            Some(linked) => wa.chat_with(&self.hash(&linked), &sender_hash, heard.id)?,
            None => None,
        };
        let id = match kept {
            Some(id) => id,
            None => wa.chat(&chat_hash, &fallback, group)?,
        };
        // A group is never in the address book.
        let called = wa.contact(&chat_hash)?;
        if let Some(name) = called.as_deref().or(heard.chat_name) {
            wa.name_chat(id, &fallback, name)?;
        }
        let now = Timestamp::from_second(now_secs())?;
        for linked in [&chat, &sender] {
            if linked.server.is_lid_family() {
                self.tx
                    .pend_lid(&linked.user, &[&chat_hash, &sender_hash], now)?;
            }
        }
        let quote = match said.context {
            Some(context) => self.quote(context, &chat)?,
            None => None,
        };
        let media_ref = match said.voice {
            Some(voice) => {
                let mut audio = voice.clone();
                // What it replies to is no part of the way to its audio.
                audio.context_info = None.into();
                let bound = [b"media", heard.id.as_bytes()].concat();
                Some(self.tx.seal(&bound, &audio.encode_to_vec())?)
            }
            None => None,
        };
        wa.line(&WaLine {
            chat: id,
            sender: &sender_hash,
            msg_id: heard.id,
            at: heard.at,
            day: heard.at.to_zoned(zone.clone()).date(),
            utc_offset: zone.to_offset(heard.at).seconds(),
            sender_name: &sender_name,
            kind: said.kind,
            text: Some(&said.text),
            quote: quote.as_ref().map(|quote| WaQuote {
                text: &quote.text,
                chats: [&quote.chats[0], &quote.chats[1]],
                author: &quote.author,
                id: &quote.id,
            }),
            media_ref: media_ref.as_deref(),
        })
    }
}

/// Keeps what was brought, in the transaction `tx`: what the pairs say first, so that holds and
/// earlier lines follow a person to their number, then the names, then the edits and deletes,
/// then the messages, which take what was set aside for them. Returns whether words may have
/// been taken out of the store: by an edit, a delete, or a hold a pair put on an address.
fn apply(tx: &Tx, brought: &Brought, zone: &TimeZone) -> anyhow::Result<bool> {
    let mut who = Who::of(tx)?;
    for (a, b) in &brought.pairs {
        let (a, b) = (a.to_user_jid(), b.to_user_jid());
        let (linked, number) = match a.server.is_lid_family() {
            true => (a, b),
            false => (b, a),
        };
        if linked.server.is_lid_family() && number.server.is_pn_family() {
            who.said.insert(linked.user.to_string(), number);
        }
    }
    let now = Timestamp::from_second(now_secs())?;
    let [mut gained, mut took] = [false, !brought.changed.is_empty()];
    for (linked, number) in &who.said {
        let (held, words) = tx.learned(linked, &number.user, now)?;
        gained |= held;
        took |= words;
    }
    if gained {
        session::drop_waiting(tx.wa, &tx.own()?)?;
    }
    for named in &brought.names {
        let address = who.canonical(&named.address)?;
        let hash = who.hash(&address);
        let own = who.own.as_ref() == Some(&address);
        if direct(&address) && !own && !tx.wa.held(&hash)? {
            tx.wa.name_contact(&hash, named.name, named.replace)?;
        }
    }
    for changed in &brought.changed {
        who.change(changed, zone)?;
    }
    for heard in &brought.heard {
        who.line(heard, zone)?;
    }
    Ok(took)
}

/// The author a delete in a group names, when its key does not say the line is the deleter's
/// own: whose line an admin's delete takes.
fn named_author(done: &Done, chat: &Jid) -> Option<Jid> {
    let key = done.key.filter(|key| {
        matches!(done.change, Change::Delete)
            && chat.server == Server::Group
            && key.from_me != Some(true)
    })?;
    address(&key.participant)
}

/// What the port tells of the message `info`, unless it is a status: a message of its own, an
/// edit or delete of another, or both.
fn told<'a>(info: &'a MessageInfo, said: Option<&'a wa::Message>) -> Brought<'a> {
    let mut brought = Brought::default();
    if info.is_status_stanza {
        return brought;
    }
    let source = &info.source;
    let others = [
        (&source.sender, &source.sender_alt),
        (&source.chat, &source.recipient_alt),
    ];
    brought.pairs = others
        .into_iter()
        .filter_map(|(address, other)| Some((address.clone(), other.clone()?)))
        .collect();
    let theirs = direct(&source.chat) && !source.is_from_me;
    let at = Timestamp::from_second(info.timestamp.as_secs()).unwrap_or_default();
    let heard = |said: Option<&'a wa::Message>| Heard {
        chat: source.chat.clone(),
        sender: source.sender.clone(),
        from_me: source.is_from_me,
        id: &info.id,
        at,
        push_name: &info.push_name,
        chat_name: Some(info.push_name.as_str()).filter(|name| theirs && !name.is_empty()),
        said: said.map_or(Said::Lost, Said::Message),
    };
    let Some(done) = said.and_then(done) else {
        // A stanza that edits or deletes and carries nothing brain reads as that says no line.
        if info.edit == EditAttribute::Empty {
            brought.heard.push(heard(said));
        }
        return brought;
    };
    // Only an admin's delete is of another's line, and live the stanza says which is one.
    let by_admin = (info.edit == EditAttribute::AdminRevoke)
        .then(|| named_author(&done, &source.chat))
        .flatten();
    let (sender, from_me, change) = match by_admin {
        Some(author) => (author, false, Change::Remove),
        None => (source.sender.clone(), source.is_from_me, done.change),
    };
    let id = match done.key {
        Some(key) => given(&key.id),
        None => Some(info.id.as_str()),
    };
    if let Some(id) = id {
        brought.changed.push(Changed {
            chat: source.chat.clone(),
            sender,
            from_me,
            id,
            at: done
                .at
                .and_then(|at| Timestamp::from_millisecond(at).ok())
                .unwrap_or(at),
            change,
            // Live, the stanza says it is an admin's.
            by: None,
        });
    }
    if let (None, Change::Edit(now)) = (done.key, done.change) {
        brought.heard.push(heard(now));
    }
    brought
}

impl<'a> Brought<'a> {
    fn extend(&mut self, more: Brought<'a>) {
        self.pairs.extend(more.pairs);
        self.names.extend(more.names);
        self.heard.extend(more.heard);
        self.changed.extend(more.changed);
    }
}

fn live(messages: &[InboundMessage]) -> Brought<'_> {
    let mut brought = Brought::default();
    for message in messages {
        brought.extend(told(&message.info, Some(&message.message)));
    }
    brought
}

/// Everyone an offer names. The group it is in is not among them: that is its line's chat.
fn named(offer: &IncomingCall) -> impl Iterator<Item = &Jid> {
    let caller_pn = match &offer.action {
        CallAction::Offer { caller_pn, .. } => caller_pn.as_ref(),
        _ => None,
    };
    let listed = offer.group.iter().flat_map(|group| &group.participants);
    let listed = listed.flat_map(|one| {
        let devices = one.devices.iter().map(|device| &device.jid);
        [Some(&one.jid), one.pn.as_ref()]
            .into_iter()
            .flatten()
            .chain(devices)
    });
    let others = [
        Some(&offer.from),
        offer.participant.as_ref(),
        offer.recipient.as_ref(),
        Some(offer.action.call_creator()),
        caller_pn,
    ];
    others.into_iter().flatten().chain(listed)
}

/// The line an offer is, of a call that came in. Nothing else the port says of a call is one. The
/// number an offer may say is for the port to learn, or not to: it does before it tells of the call.
fn rung(call: &IncomingCall) -> Brought<'_> {
    let mut brought = Brought::default();
    let CallAction::Offer {
        call_id,
        call_creator,
        is_video,
        group_jid,
        ..
    } = &call.action
    else {
        return brought;
    };
    // A call among several people that names no group chat is in no chat: no group's hold could
    // be asked of it.
    let chat = match &call.group {
        Some(several) => several.group_jid.as_ref(),
        None => Some(group_jid.as_ref().unwrap_or(&call.from)),
    };
    let at = call
        .timestamp
        .and_then(|at| Timestamp::from_second(at.as_secs()).ok());
    let (Some(chat), Some(at)) = (chat, at) else {
        return brought;
    };
    // The stanza's name is its sender's, who need not be who started the call.
    let sender = call.participant.as_ref().unwrap_or(&call.from);
    let name = call
        .notify
        .as_deref()
        .filter(|_| sender.to_user_jid() == call_creator.to_user_jid());
    brought.heard.push(Heard {
        chat: chat.clone(),
        sender: call_creator.clone(),
        from_me: false,
        id: call_id,
        at,
        push_name: name.unwrap_or_default(),
        chat_name: name.filter(|_| direct(chat)),
        said: Said::Call {
            offer: call,
            video: *is_video,
        },
    });
    brought
}

/// The conversations of one history chunk, and what it says besides them.
struct Chunk {
    chats: Vec<wa::Conversation>,
    rest: wa::HistorySync,
}

fn parse(compressed: &[u8]) -> anyhow::Result<Chunk> {
    let mut stream = HistorySyncStream::new(compressed, MAX_DECOMPRESSED);
    let mut chats = Vec::new();
    while let Some(chat) = stream.next_conversation()? {
        chats.push(chat);
    }
    Ok(Chunk {
        chats,
        rest: stream.remainder()?,
    })
}

fn address(said: &Option<String>) -> Option<Jid> {
    said.as_deref()?.parse().ok()
}

fn past(chunk: &Chunk) -> Brought<'_> {
    let pushed: HashMap<Jid, &str> = chunk
        .rest
        .pushnames
        .iter()
        .filter_map(|p| Some((address(&p.id)?.to_user_jid(), given(&p.pushname)?)))
        .collect();
    let pairs = chunk
        .rest
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|m| Some((address(&m.pn_jid)?, address(&m.lid_jid)?)));
    let mut brought = Brought {
        pairs: pairs.collect(),
        ..Brought::default()
    };
    for conversation in &chunk.chats {
        let Ok(chat) = conversation.id.parse::<Jid>() else {
            continue;
        };
        let others = [&conversation.pn_jid, &conversation.lid_jid];
        for other in others.into_iter().filter_map(address) {
            brought.pairs.push((chat.clone(), other));
        }
        let subject = given(&conversation.name);
        if let Some(name) = subject {
            brought.names.push(Named {
                address: chat.clone(),
                name,
                replace: false,
            });
        }
        for message in &conversation.messages {
            let Some(info) = message.message.as_option() else {
                continue;
            };
            let (Some(key), Some(at)) = (
                info.key.as_option(),
                info.message_timestamp
                    .and_then(|at| Timestamp::from_second(at.try_into().ok()?).ok()),
            ) else {
                continue;
            };
            let Some(id) = given(&key.id) else {
                continue;
            };
            let from_me = key.from_me == Some(true);
            let participant = address(&key.participant).or_else(|| address(&info.participant));
            let sender = match chat.server == Server::Group {
                true => participant,
                false => Some(chat.clone()),
            };
            // The person's own are theirs whoever is named.
            let Some(sender) = sender.or_else(|| from_me.then(|| chat.clone())) else {
                continue;
            };
            let push_name = given(&info.push_name)
                .or_else(|| pushed.get(&sender.to_user_jid()).copied())
                .unwrap_or_default();
            let chat_name = match chat.server == Server::Group {
                true => subject,
                false => Some(push_name).filter(|name| !from_me && !name.is_empty()),
            };
            // A deleted message is a notice where it was: no words, its own key.
            let notice = match info.message_stub_type {
                Some(StubType::REVOKE) => Some(Done {
                    key: None,
                    change: Change::Delete,
                    at: None,
                }),
                Some(StubType::ADMIN_REVOKE) => Some(Done {
                    key: None,
                    change: Change::Remove,
                    at: None,
                }),
                _ => None,
            };
            // Other notices of the chat's own, such as who joined, have no message.
            let said = info.message.as_option();
            let done = notice.or_else(|| said.and_then(done));
            let target = match done.as_ref().and_then(|done| done.key) {
                Some(key) => given(&key.id),
                None => Some(id),
            };
            if let (Some(done), Some(target)) = (&done, target) {
                // History has no stanza to say a delete is an admin's. The phone it comes from
                // took it, so the author it names is believed.
                let (sender, from_me, change, by) = match named_author(done, &chat) {
                    Some(author) => (author, false, Change::Remove, Some(sender.clone())),
                    None => (sender.clone(), from_me, done.change, None),
                };
                brought.changed.push(Changed {
                    chat: chat.clone(),
                    sender,
                    from_me,
                    id: target,
                    at: done
                        .at
                        .and_then(|at| Timestamp::from_millisecond(at).ok())
                        .unwrap_or(at),
                    change,
                    by,
                });
            }
            // As in a live message, only an edited message as it now is has words of its own.
            let said = match done {
                Some(Done {
                    key: None,
                    change: Change::Edit(now),
                    ..
                }) => now,
                _ => said,
            };
            if let Some(said) = said {
                brought.heard.push(Heard {
                    chat: chat.clone(),
                    sender,
                    from_me,
                    id,
                    at,
                    push_name,
                    chat_name,
                    said: Said::Message(said),
                });
            }
        }
    }
    brought
}

impl SessionStore {
    /// Runs `work`, which keeps what was brought, in one transaction. What it took out of the
    /// store leaves the log too.
    async fn bring(
        &self,
        work: impl FnOnce(&Tx) -> anyhow::Result<bool> + Send + 'static,
    ) -> anyhow::Result<()> {
        if self.write(work).await? {
            self.empty_log().await?;
        }
        Ok(())
    }

    /// Keeps `messages` as lines, all of them or none, on their days in `zone`.
    pub async fn keep_messages(
        &self,
        messages: &[InboundMessage],
        zone: &TimeZone,
    ) -> anyhow::Result<()> {
        let (messages, zone) = (messages.to_vec(), zone.clone());
        self.bring(move |tx| apply(tx, &live(&messages), &zone))
            .await
    }

    /// `keep_messages`, for one chunk of history as the phone sends it, compressed.
    pub async fn keep_history(&self, compressed: &[u8], zone: &TimeZone) -> anyhow::Result<()> {
        let (compressed, zone) = (compressed.to_vec(), zone.clone());
        // Read before the store's write lock is taken.
        let chunk = tokio::task::spawn_blocking(move || parse(&compressed)).await??;
        self.bring(move |tx| apply(tx, &past(&chunk), &zone)).await
    }

    /// Keeps what an event says that no hook was given: a message that could not be decrypted,
    /// one the port recovered without its hook, a call that came in and how long it lasted, a
    /// contact's name in the address book, and a group's new subject.
    pub async fn keep_event(&self, event: &PortEvent, zone: &TimeZone) -> anyhow::Result<()> {
        match event {
            PortEvent::Messages(batch) if !batch.hook_committed => {
                self.keep_messages(&batch.messages, zone).await
            }
            PortEvent::UndecryptableMessage(lost) => {
                // A hidden one is a reaction or a vote, and the phone's own traffic is no message.
                if lost.decrypt_fail_mode == DecryptFailMode::Hide
                    || lost.info.category == MessageCategory::Peer
                {
                    return Ok(());
                }
                let (info, zone) = (lost.info.clone(), zone.clone());
                self.bring(move |tx| apply(tx, &told(&info, None), &zone))
                    .await
            }
            PortEvent::IncomingCall(call) => {
                let (call, zone) = (call.clone(), zone.clone());
                self.bring(move |tx| match &call.action {
                    CallAction::Terminate {
                        call_id,
                        call_creator,
                        duration: Some(seconds),
                        ..
                    } => {
                        Who::of(tx)?.lasted(call_id, call_creator, *seconds)?;
                        Ok(false)
                    }
                    _ => apply(tx, &rung(&call), &zone),
                })
                .await
            }
            PortEvent::GroupUpdate(update) => {
                let GroupNotificationAction::Subject { subject, .. } = update.action.as_ref()
                else {
                    return Ok(());
                };
                let (group, subject) = (update.group_jid.clone(), subject.clone());
                self.bring(move |tx| {
                    if !subject.is_empty() {
                        tx.wa
                            .rename_group(&chat_hash(tx.names(), &group), &subject)?;
                    }
                    Ok(false)
                })
                .await
            }
            PortEvent::ContactUpdate(update) => {
                let (address_of, action) = (update.jid.clone(), update.action.clone());
                self.bring(move |tx| {
                    let numbers = [address(&action.pn_jid), address(&action.lid_jid)];
                    let mut brought = Brought {
                        pairs: numbers
                            .into_iter()
                            .flatten()
                            .map(|other| (address_of.clone(), other))
                            .collect(),
                        ..Brought::default()
                    };
                    let name = given(&action.full_name).or_else(|| given(&action.first_name));
                    brought.names.extend(name.map(|name| Named {
                        address: address_of,
                        name,
                        replace: true,
                    }));
                    apply(tx, &brought, &TimeZone::UTC)
                })
                .await
            }
            _ => Ok(()),
        }
    }

    /// The linked id `linked` has turned out to be the number `number`'s: it stops waiting to be
    /// looked up, and what was kept under it becomes the number's.
    pub(crate) async fn resolved(&self, linked: &str, number: &str) -> anyhow::Result<()> {
        let pair = (Jid::new(linked, Server::Lid), Jid::new(number, Server::Pn));
        self.bring(move |tx| {
            tx.wa.drop_pending_lid(&chat_hash(tx.names(), &pair.0))?;
            let brought = Brought {
                pairs: vec![pair],
                ..Brought::default()
            };
            apply(tx, &brought, &TimeZone::UTC)
        })
        .await
    }
}

/// The port's hooks: what it hands brain is stored before it is acknowledged. An error keeps the
/// acknowledgement, or the receipt, from being sent.
pub(crate) struct Hooks {
    pub session: Arc<SessionStore>,
    pub events: UnboundedSender<Event>,
}

impl Hooks {
    fn done(&self, kept: anyhow::Result<()>) -> HookResult {
        if let Err(e) = &kept {
            let _ = self.events.send(Event::Failed(format!("{e:#}")));
        }
        kept?;
        Ok(())
    }
}

#[async_trait]
impl InboundDurabilityHook for Hooks {
    async fn on_messages(&self, _: Arc<Client>, batch: &[InboundMessage]) -> HookResult {
        let zone = TimeZone::system();
        self.done(self.session.keep_messages(batch, &zone).await)
    }
}

#[async_trait]
impl HistorySyncCaptureHook for Hooks {
    async fn on_history_sync(
        &self,
        _: Arc<Client>,
        _: &str,
        _: Option<wa::message::HistorySyncType>,
        compressed: &[u8],
    ) -> HookResult {
        let zone = TimeZone::system();
        self.done(self.session.keep_history(compressed, &zone).await)
    }
}
