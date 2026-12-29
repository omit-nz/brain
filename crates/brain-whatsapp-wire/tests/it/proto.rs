use brain_whatsapp_wire::line::{LineError, MAX_LINE, decode, encode};
use brain_whatsapp_wire::proto::*;

fn chat() -> ChatRef {
    ChatRef {
        jid: "6421555@s.whatsapp.net".into(),
        alt: Some("123@lid".into()),
    }
}

fn media() -> MediaRef {
    MediaRef {
        direct_path: "/v/t62.7117-24/abc".into(),
        media_key: "a2V5".into(),
        file_sha256: "c2hh".into(),
        file_enc_sha256: "ZW5j".into(),
        file_length: 4096,
    }
}

fn events() -> Vec<Event> {
    vec![
        Event::State {
            state: ConnState::Qr { code: "2@x".into() },
        },
        Event::State {
            state: ConnState::Pairing,
        },
        Event::State {
            state: ConnState::Connected,
        },
        Event::State {
            state: ConnState::Syncing { progress: Some(40) },
        },
        Event::State {
            state: ConnState::Offline,
        },
        Event::State {
            state: ConnState::LoggedOut {
                reason: "replaced".into(),
            },
        },
        Event::State {
            state: ConnState::Banned { for_ms: 3_600_000 },
        },
        Event::Paired {
            jid: "6420000@s.whatsapp.net".into(),
        },
        Event::Chat {
            chat: chat(),
            is_group: false,
            name: None,
            members: Some(vec![Member {
                jid: "6421555@s.whatsapp.net".into(),
                alt: None,
                push_name: Some("Sam".into()),
            }]),
        },
        Event::Message {
            chat: chat(),
            id: "M1".into(),
            sender: chat(),
            from_me: false,
            at_ms: 1_000,
            push_name: Some("Sam".into()),
            body: Body::Text {
                text: "kia ora".into(),
            },
            history: true,
        },
        Event::Message {
            chat: chat(),
            id: "M2".into(),
            sender: chat(),
            from_me: false,
            at_ms: 2_000,
            push_name: None,
            body: Body::Voice {
                seconds: 42,
                media: Some(media()),
            },
            history: false,
        },
        Event::Message {
            chat: chat(),
            id: "M3".into(),
            sender: chat(),
            from_me: true,
            at_ms: 3_000,
            push_name: None,
            body: Body::Media {
                kind: MediaKind::Document,
                caption: Some("the brief".into()),
                name: Some("brief.pdf".into()),
                media: None,
            },
            history: false,
        },
        Event::Edit {
            chat: chat(),
            id: "M1".into(),
            sender: "64211111111@s.whatsapp.net".into(),
            text: "kia ora koe".into(),
            at_ms: 4_000,
        },
        Event::Revoke {
            chat: chat(),
            id: "M1".into(),
            sender: "64211111111@s.whatsapp.net".into(),
            author: None,
            at_ms: 5_000,
        },
        Event::Reaction {
            chat: chat(),
            id: "M1".into(),
            sender: "123@lid".into(),
            emoji: Some("👍".into()),
        },
        Event::Receipt {
            chat: chat(),
            ids: vec!["M1".into()],
            kind: ReceiptKind::Read,
            at_ms: 6_000,
        },
        Event::LidPn {
            lid: "123@lid".into(),
            phone: "6421555@s.whatsapp.net".into(),
        },
        Event::NumberChanged {
            old: "6421555@s.whatsapp.net".into(),
            new: "6421666@s.whatsapp.net".into(),
            new_lid: None,
        },
        Event::MediaReady {
            chat_id: "4f9c8a52-6a1e-4f43-9d1c-2b7f0c1d9e11".into(),
            id: "M2".into(),
            path: "media/c/M2.ogg".into(),
            bytes: 4096,
        },
        Event::MediaFailed {
            chat_id: "4f9c8a52-6a1e-4f43-9d1c-2b7f0c1d9e11".into(),
            id: "M3".into(),
            gone: true,
        },
        Event::Lost { since: 3 },
    ]
}

fn commands() -> Vec<Command> {
    vec![
        Command::Hello { acked: 40 },
        Command::Ack { seq: 41 },
        Command::Unlink,
        Command::Download {
            chat_id: "4f9c8a52-6a1e-4f43-9d1c-2b7f0c1d9e11".into(),
            id: "M2".into(),
            kind: DownloadKind::Voice,
            media: media(),
        },
    ]
}

#[test]
fn every_event_round_trips_through_a_line() {
    for (n, event) in events().into_iter().enumerate() {
        let e = Envelope {
            seq: n as u64 + 1,
            event,
        };
        let line = encode(&e);
        assert_eq!(line.last(), Some(&b'\n'));
        assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
        assert_eq!(decode::<Envelope>(&line).unwrap(), e);
    }
    for c in commands() {
        assert_eq!(decode::<Command>(&encode(&c)).unwrap(), c);
    }
}

#[test]
fn receipt_kinds_order_as_a_message_progresses() {
    assert!(ReceiptKind::Sent < ReceiptKind::Delivered);
    assert!(ReceiptKind::Delivered < ReceiptKind::Read);
    assert!(ReceiptKind::Read < ReceiptKind::Played);
}

#[test]
fn a_line_over_the_cap_is_refused() {
    let mut line = vec![b' '; MAX_LINE + 1];
    line.push(b'\n');
    assert!(matches!(decode::<Command>(&line), Err(LineError::TooLong)));
}

#[test]
fn a_bad_line_says_nothing_of_its_content() {
    let err = decode::<Command>(b"{\"type\":\"pair\",\"secret-text\":}\n").unwrap_err();
    assert!(matches!(err, LineError::Bad));
    assert!(!format!("{err} {err:?}").contains("secret-text"));
}

#[test]
fn the_wire_names_are_brains() {
    let e = Envelope {
        seq: 7,
        event: Event::Message {
            chat: ChatRef {
                jid: "1@lid".into(),
                alt: None,
            },
            id: "M".into(),
            sender: ChatRef {
                jid: "1@lid".into(),
                alt: None,
            },
            from_me: true,
            at_ms: 5,
            push_name: None,
            body: Body::Voice {
                seconds: 3,
                media: None,
            },
            history: false,
        },
    };
    assert_eq!(
        String::from_utf8(encode(&e)).unwrap(),
        concat!(
            r#"{"seq":7,"event":{"type":"message","chat":{"jid":"1@lid","alt":null},"id":"M","#,
            r#""sender":{"jid":"1@lid","alt":null},"fromMe":true,"atMs":5,"pushName":null,"#,
            r#""body":{"type":"voice","seconds":3,"media":null},"history":false}}"#,
            "\n"
        )
    );
    assert_eq!(
        String::from_utf8(encode(&Command::Hello { acked: 4 })).unwrap(),
        "{\"type\":\"hello\",\"acked\":4}\n"
    );
    assert_eq!(
        String::from_utf8(encode(&Envelope {
            seq: 9,
            event: Event::Lost { since: 3 }
        }))
        .unwrap(),
        "{\"seq\":9,\"event\":{\"type\":\"lost\",\"since\":3}}\n"
    );
    let r = serde_json::to_value(media()).unwrap();
    let mut keys: Vec<_> = r.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "directPath",
            "fileEncSha256",
            "fileLength",
            "fileSha256",
            "mediaKey"
        ]
    );
}
