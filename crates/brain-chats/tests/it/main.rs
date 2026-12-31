mod ingest;
mod search;
mod supervise;

use brain_whatsapp_wire::proto::{Body, ChatRef, Envelope, Event};

pub const PHONE: &str = "64215550101@s.whatsapp.net";
pub const LID: &str = "900000000001@lid";
pub const ME: &str = "64210000000@s.whatsapp.net";

pub fn at(jid: &str) -> ChatRef {
    ChatRef {
        jid: jid.into(),
        alt: None,
    }
}

pub fn said(chat: &str, id: &str, words: &str) -> Event {
    Event::Message {
        chat: at(chat),
        id: id.into(),
        sender: at(chat),
        from_me: false,
        at_ms: 1_700_000_000_000,
        push_name: Some("Sam Example".into()),
        body: Body::Text { text: words.into() },
        history: false,
    }
}

pub fn edit(chat: &str, id: &str, by: &str, words: &str, at_ms: i64) -> Event {
    Event::Edit {
        chat: at(chat),
        id: id.into(),
        sender: by.into(),
        text: words.into(),
        at_ms,
    }
}

pub fn revoke(chat: &str, id: &str, by: &str) -> Event {
    Event::Revoke {
        chat: at(chat),
        id: id.into(),
        sender: by.into(),
        author: None,
        at_ms: 1_700_000_001_000,
    }
}

pub fn numbered(from: u64, events: Vec<Event>) -> Vec<Envelope> {
    (from..)
        .zip(events)
        .map(|(seq, event)| Envelope { seq, event })
        .collect()
}
