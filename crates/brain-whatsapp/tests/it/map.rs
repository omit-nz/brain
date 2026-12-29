use brain_whatsapp::client;
use brain_whatsapp::map::{self, Incoming};
use brain_whatsapp_wire::proto::{
    Body, ChatRef, ConnState, DownloadKind, Event as P, MediaKind, MediaRef, ReceiptKind,
};
use std::sync::Arc;
use std::time::Duration;
use whatsapp_rust::Jid;
use whatsapp_rust::chrono::{TimeZone, Utc};
use whatsapp_rust::download::MediaType;
use whatsapp_rust::wacore::net::DisconnectReason;
use whatsapp_rust::wacore::types::events::{
    BatchOrigin, ClientOutdated, ConnectFailure, ConnectFailureReason, Connected,
    ContactNumberChanged, Disconnected, Event, InboundMessage, LoggedOut, MessageBatch,
    PairSuccess, PairingQrCode, PairingQrCodesExhausted, QrScannedWithoutMultidevice, Receipt,
    StreamReplaced, TempBanReason, TemporaryBan,
};
use whatsapp_rust::wacore::types::message::{EditAttribute, MessageInfo, MessageSource};
use whatsapp_rust::wacore::types::presence::ReceiptType;
use whatsapp_rust::waproto::buffa::MessageField;
use whatsapp_rust::waproto::whatsapp as wa;

pub const ME: &str = "64210000000@s.whatsapp.net";
pub const ME_LID: &str = "900000000000001@lid";
pub const ANA: &str = "64211111111@s.whatsapp.net";
pub const ANA_LID: &str = "900000000000002@lid";
pub const GROUP: &str = "120363000000000001@g.us";

pub fn jid(s: &str) -> Jid {
    s.parse().unwrap()
}

pub fn chat(s: &str) -> ChatRef {
    ChatRef {
        jid: s.into(),
        alt: None,
    }
}

fn me() -> Jid {
    jid(ME)
}

/// A live message from Ana in her 1:1 chat, addressed by her LID with her phone as the alt.
fn from_ana(id: &str) -> MessageInfo {
    MessageInfo {
        source: MessageSource {
            chat: jid(ANA_LID),
            sender: jid(ANA_LID),
            sender_alt: Some(jid(ANA)),
            ..MessageSource::default()
        },
        id: id.into(),
        push_name: "Ana".into(),
        timestamp: Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        ..MessageInfo::default()
    }
}

fn text(t: &str) -> wa::Message {
    wa::Message {
        conversation: Some(t.into()),
        ..Default::default()
    }
}

/// The body of the one `Message` a mapping gave.
fn body(events: &[P]) -> &Body {
    match events.iter().find(|e| matches!(e, P::Message { .. })) {
        Some(P::Message { body, .. }) => body,
        other => panic!("no message: {other:?}"),
    }
}

fn live(info: &MessageInfo, m: &wa::Message) -> Vec<P> {
    map::message(&Incoming::live(info, m), false)
}

