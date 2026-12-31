//! A history chunk as brain's protocol: what the phone knows of who is who first, then each chat
//! and its messages, oldest first.

use crate::map::{self, Incoming, lid_pn, plain};
use brain_whatsapp_wire::proto::{self, ChatRef, Member};
use whatsapp_rust::Jid;
use whatsapp_rust::waproto::whatsapp as wa;

pub fn events(h: &wa::HistorySync, me: Option<&Jid>) -> Vec<proto::Event> {
    let mut out: Vec<proto::Event> = h
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|m| lid_pn(m.lid_jid.as_deref()?, m.pn_jid.as_deref()?))
        .collect();
    for c in &h.conversations {
        let is_group = c.id.ends_with("@g.us");
        let alt = if c.id.ends_with("@lid") {
            c.pn_jid.as_deref()
        } else {
            c.lid_jid.as_deref()
        };
        let chat = ChatRef {
            jid: plain(&c.id),
            alt: alt.filter(|_| !is_group).map(plain),
        };
        out.push(proto::Event::Chat {
            chat: chat.clone(),
            is_group,
            name: c.name.clone(),
            // A chunk without the list says nothing of who is in the group.
            members: (is_group && !c.participant.is_empty()).then(|| {
                c.participant
                    .iter()
                    .map(|p| Member {
                        jid: plain(&p.user_jid),
                        alt: None,
                        push_name: None,
                    })
                    .collect()
            }),
        });
        let mut messages: Vec<Incoming> = c
            .messages
            .iter()
            .filter_map(|m| Incoming::history(&chat, m.message.as_option()?, me))
            .collect();
        // The phone sends them newest first; reversed, a stable sort keeps a second's order.
        messages.reverse();
        messages.sort_by_key(|m| m.at_ms);
        out.extend(messages.iter().flat_map(|m| map::message(m, true)));
    }
    out
}
