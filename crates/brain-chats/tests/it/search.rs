use brain_chats::Store;
use brain_whatsapp_wire::proto::{Body, Event, MediaKind};

use crate::{PHONE, at, edit, numbered, revoke, said};

const OTHER: &str = "64215550199@s.whatsapp.net";

fn store(events: Vec<Event>) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    store.apply(&numbered(1, events)).unwrap();
    (dir, store)
}

/// Holds nothing back.
fn open(_: &str) -> bool {
    false
}

fn pick_all(store: &mut Store) {
    for chat in store.chats().unwrap() {
        store.pick(&chat.id, true).unwrap();
    }
}

fn found(store: &Store, query: &str) -> Vec<String> {
    let hits = store.search(query, &open).unwrap();
    hits.into_iter().map(|h| h.snippet).collect()
}

#[test]
fn only_picked_chats_are_searched() {
    let (_dir, mut store) = store(vec![
        said(PHONE, "a", "the quote is ready"),
        said(OTHER, "b", "another quote"),
    ]);
    assert_eq!(found(&store, "quote"), [""; 0]);
    let first = store.chats().unwrap().remove(0).id;
    store.pick(&first, true).unwrap();
    assert_eq!(found(&store, "quote"), ["the quote is ready"]);
    let hit = store.search("quote", &open).unwrap().remove(0);
    assert_eq!(hit.chat, first);
    assert_eq!(hit.chat_name.as_deref(), Some("Sam Example"));
    assert_eq!(hit.at_ms, 1_700_000_000_000);
    assert!(!hit.from_me);
    store.pick(&first, false).unwrap();
    assert_eq!(found(&store, "quote"), [""; 0]);
}

#[test]
fn edited_and_deleted_words_are_not_found() {
    let (_dir, mut store) = store(vec![
        said(PHONE, "a", "meet on monday"),
        said(PHONE, "b", "secret plan"),
    ]);
    pick_all(&mut store);
    store
        .apply(&numbered(
            3,
            vec![
                edit(PHONE, "a", PHONE, "meet on friday", 1_700_000_000_500),
                revoke(PHONE, "b", PHONE),
            ],
        ))
        .unwrap();
    assert_eq!(found(&store, "monday secret"), [""; 0]);
    assert_eq!(found(&store, "friday"), ["meet on friday"]);
}

#[test]
fn a_reply_is_small_however_much_was_said() {
    let long = format!("{}heron {}", "padding ".repeat(500), "padding ".repeat(500));
    let wide = format!("egret {}", "x".repeat(5000));
    let mut events = vec![said(PHONE, "long", &long), said(PHONE, "one", &wide)];
    events.extend((0..30).map(|n| said(PHONE, &n.to_string(), "kiwi")));
    let (_dir, mut store) = store(events);
    pick_all(&mut store);
    for word in ["heron", "egret"] {
        let snippet = found(&store, word).remove(0);
        assert!(snippet.contains(word), "{snippet}");
        assert!(snippet.chars().count() <= 210, "{snippet}");
    }
    assert_eq!(store.search("kiwi", &open).unwrap().len(), 10);
}

#[test]
fn words_are_matched_as_notes_match_them() {
    let (_dir, mut store) = store(vec![
        said(PHONE, "a", "painting the café"),
        Event::Message {
            chat: at(PHONE),
            id: "d".into(),
            sender: at(PHONE),
            from_me: true,
            at_ms: 1_700_000_000_001,
            push_name: None,
            body: Body::Media {
                kind: MediaKind::Document,
                caption: None,
                name: Some("invoice.pdf".into()),
                media: None,
            },
            history: false,
        },
    ]);
    pick_all(&mut store);
    assert_eq!(found(&store, "paint"), ["painting the café"]);
    assert_eq!(found(&store, "cafe"), ["painting the café"]);
    assert_eq!(found(&store, "where is the invoice?"), ["invoice.pdf"]);
    for nothing in ["", "what is the", "\"", "NEAR(", "a\0b"] {
        assert_eq!(found(&store, nothing), [""; 0], "{nothing:?}");
    }
}

#[test]
fn the_best_match_comes_first_then_the_newest() {
    let heard = |id: &str, at_ms: i64, words: &str| {
        let mut event = said(PHONE, id, words);
        if let Event::Message { at_ms: at, .. } = &mut event {
            *at = at_ms;
        }
        event
    };
    // In the order they arrive, which is not the order of what is wanted.
    let (_dir, mut store) = store(vec![
        heard("a", 1_000, "otter one two three four five six"),
        heard("b", 2_000, "otter one two three four five six"),
        heard("c", 500, "otter otter"),
    ]);
    pick_all(&mut store);
    let hits = store.search("otter", &open).unwrap();
    let times: Vec<i64> = hits.iter().map(|h| h.at_ms).collect();
    assert_eq!(times, [500, 2_000, 1_000]);
}

#[test]
fn a_held_part_holds_the_message_wherever_it_is_and_takes_no_place() {
    let far = format!("marmot {} hidden", "padding ".repeat(100));
    let mut events = vec![said(PHONE, "far", &far)];
    events.extend((0..12).map(|n| said(PHONE, &n.to_string(), "marmot hidden")));
    events.push(said(OTHER, "b", "marmot shown"));
    let (_dir, mut store) = store(events);
    pick_all(&mut store);
    let held = |part: &str| part.contains("hidden");
    let hits = store.search("marmot", &held).unwrap();
    let shown: Vec<&str> = hits.iter().map(|h| h.snippet.as_str()).collect();
    assert_eq!(shown, ["marmot shown"]);
}

#[test]
fn the_chats_name_the_senders_name_and_a_files_name_each_hold_a_message() {
    const GROUP: &str = "120363000000000001@g.us";
    let chat = Event::Chat {
        chat: at(GROUP),
        is_group: true,
        name: Some("Glaze Club".into()),
        members: None,
    };
    let mut posted = said(GROUP, "a", "marmot here");
    let mut file = said(GROUP, "b", "");
    if let Event::Message { sender, .. } = &mut posted {
        *sender = at(PHONE);
    }
    if let Event::Message { sender, body, .. } = &mut file {
        *sender = at(PHONE);
        *body = Body::Media {
            kind: MediaKind::Document,
            caption: Some("otter here".into()),
            name: Some("ledger.pdf".into()),
            media: None,
        };
    }
    let (_dir, mut store) = store(vec![chat, posted, file]);
    pick_all(&mut store);
    assert_eq!(found(&store, "marmot"), ["marmot here"]);
    assert_eq!(found(&store, "otter"), ["otter here"]);
    for name in ["Glaze Club", "Sam Example"] {
        let held = |part: &str| part == name;
        assert_eq!(store.search("marmot", &held).unwrap(), [], "{name}");
    }
    let held = |part: &str| part == "ledger.pdf";
    assert_eq!(store.search("otter", &held).unwrap(), []);
}
