use crate::map::{ANA, ANA_LID, GROUP, ME, ME_LID, chat, jid};
use brain_whatsapp::history;
use brain_whatsapp::map::{self, Incoming};
use brain_whatsapp_wire::proto::{Body, ChatRef, ConnState, Event as P, Member};
use whatsapp_rust::buffa::{Message as _, MessageField};
use whatsapp_rust::bytes::Bytes;
use whatsapp_rust::chrono::{TimeZone, Utc};
use whatsapp_rust::wacore::types::events::{Event, LazyHistorySync};
use whatsapp_rust::wacore::types::message::{MessageInfo, MessageSource};
use whatsapp_rust::waproto::whatsapp as wa;

fn text(t: &str) -> wa::Message {
    wa::Message {
        conversation: Some(t.into()),
        ..Default::default()
    }
}

fn web(
    chat: &str,
    id: &str,
    at_s: u64,
    from_me: bool,
    participant: Option<&str>,
) -> wa::WebMessageInfo {
    wa::WebMessageInfo {
        key: MessageField::some(wa::MessageKey {
            remote_jid: Some(chat.into()),
            from_me: Some(from_me),
            id: Some(id.into()),
            participant: participant.map(Into::into),
        }),
        message: MessageField::some(text(id)),
        message_timestamp: Some(at_s),
        push_name: (!from_me).then(|| "Ana".into()),
        ..Default::default()
    }
}

fn held(m: wa::WebMessageInfo) -> wa::HistorySyncMsg {
    wa::HistorySyncMsg {
        message: MessageField::some(m),
        ..Default::default()
    }
}