#[test]
fn qr_pair_connected_offline_logged_out_and_banned_map_to_states() {
    let me = me();
    let state = |e: Event| map::event(&e, Some(&me));
    let s = |state: ConnState| vec![P::State { state }];
    assert_eq!(
        state(Event::PairingQrCode(
            PairingQrCode::builder()
                .code("2@zq-code".to_string())
                .timeout(Duration::from_secs(20))
                .build()
        )),
        s(ConnState::Qr {
            code: "2@zq-code".into()
        })
    );
    assert_eq!(
        state(Event::PairSuccess(
            PairSuccess::builder()
                .id(jid(ME))
                .lid(jid(ME_LID))
                .business_name(String::new())
                .platform(String::new())
                .build()
        )),
        vec![
            P::Paired { jid: ME.into() },
            P::LidPn {
                lid: ME_LID.into(),
                phone: ME.into()
            }
        ]
    );
    assert_eq!(
        state(Event::Connected(Connected::builder().build())),
        vec![
            P::Paired { jid: ME.into() },
            P::State {
                state: ConnState::Connected
            }
        ],
        "each connection names the linked account, so a store that lost it learns it again"
    );
    assert_eq!(
        map::event(&Event::Connected(Connected::builder().build()), None),
        s(ConnState::Connected)
    );
    assert_eq!(
        state(Event::Disconnected(
            Disconnected::builder()
                .reason(DisconnectReason::StreamEnded)
                .build()
        )),
        s(ConnState::Offline)
    );
    let logged_out = |reason| {
        state(Event::LoggedOut(
            LoggedOut::builder().on_connect(true).reason(reason).build(),
        ))
    };
    assert_eq!(
        logged_out(ConnectFailureReason::LoggedOut),
        s(ConnState::LoggedOut {
            reason: "logged-out".into()
        })
    );
    assert_eq!(
        logged_out(ConnectFailureReason::AccountLocked),
        s(ConnState::LoggedOut {
            reason: "locked".into()
        })
    );
    assert_eq!(
        state(Event::TemporaryBan(
            TemporaryBan::builder()
                .code(TempBanReason::SentToTooManyPeople)
                .expire(whatsapp_rust::chrono::Duration::seconds(3600))
                .build()
        )),
        s(ConnState::Banned { for_ms: 3_600_000 })
    );
}

#[test]
fn a_replaced_stream_maps_to_logged_out() {
    assert_eq!(
        map::event(
            &Event::StreamReplaced(StreamReplaced::builder().build()),
            Some(&me())
        ),
        vec![P::State {
            state: ConnState::LoggedOut {
                reason: "replaced".into()
            }
        }]
    );
}

#[test]
fn a_text_a_voice_note_and_an_image_map_with_their_refs() {
    let info = from_ana("3EB0TEXT");
    let got = live(&info, &text("kia ora"));
    assert_eq!(
        got.last().unwrap(),
        &P::Message {
            chat: ChatRef {
                jid: ANA_LID.into(),
                alt: Some(ANA.into())
            },
            id: "3EB0TEXT".into(),
            sender: ChatRef {
                jid: ANA_LID.into(),
                alt: Some(ANA.into())
            },
            from_me: false,
            at_ms: 1_700_000_000_000,
            push_name: Some("Ana".into()),
            body: Body::Text {
                text: "kia ora".into()
            },
            history: false,
        }
    );
    let extended = wa::Message {
        extended_text_message: MessageField::some(wa::message::ExtendedTextMessage {
            text: Some("see you at 3".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        body(&live(&info, &extended)),
        &Body::Text {
            text: "see you at 3".into()
        }
    );
    let voice = wa::Message {
        audio_message: MessageField::some(wa::message::AudioMessage {
            ptt: Some(true),
            seconds: Some(12),
            direct_path: Some("/v/t62/voice".into()),
            media_key: Some(vec![1, 2, 3]),
            file_sha256: Some(vec![4, 5]),
            file_enc_sha256: Some(vec![6]),
            file_length: Some(2048),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        body(&live(&info, &voice)),
        &Body::Voice {
            seconds: 12,
            media: Some(MediaRef {
                direct_path: "/v/t62/voice".into(),
                media_key: "AQID".into(),
                file_sha256: "BAU=".into(),
                file_enc_sha256: "Bg==".into(),
                file_length: 2048,
            })
        }
    );
    let image = wa::Message {
        image_message: MessageField::some(wa::message::ImageMessage {
            caption: Some("the view".into()),
            direct_path: Some("/v/t62/image".into()),
            media_key: Some(vec![1]),
            file_sha256: Some(vec![2]),
            file_enc_sha256: Some(vec![3]),
            file_length: Some(10),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        body(&live(&info, &image)),
        &Body::Media {
            kind: MediaKind::Image,
            caption: Some("the view".into()),
            name: None,
            media: Some(MediaRef {
                direct_path: "/v/t62/image".into(),
                media_key: "AQ==".into(),
                file_sha256: "Ag==".into(),
                file_enc_sha256: "Aw==".into(),
                file_length: 10,
            })
        }
    );
    let tape = wa::Message {
        audio_message: MessageField::some(wa::message::AudioMessage {
            seconds: Some(200),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        body(&live(&info, &tape)),
        &Body::Voice {
            seconds: 200,
            media: None
        },
        "an audio file that isn't push-to-talk keeps its length as a voice note"
    );
    let document = wa::Message {
        document_message: MessageField::some(wa::message::DocumentMessage {
            file_name: Some("quote.pdf".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        body(&live(&info, &document)),
        &Body::Media {
            kind: MediaKind::Document,
            caption: None,
            name: Some("quote.pdf".into()),
            media: None,
        },
        "a reference without its keys is none"
    );
}

#[test]
fn an_edit_a_revoke_and_a_reaction_map() {
    let info = from_ana("3EB0EVENT");
    let ana = ChatRef {
        jid: ANA_LID.into(),
        alt: Some(ANA.into()),
    };
    let key = |id: &str| {
        MessageField::some(wa::MessageKey {
            remote_jid: Some(ANA_LID.into()),
            id: Some(id.into()),
            ..Default::default()
        })
    };
    let protocol = |p: wa::message::ProtocolMessage| wa::Message {
        protocol_message: MessageField::some(p),
        ..Default::default()
    };
    let edit = protocol(wa::message::ProtocolMessage {
        key: key("3EB0FIRST"),
        r#type: Some(wa::message::protocol_message::Type::MESSAGE_EDIT),
        edited_message: MessageField::some(text("kia ora koe")),
        timestamp_ms: Some(1_700_000_100_000),
        ..Default::default()
    });
    assert_eq!(
        live(&info, &edit).last().unwrap(),
        &P::Edit {
            chat: ana.clone(),
            id: "3EB0FIRST".into(),
            sender: ANA_LID.into(),
            text: "kia ora koe".into(),
            at_ms: 1_700_000_100_000,
        }
    );
    let wrapped = wa::Message {
        edited_message: MessageField::some(wa::message::FutureProofMessage {
            message: MessageField::some(edit.clone()),
        }),
        ..Default::default()
    };
    assert_eq!(
        live(&info, &wrapped),
        live(&info, &edit),
        "an edit arrives wrapped too"
    );
    let revoke = protocol(wa::message::ProtocolMessage {
        key: key("3EB0FIRST"),
        r#type: Some(wa::message::protocol_message::Type::REVOKE),
        ..Default::default()
    });
    assert_eq!(
        live(&info, &revoke).last().unwrap(),
        &P::Revoke {
            chat: ana.clone(),
            id: "3EB0FIRST".into(),
            sender: ANA_LID.into(),
            author: None,
            at_ms: 1_700_000_000_000,
        }
    );
    let react = |emoji: &str| wa::Message {
        reaction_message: MessageField::some(wa::message::ReactionMessage {
            key: key("3EB0FIRST"),
            text: Some(emoji.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        live(&info, &react("👍")).last().unwrap(),
        &P::Reaction {
            chat: ana.clone(),
            id: "3EB0FIRST".into(),
            sender: ANA_LID.into(),
            emoji: Some("👍".into()),
        }
    );
    assert_eq!(
        live(&info, &react("")).last().unwrap(),
        &P::Reaction {
            chat: ana,
            id: "3EB0FIRST".into(),
            sender: ANA_LID.into(),
            emoji: None,
        },
        "an empty emoji takes the reaction back"
    );
}

#[test]
fn sender_alt_reports_a_lid_pair_first() {
    let got = live(&from_ana("3EB0A"), &text("hi"));
    assert_eq!(
        got[0],
        P::LidPn {
            lid: ANA_LID.into(),
            phone: ANA.into()
        }
    );
    assert!(matches!(got[1], P::Message { .. }));
    let mut by_phone = from_ana("3EB0B");
    by_phone.source.sender = jid(ANA);
    by_phone.source.chat = jid(ANA);
    by_phone.source.sender_alt = Some(jid(ANA_LID));
    assert_eq!(
        live(&by_phone, &text("hi"))[0],
        P::LidPn {
            lid: ANA_LID.into(),
            phone: ANA.into()
        },
        "the pair reads the same whichever side the message names"
    );
    let mut alone = from_ana("3EB0C");
    alone.source.sender_alt = None;
    assert_eq!(live(&alone, &text("hi")).len(), 1, "no alt, no pair");
}

#[test]
fn receipts_keep_four_kinds() {
    let receipt_in = |source: MessageSource, kind: ReceiptType| {
        map::event(
            &Event::Receipt(
                Receipt::builder()
                    .source(source)
                    .message_ids(vec!["3EB0A".to_string(), "3EB0B".to_string()])
                    .timestamp(Utc.timestamp_millis_opt(1_700_000_000_000).unwrap())
                    .r#type(kind)
                    .offline(false)
                    .build(),
            ),
            Some(&me()),
        )
    };
    let receipt = |kind| {
        receipt_in(
            MessageSource {
                chat: jid(ANA),
                sender: jid(ANA),
                ..MessageSource::default()
            },
            kind,
        )
    };
    let in_group = receipt_in(
        MessageSource {
            chat: jid(GROUP),
            sender: jid(ANA_LID),
            is_group: true,
            ..MessageSource::default()
        },
        ReceiptType::Read,
    );
    assert!(
        matches!(&in_group[..], [P::Receipt { chat: c, .. }] if *c == chat(GROUP)),
        "a group's receipt is filed under the group, not the member: {in_group:?}"
    );
    for (kind, want) in [
        (ReceiptType::Sent, ReceiptKind::Sent),
        (ReceiptType::Delivered, ReceiptKind::Delivered),
        (ReceiptType::Read, ReceiptKind::Read),
        (ReceiptType::Played, ReceiptKind::Played),
    ] {
        assert_eq!(
            receipt(kind),
            vec![P::Receipt {
                chat: chat(ANA),
                ids: vec!["3EB0A".into(), "3EB0B".into()],
                kind: want,
                at_ms: 1_700_000_000_000,
            }]
        );
    }
    for other in [
        ReceiptType::ReadSelf,
        ReceiptType::PlayedSelf,
        ReceiptType::Retry,
        ReceiptType::Sender,
    ] {
        assert!(receipt(other).is_empty());
    }
}

#[test]
fn a_number_change_maps() {
    let changed = ContactNumberChanged::builder()
        .old_jid(jid(ANA))
        .new_jid(jid("64212222222@s.whatsapp.net"))
        .maybe_old_lid(Some(jid(ANA_LID)))
        .maybe_new_lid(Some(jid(ANA_LID)))
        .timestamp(Utc.timestamp_millis_opt(1_700_000_000_000).unwrap())
        .build();
    assert_eq!(
        map::event(&Event::ContactNumberChanged(changed), Some(&me())),
        vec![P::NumberChanged {
            old: ANA.into(),
            new: "64212222222@s.whatsapp.net".into(),
            new_lid: Some(ANA_LID.into()),
        }]
    );
}

#[test]
fn a_batch_maps_each_message_in_order() {
    let inbound = |id: &str| {
        InboundMessage::builder()
            .message(Arc::new(text(id)))
            .info(Arc::new(from_ana(id)))
            .build()
    };
    let batch = MessageBatch::builder()
        .messages(vec![inbound("3EB0A"), inbound("3EB0B")].into())
        .origin(BatchOrigin::OfflineDrain)
        .hook_committed(false)
        .build();
    let ids: Vec<String> = map::event(&Event::Messages(batch), Some(&me()))
        .into_iter()
        .filter_map(|e| match e {
            P::Message { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["3EB0A", "3EB0B"]);
}

#[test]
fn an_unknown_event_maps_to_nothing() {
    let e = Event::Messages(
        MessageBatch::builder()
            .messages(Vec::new().into())
            .origin(BatchOrigin::Live)
            .hook_committed(false)
            .build(),
    );
    assert!(map::event(&e, Some(&me())).is_empty());
    assert!(
        map::event(
            &Event::QrScannedWithoutMultidevice(QrScannedWithoutMultidevice::builder().build()),
            Some(&me())
        )
        .is_empty(),
        "an event brain has no use for maps to nothing"
    );
    let protocol_only = wa::Message {
        protocol_message: MessageField::some(wa::message::ProtocolMessage {
            r#type: Some(wa::message::protocol_message::Type::EPHEMERAL_SETTING),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut alone = from_ana("3EB0X");
    alone.source.sender_alt = None;
    assert!(
        live(&alone, &protocol_only).is_empty(),
        "a message brain can't show maps to nothing"
    );
}

#[test]
fn a_media_ref_round_trips_into_the_library_params() {
    let voice = wa::Message {
        audio_message: MessageField::some(wa::message::AudioMessage {
            ptt: Some(true),
            direct_path: Some("/v/t62/voice".into()),
            media_key: Some(vec![1, 2, 3]),
            file_sha256: Some(vec![4, 5]),
            file_enc_sha256: Some(vec![6]),
            file_length: Some(2048),
            ..Default::default()
        }),
        ..Default::default()
    };
    let Body::Voice {
        media: Some(media), ..
    } = body(&live(&from_ana("3EB0V"), &voice)).clone()
    else {
        panic!("a voice note with its ref")
    };
    let p = client::params(DownloadKind::Voice, &media).unwrap();
    assert_eq!(
        (
            p.direct_path.as_str(),
            p.media_key.as_deref(),
            p.file_sha256.as_slice(),
            p.file_enc_sha256.as_deref(),
            p.file_length
        ),
        (
            "/v/t62/voice",
            Some(&[1u8, 2, 3][..]),
            &[4u8, 5][..],
            Some(&[6u8][..]),
            2048
        )
    );
    assert!(matches!(p.media_type, MediaType::Audio));
    let broken = MediaRef {
        media_key: "not base64!".into(),
        ..media
    };
    assert!(
        client::params(DownloadKind::Voice, &broken).is_none(),
        "a ref that doesn't decode is never fetched"
    );
}

#[test]
fn my_own_line_and_a_group_line_take_their_chat_and_sender() {
    let own = MessageInfo {
        source: MessageSource {
            chat: jid(ANA),
            sender: jid(ME),
            is_from_me: true,
            sender_alt: Some(jid(ME_LID)),
            recipient: Some(jid(ANA)),
            ..MessageSource::default()
        },
        id: "3EB0MINE".into(),
        timestamp: Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        ..MessageInfo::default()
    };
    let got = live(&own, &text("on my way"));
    assert_eq!(
        got,
        vec![
            P::LidPn {
                lid: ME_LID.into(),
                phone: ME.into()
            },
            P::Message {
                chat: chat(ANA),
                id: "3EB0MINE".into(),
                sender: ChatRef {
                    jid: ME.into(),
                    alt: Some(ME_LID.into())
                },
                from_me: true,
                at_ms: 1_700_000_000_000,
                push_name: None,
                body: Body::Text {
                    text: "on my way".into()
                },
                history: false,
            }
        ],
        "The own alt is never the chat's"
    );
    let group = MessageInfo {
        source: MessageSource {
            chat: jid(GROUP),
            sender: jid(ANA_LID),
            sender_alt: Some(jid(ANA)),
            is_group: true,
            ..MessageSource::default()
        },
        id: "3EB0GROUP".into(),
        push_name: "Ana".into(),
        timestamp: Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        ..MessageInfo::default()
    };
    match live(&group, &text("hi all")).last().unwrap() {
        P::Message {
            chat: c,
            sender,
            from_me,
            ..
        } => {
            assert_eq!(c, &chat(GROUP), "a group has no other address");
            assert_eq!(
                sender,
                &ChatRef {
                    jid: ANA_LID.into(),
                    alt: Some(ANA.into())
                }
            );
            assert!(!from_me);
        }
        other => panic!("no message: {other:?}"),
    }
}

#[test]
fn a_dead_reference_is_gone_and_anything_else_may_yet_work() {
    use brain_whatsapp::Fetch;
    use whatsapp_rust::anyhow::Error;
    use whatsapp_rust::http::HttpStatusError;
    let status = |status| Error::new(HttpStatusError { status }).context("download");
    assert_eq!(client::failure(&status(404)), Fetch::Gone);
    assert_eq!(client::failure(&status(410)), Fetch::Gone);
    assert_eq!(client::failure(&status(500)), Fetch::Failed);
    assert_eq!(
        client::failure(&whatsapp_rust::anyhow::anyhow!("connection reset")),
        Fetch::Failed
    );
}

#[test]
fn a_status_post_maps_to_nothing() {
    let mut status = from_ana("3EB0STATUS");
    status.source.chat = jid("status@broadcast");
    assert!(
        live(&status, &text("my holiday")).is_empty(),
        "a status is not a chat"
    );
}

#[test]
fn a_batch_the_durability_hook_stored_maps_to_nothing() {
    let batch = MessageBatch::builder()
        .messages(
            vec![
                InboundMessage::builder()
                    .message(Arc::new(text("A")))
                    .info(Arc::new(from_ana("A")))
                    .build(),
            ]
            .into(),
        )
        .origin(BatchOrigin::Live)
        .hook_committed(true)
        .build();
    assert!(
        map::event(&Event::Messages(batch), Some(&me())).is_empty(),
        "the hook already spooled it"
    );
}

#[test]
fn an_outdated_client_and_a_failed_connection_map_to_refused() {
    let refused = |reason: &str| {
        vec![P::State {
            state: ConnState::Refused {
                reason: reason.into(),
            },
        }]
    };
    let outdated = Event::ClientOutdated(ClientOutdated::builder().build());
    assert_eq!(map::event(&outdated, None), refused("outdated"));
    let failed = |reason| {
        map::event(
            &Event::ConnectFailure(ConnectFailure::builder().reason(reason).build()),
            None,
        )
    };
    assert_eq!(
        failed(ConnectFailureReason::BadUserAgent),
        refused("failed")
    );
    for retried in [
        ConnectFailureReason::ServiceUnavailable,
        ConnectFailureReason::InternalServerError,
    ] {
        assert!(failed(retried).is_empty(), "the library asks again");
    }
}

#[test]
fn used_up_link_codes_map_to_offline() {
    let used_up = Event::PairingQrCodesExhausted(
        PairingQrCodesExhausted::builder()
            .disconnected(true)
            .build(),
    );
    assert_eq!(
        map::event(&used_up, None),
        vec![P::State {
            state: ConnState::Offline
        }]
    );
}

/// A delete of `author`'s message in the group, as Ana sends it.
fn group_delete(edit: EditAttribute, author: &str) -> Vec<P> {
    delete_in(GROUP, false, edit, author)
}

fn delete_in(chat: &str, own: bool, edit: EditAttribute, author: &str) -> Vec<P> {
    let mut info = from_ana("3EB0DEL");
    info.source.chat = jid(chat);
    info.source.is_group = chat == GROUP;
    info.edit = edit;
    let m = wa::Message {
        protocol_message: MessageField::some(wa::message::ProtocolMessage {
            key: MessageField::some(wa::MessageKey {
                remote_jid: Some(chat.into()),
                from_me: Some(own),
                id: Some("3EB0FIRST".into()),
                participant: Some(author.into()),
            }),
            r#type: Some(wa::message::protocol_message::Type::REVOKE),
            ..Default::default()
        }),
        ..Default::default()
    };
    live(&info, &m)
}

fn author_of(events: &[P]) -> Option<&str> {
    match events.last() {
        Some(P::Revoke { author, .. }) => author.as_deref(),
        other => panic!("no delete: {other:?}"),
    }
}

#[test]
fn an_admins_delete_names_the_author() {
    let device = "900000000000003:4@lid";
    let got = group_delete(EditAttribute::AdminRevoke, device);
    assert_eq!(author_of(&got), Some("900000000000003@lid"));
}

#[test]
fn a_delete_that_is_not_an_admins_names_no_author() {
    let member = "900000000000003@lid";
    let got = group_delete(EditAttribute::SenderRevoke, member);
    assert_eq!(author_of(&got), None);
    let admin = EditAttribute::AdminRevoke;
    let own = delete_in(GROUP, true, admin.clone(), member);
    assert_eq!(
        author_of(&own),
        None,
        "an admin's own line is theirs already"
    );
    let direct = delete_in(ANA_LID, false, admin, member);
    assert_eq!(author_of(&direct), None, "a 1:1 chat has no admin");
}

#[test]
fn an_admins_delete_with_an_empty_participant_names_no_author() {
    let got = group_delete(EditAttribute::AdminRevoke, "");
    assert_eq!(author_of(&got), None);
}

#[test]
fn a_caption_edit_maps_to_an_edit() {
    let caption = Some("kia ora koe".to_string());
    for edited in [
        wa::Message {
            image_message: MessageField::some(wa::message::ImageMessage {
                caption: caption.clone(),
                ..Default::default()
            }),
            ..Default::default()
        },
        wa::Message {
            video_message: MessageField::some(wa::message::VideoMessage {
                caption: caption.clone(),
                ..Default::default()
            }),
            ..Default::default()
        },
        wa::Message {
            document_message: MessageField::some(wa::message::DocumentMessage {
                caption: caption.clone(),
                ..Default::default()
            }),
            ..Default::default()
        },
    ] {
        let m = wa::Message {
            protocol_message: MessageField::some(wa::message::ProtocolMessage {
                key: MessageField::some(wa::MessageKey {
                    id: Some("3EB0FIRST".into()),
                    ..Default::default()
                }),
                r#type: Some(wa::message::protocol_message::Type::MESSAGE_EDIT),
                edited_message: MessageField::some(edited),
                ..Default::default()
            }),
            ..Default::default()
        };
        match live(&from_ana("3EB0E"), &m).last() {
            Some(P::Edit { text, .. }) => assert_eq!(text, "kia ora koe"),
            other => panic!("no edit: {other:?}"),
        }
    }
}

fn timed(t: &str) -> wa::Message {
    wa::Message {
        extended_text_message: MessageField::some(wa::message::ExtendedTextMessage {
            text: Some(t.into()),
            context_info: MessageField::some(wa::ContextInfo {
                expiration: Some(86_400),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn wrapped(m: wa::Message) -> MessageField<wa::message::FutureProofMessage> {
    MessageField::some(wa::message::FutureProofMessage {
        message: MessageField::some(m),
    })
}

fn ephemeral(m: wa::Message) -> wa::Message {
    wa::Message {
        ephemeral_message: wrapped(m),
        ..Default::default()
    }
}

fn edited(m: wa::Message) -> wa::Message {
    wa::Message {
        edited_message: wrapped(m),
        ..Default::default()
    }
}

/// No event may carry `word`, whatever its kind.
fn carries(events: &[P], word: &str) -> bool {
    format!("{events:?}").contains(word)
}

#[test]
fn a_disappearing_message_maps_to_its_pair_and_a_delete() {
    let pair = P::LidPn {
        lid: ANA_LID.into(),
        phone: ANA.into(),
    };
    let delete = P::Revoke {
        chat: ChatRef {
            jid: ANA_LID.into(),
            alt: Some(ANA.into()),
        },
        id: "3EB0GONE".into(),
        sender: ANA_LID.into(),
        author: None,
        at_ms: 1_700_000_000_000,
    };
    let own_device = wa::Message {
        device_sent_message: MessageField::some(wa::message::DeviceSentMessage {
            message: MessageField::some(ephemeral(text("quokkasecret"))),
            ..Default::default()
        }),
        ..Default::default()
    };
    let view_once = wa::Message {
        view_once_message_v2: wrapped(wa::Message {
            image_message: MessageField::some(wa::message::ImageMessage {
                caption: Some("quokkasecret".into()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let own_view_once = wa::Message {
        device_sent_message: MessageField::some(wa::message::DeviceSentMessage {
            message: MessageField::some(view_once.clone()),
            ..Default::default()
        }),
        ..Default::default()
    };
    for (what, m) in [
        ("own device view once", own_view_once),
        ("wrapper", ephemeral(text("quokkasecret"))),
        ("expiration", timed("quokkasecret")),
        (
            "wrapper under an edit",
            edited(ephemeral(text("quokkasecret"))),
        ),
        ("own device", own_device),
        ("view once", view_once),
    ] {
        assert_eq!(
            live(&from_ana("3EB0GONE"), &m),
            [pair.clone(), delete.clone()],
            "{what}"
        );
    }
    let mut info = from_ana("3EB0GONE");
    info.ephemeral_expiration = Some(86_400);
    assert_eq!(
        live(&info, &text("quokkasecret")),
        [pair, delete],
        "the envelope alone says it"
    );
}

#[test]
fn an_edit_of_a_disappearing_message_carries_no_words() {
    let edit = |edited| wa::Message {
        protocol_message: MessageField::some(wa::message::ProtocolMessage {
            key: MessageField::some(wa::MessageKey {
                id: Some("3EB0GONE".into()),
                ..Default::default()
            }),
            r#type: Some(wa::message::protocol_message::Type::MESSAGE_EDIT),
            edited_message: MessageField::some(edited),
            ..Default::default()
        }),
        ..Default::default()
    };
    // The old words go too: a delete of the edited message, by the one who edited it.
    let want = [
        P::LidPn {
            lid: ANA_LID.into(),
            phone: ANA.into(),
        },
        P::Revoke {
            chat: ChatRef {
                jid: ANA_LID.into(),
                alt: Some(ANA.into()),
            },
            id: "3EB0GONE".into(),
            sender: ANA_LID.into(),
            author: None,
            at_ms: 1_700_000_000_000,
        },
    ];
    for (what, m) in [
        ("the edit is wrapped", ephemeral(edit(text("quokkasecret")))),
        ("its new words are timed", edit(timed("quokkasecret"))),
        (
            "its new words are wrapped",
            edit(ephemeral(text("quokkasecret"))),
        ),
        (
            "its new words are wrapped under an edit",
            edit(edited(ephemeral(text("quokkasecret")))),
        ),
        (
            "its new words are view once under an edit",
            edit(edited(wa::Message {
                view_once_message_v2: wrapped(text("quokkasecret")),
                ..Default::default()
            })),
        ),
    ] {
        assert_eq!(live(&from_ana("3EB0E"), &m), want, "{what}");
    }
    let mut info = from_ana("3EB0E");
    info.ephemeral_expiration = Some(86_400);
    assert_eq!(
        live(&info, &edit(text("quokkasecret"))),
        want,
        "the envelope alone says it"
    );
}

#[test]
fn a_reply_carries_none_of_what_it_quotes() {
    let reply = wa::Message {
        extended_text_message: MessageField::some(wa::message::ExtendedTextMessage {
            text: Some("sounds good".into()),
            context_info: MessageField::some(wa::ContextInfo {
                quoted_message: MessageField::some(ephemeral(timed("quokkasecret"))),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let got = live(&from_ana("3EB0R"), &reply);
    assert!(carries(&got, "sounds good") && !carries(&got, "quokkasecret"));
}