fn sync() -> wa::HistorySync {
    wa::HistorySync {
        phone_number_to_lid_mappings: vec![wa::PhoneNumberToLIDMapping {
            pn_jid: Some(ANA.into()),
            lid_jid: Some(ANA_LID.into()),
        }],
        conversations: vec![
            wa::Conversation {
                id: ANA_LID.into(),
                pn_jid: Some(ANA.into()),
                // Newest first, as the phone sends them.
                messages: vec![
                    held(web(ANA_LID, "B", 200, true, None)),
                    held(web(ANA_LID, "A", 100, false, None)),
                ],
                ..Default::default()
            },
            wa::Conversation {
                id: GROUP.into(),
                name: Some("Whanau".into()),
                participant: vec![
                    wa::GroupParticipant {
                        user_jid: ANA_LID.into(),
                        ..Default::default()
                    },
                    wa::GroupParticipant {
                        user_jid: ME_LID.into(),
                        ..Default::default()
                    },
                ],
                messages: vec![
                    held(web(GROUP, "H", 160, true, None)),
                    held(web(GROUP, "G", 150, false, Some(ANA_LID))),
                ],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn message(chat: ChatRef, id: &str, sender: ChatRef, from_me: bool, at_ms: i64) -> P {
    P::Message {
        chat,
        id: id.into(),
        sender,
        from_me,
        at_ms,
        push_name: (!from_me).then(|| "Ana".into()),
        body: Body::Text { text: id.into() },
        history: true,
    }
}

fn want() -> Vec<P> {
    let ana = ChatRef {
        jid: ANA_LID.into(),
        alt: Some(ANA.into()),
    };
    let pair = P::LidPn {
        lid: ANA_LID.into(),
        phone: ANA.into(),
    };
    vec![
        pair.clone(),
        P::Chat {
            chat: ana.clone(),
            is_group: false,
            name: None,
            members: None,
        },
        pair,
        message(ana.clone(), "A", ana.clone(), false, 100_000),
        message(ana, "B", chat(ME), true, 200_000),
        P::Chat {
            chat: chat(GROUP),
            is_group: true,
            name: Some("Whanau".into()),
            members: Some(vec![
                Member {
                    jid: ANA_LID.into(),
                    alt: None,
                    push_name: None,
                },
                Member {
                    jid: ME_LID.into(),
                    alt: None,
                    push_name: None,
                },
            ]),
        },
        message(chat(GROUP), "G", chat(ANA_LID), false, 150_000),
        message(chat(GROUP), "H", chat(ME), true, 160_000),
    ]
}

#[test]
fn history_maps_mappings_then_chats_then_messages_oldest_first() {
    assert_eq!(history::events(&sync(), Some(&jid(ME))), want());
}

/// A zlib stream of stored blocks, which every inflater reads.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(0xffff).peekable();
    while let Some(chunk) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        let len = chunk.len() as u16;
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend(((b << 16) | a).to_be_bytes());
    out
}

fn lazy_at(raw: &[u8], size: usize, progress: Option<u32>) -> Event {
    Event::HistorySync(Box::new(LazyHistorySync::new(
        Bytes::from(zlib(raw)),
        size,
        0,
        Some(1),
        progress,
    )))
}

fn lazy(raw: &[u8], size: usize) -> Event {
    lazy_at(raw, size, Some(40))
}

#[test]
fn a_history_sync_event_reports_progress_then_its_chats() {
    let raw = sync().encode_to_vec();
    let mut got = map::event(&lazy(&raw, raw.len()), Some(&jid(ME)));
    let syncing = P::State {
        state: ConnState::Syncing { progress: Some(40) },
    };
    assert_eq!(got.remove(0), syncing);
    assert_eq!(got, want());
    let junk = b"not a history sync";
    assert_eq!(
        map::event(&lazy(junk, junk.len()), Some(&jid(ME))),
        vec![syncing],
        "a chunk that won't decode still reports its progress"
    );
}

#[test]
fn a_history_chunk_without_progress_says_nothing_of_syncing() {
    let raw = sync().encode_to_vec();
    let got = map::event(&lazy_at(&raw, raw.len(), None), Some(&jid(ME)));
    assert_eq!(got, want());
}

#[test]
fn a_live_and_a_history_copy_of_one_message_map_alike() {
    let info = MessageInfo {
        source: MessageSource {
            chat: jid(ANA_LID),
            sender: jid(ANA_LID),
            sender_alt: Some(jid(ANA)),
            ..MessageSource::default()
        },
        id: "A".into(),
        push_name: "Ana".into(),
        timestamp: Utc.timestamp_millis_opt(100_000).unwrap(),
        ..MessageInfo::default()
    };
    let live = map::message(&Incoming::live(&info, &text("A")), false);
    let ana = ChatRef {
        jid: ANA_LID.into(),
        alt: Some(ANA.into()),
    };
    let copy = web(ANA_LID, "A", 100, false, None);
    let kept = map::message(
        &Incoming::history(&ana, &copy, Some(&jid(ME))).unwrap(),
        false,
    );
    assert_eq!(live, kept);
}

#[test]
fn messages_sent_in_one_second_keep_their_order() {
    let h = wa::HistorySync {
        conversations: vec![wa::Conversation {
            id: ANA.into(),
            messages: vec![
                held(web(ANA, "SECOND", 100, false, None)),
                held(web(ANA, "FIRST", 100, false, None)),
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let ids: Vec<String> = history::events(&h, Some(&jid(ME)))
        .into_iter()
        .filter_map(|e| match e {
            P::Message { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(
        ids,
        ["FIRST", "SECOND"],
        "the phone sends them newest first"
    );
}

#[test]
fn the_last_history_chunk_ends_the_sync() {
    let raw = wa::HistorySync::default().encode_to_vec();
    let got = map::event(&lazy_at(&raw, raw.len(), Some(100)), Some(&jid(ME)));
    assert_eq!(
        got.last(),
        Some(&P::State {
            state: ConnState::Connected
        })
    );
}

#[test]
fn a_group_without_its_members_keeps_the_ones_brain_knows() {
    let h = wa::HistorySync {
        conversations: vec![wa::Conversation {
            id: GROUP.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(matches!(
        &history::events(&h, Some(&jid(ME)))[..],
        [P::Chat { members: None, .. }]
    ));
}

#[test]
fn a_group_line_with_no_sender_is_left_out() {
    for participant in [None, Some("")] {
        let line = web(GROUP, "A", 100, false, participant);
        let group = chat(GROUP);
        assert!(Incoming::history(&group, &line, Some(&jid(ME))).is_none());
    }
}

#[test]
fn an_empty_participant_on_the_key_leaves_the_lines_own() {
    let mut line = web(GROUP, "A", 100, false, Some(""));
    line.participant = Some(ANA.into());
    let group = chat(GROUP);
    let got = Incoming::history(&group, &line, Some(&jid(ME))).expect("it has a sender");
    assert_eq!(got.sender, chat(ANA));
}

#[test]
fn a_history_copy_that_was_timed_is_not_kept() {
    let marks: [fn(&mut wa::WebMessageInfo); 3] = [
        |m| m.ephemeral_duration = Some(86_400),
        |m| m.ephemeral_start_timestamp = Some(100),
        |m| m.ephemeral_expiration_timestamp = Some(86_500),
    ];
    for mark in marks {
        let mut line = web(ANA, "quokkasecret", 100, false, None);
        mark(&mut line);
        let ana = chat(ANA);
        let copy = Incoming::history(&ana, &line, Some(&jid(ME))).unwrap();
        let got = map::message(&copy, true);
        assert!(matches!(&got[..], [P::Revoke { .. }]), "{got:?}");
    }
}

#[test]
fn a_hosted_lid_is_a_lid() {
    let hosted = ANA_LID.replace("@lid", "@hosted.lid");
    let h = wa::HistorySync {
        phone_number_to_lid_mappings: vec![wa::PhoneNumberToLIDMapping {
            pn_jid: Some(ANA.into()),
            lid_jid: Some(hosted.clone()),
        }],
        conversations: vec![wa::Conversation {
            id: hosted.clone(),
            pn_jid: Some(ANA.into()),
            ..Default::default()
        }],
        ..Default::default()
    };

    let out = history::events(&h, None);

    assert!(
        matches!(&out[0], P::LidPn { lid, phone } if *lid == hosted && phone == ANA),
        "{out:?}"
    );
    assert!(
        matches!(&out[1], P::Chat { chat, .. } if chat.alt.as_deref() == Some(ANA)),
        "{out:?}"
    );
}
