use crate::{LID, ME, PHONE, at, edit, numbered, revoke, said};
use brain_chats::Store;
use brain_whatsapp_wire::proto::{Body, ChatRef, ConnState, Envelope, Event, MediaKind, Member};

struct Fx {
    dir: tempfile::TempDir,
    store: Store,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        Fx { dir, store }
    }

    fn apply(&mut self, events: Vec<Event>) -> u64 {
        let from = self.store.link().unwrap().cursor + 1;
        self.store.apply(&numbered(from, events)).unwrap()
    }

    /// Every message's words, oldest row first.
    fn words(&self) -> Vec<String> {
        let chats = self.store.chats().unwrap();
        chats
            .iter()
            .flat_map(|c| self.store.messages(&c.id).unwrap())
            .filter_map(|m| m.text)
            .collect()
    }

    /// Whether any file of the store holds `word`.
    fn on_disk(&self, word: &str) -> bool {
        std::fs::read_dir(self.dir.path()).unwrap().any(|entry| {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            bytes.windows(word.len()).any(|w| w == word.as_bytes())
        })
    }
}

#[test]
fn a_replayed_batch_is_stored_once() {
    let mut f = Fx::new();
    let batch = numbered(1, vec![said(PHONE, "a", "hello")]);
    assert_eq!(f.store.apply(&batch).unwrap(), 1);
    assert_eq!(f.store.apply(&batch).unwrap(), 1);
    assert_eq!(f.words(), ["hello"]);
}

#[test]
fn a_gap_waits_and_a_lost_line_closes_it() {
    let mut f = Fx::new();
    let late = numbered(3, vec![said(PHONE, "c", "late")]);
    assert_eq!(f.store.apply(&late).unwrap(), 0);
    assert!(f.words().is_empty());
    let lost = Envelope {
        seq: 2,
        event: Event::Lost { since: 1 },
    };
    assert_eq!(f.store.apply(&[lost, late[0].clone()]).unwrap(), 3);
    assert_eq!(f.words(), ["late"]);
}

#[test]
fn an_edit_replaces_the_words_on_disk_too() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "zanzibarfirst")]);
    f.apply(vec![edit(PHONE, "a", PHONE, "second", 1_700_000_000_500)]);
    assert_eq!(f.words(), ["second"]);
    assert!(!f.on_disk("zanzibarfirst"));
}

#[test]
fn a_delete_leaves_nothing_in_the_database_or_its_log() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "quokkasecret")]);
    assert!(f.on_disk("quokkasecret"));
    f.apply(vec![revoke(PHONE, "a", PHONE)]);
    assert!(f.words().is_empty());
    assert!(!f.on_disk("quokkasecret"));
    f.apply(vec![said(PHONE, "a", "quokkasecret")]);
    assert!(f.words().is_empty(), "sent again, it stays deleted");
}

#[test]
fn an_edit_or_delete_that_comes_first_is_obeyed() {
    let mut f = Fx::new();
    f.apply(vec![
        edit(PHONE, "a", PHONE, "edited", 1_700_000_000_500),
        revoke(PHONE, "b", PHONE),
        said(PHONE, "a", "first"),
        said(PHONE, "b", "gone"),
    ]);
    assert_eq!(f.words(), ["edited"]);
}

#[test]
fn only_the_sender_may_edit_or_delete() {
    let mut f = Fx::new();
    f.apply(vec![
        revoke(PHONE, "b", ME),
        said(PHONE, "a", "kept"),
        said(PHONE, "b", "also kept"),
        edit(PHONE, "a", ME, "forged", 1_700_000_000_500),
        revoke(PHONE, "a", ME),
    ]);
    assert_eq!(f.words(), ["kept", "also kept"]);
}

#[test]
fn two_ids_of_one_person_become_one_chat_that_stays_picked() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "by phone"), said(LID, "b", "by lid")]);
    let chats = f.store.chats().unwrap();
    assert_eq!(chats.len(), 2);
    assert!(f.store.pick(&chats[1].id, true).unwrap());
    f.apply(vec![Event::LidPn {
        lid: LID.into(),
        phone: PHONE.into(),
    }]);
    let chats = f.store.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert!(chats[0].picked);
    assert_eq!(f.words(), ["by phone", "by lid"]);
    f.apply(vec![revoke(PHONE, "b", PHONE)]);
    assert_eq!(f.words(), ["by phone"], "one person under either id");
}

#[test]
fn a_chat_is_named_and_picked_and_unpicked() {
    let mut f = Fx::new();
    f.apply(vec![Event::Chat {
        chat: at("1200000000@g.us"),
        is_group: true,
        name: Some("Allotment".into()),
        members: None,
    }]);
    let chat = f.store.chats().unwrap().remove(0);
    assert_eq!(
        (chat.name.as_deref(), chat.picked),
        (Some("Allotment"), false)
    );
    assert!(f.store.pick(&chat.id, true).unwrap());
    assert!(f.store.chats().unwrap()[0].picked);
    assert!(f.store.pick(&chat.id, false).unwrap());
    assert!(!f.store.chats().unwrap()[0].picked);
    assert!(!f.store.pick("no such chat", true).unwrap());
}

#[test]
fn the_connection_is_recorded() {
    let mut f = Fx::new();
    f.apply(vec![Event::State {
        state: ConnState::Qr {
            code: "code".into(),
        },
    }]);
    let link = f.store.link().unwrap();
    assert_eq!(
        (link.state.as_str(), link.qr.as_deref()),
        ("qr", Some("code"))
    );
    f.apply(vec![
        Event::Paired { jid: ME.into() },
        Event::State {
            state: ConnState::Connected,
        },
    ]);
    let link = f.store.link().unwrap();
    assert!(link.paired());
    assert_eq!(link.qr, None);
    f.apply(vec![Event::State {
        state: ConnState::LoggedOut {
            reason: "removed".into(),
        },
    }]);
    assert!(!f.store.link().unwrap().paired());
}

const OTHER_LID: &str = "900000000002@lid";
const NEW: &str = "64215550199@s.whatsapp.net";

fn paired(chat: &str, alt: &str, id: &str, words: &str) -> Event {
    let mut e = said(chat, id, words);
    if let Event::Message { sender, .. } = &mut e {
        sender.alt = Some(alt.into());
    }
    e
}

#[test]
fn a_number_that_goes_to_someone_else_is_not_their_chat() {
    for changed in [false, true] {
        let mut f = Fx::new();
        f.apply(vec![paired(PHONE, LID, "a", "first person")]);
        if changed {
            f.apply(vec![Event::NumberChanged {
                old: PHONE.into(),
                new: NEW.into(),
                new_lid: None,
            }]);
        }
        f.apply(vec![paired(PHONE, OTHER_LID, "b", "stranger")]);
        assert_eq!(f.store.chats().unwrap().len(), 2, "changed: {changed}");
        f.apply(vec![revoke(PHONE, "a", PHONE)]);
        assert_eq!(
            f.words(),
            ["first person", "stranger"],
            "not theirs to delete"
        );
        f.apply(vec![revoke(PHONE, "b", PHONE)]);
        assert_eq!(f.words(), ["first person"], "the new holder's delete");
        f.apply(vec![revoke(LID, "a", LID)]);
        assert!(f.words().is_empty(), "the first person's delete");
    }
}

#[test]
fn a_chat_named_with_a_new_pair_is_not_the_old_holders() {
    let mut f = Fx::new();
    f.apply(vec![paired(PHONE, LID, "a", "first person")]);
    let mut e = said(PHONE, "b", "stranger");
    if let Event::Message { chat, sender, .. } = &mut e {
        chat.alt = Some(OTHER_LID.into());
        sender.alt = None;
    }
    f.apply(vec![e]);
    assert_eq!(f.store.chats().unwrap().len(), 2);
}

#[test]
fn a_changed_number_keeps_one_chat_and_its_sender() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "before")]);
    f.apply(vec![Event::NumberChanged {
        old: PHONE.into(),
        new: NEW.into(),
        new_lid: None,
    }]);
    assert_eq!(f.store.chats().unwrap().len(), 1);
    f.apply(vec![revoke(NEW, "a", NEW)]);
    assert!(f.words().is_empty());
}

#[test]
fn a_change_held_under_the_other_id_is_checked_when_the_pair_is_learned() {
    for (by, left) in [(LID, 0), (OTHER_LID, 2)] {
        let mut f = Fx::new();
        f.apply(vec![
            said(PHONE, "a", "quokkaone"),
            said(PHONE, "b", "quokkatwo"),
        ]);
        f.apply(vec![
            revoke(PHONE, "a", by),
            edit(PHONE, "b", by, "new", 1_700_000_000_500),
        ]);
        assert_eq!(f.words(), ["quokkaone", "quokkatwo"], "not yet known");
        f.apply(vec![Event::LidPn {
            lid: LID.into(),
            phone: PHONE.into(),
        }]);
        let words = f.words();
        assert_eq!(
            words.iter().filter(|w| w.starts_with("quokka")).count(),
            left
        );
        assert_eq!(f.on_disk("quokkaone"), left > 0);
        assert_eq!(f.on_disk("quokkatwo"), left > 0);
    }
}

#[test]
fn a_delete_of_a_message_never_seen_takes_the_senders_held_edit() {
    for delete_first in [false, true] {
        let mut f = Fx::new();
        let mut events = [
            edit(PHONE, "a", PHONE, "quokkadraft", 1_700_000_000_500),
            revoke(PHONE, "a", PHONE),
        ];
        if delete_first {
            events.reverse();
        }
        for e in events {
            f.apply(vec![e]);
        }
        assert!(!f.on_disk("quokkadraft"), "delete first: {delete_first}");
    }
}

#[test]
fn of_two_held_edits_that_become_one_the_newest_stays_and_the_other_leaves_the_disk() {
    for (older, newer) in [(PHONE, LID), (LID, PHONE)] {
        let mut f = Fx::new();
        f.apply(vec![edit(
            older,
            "a",
            older,
            "quokkaolder",
            1_700_000_000_100,
        )]);
        f.apply(vec![edit(newer, "a", newer, "newer", 1_700_000_000_900)]);
        f.apply(vec![Event::LidPn {
            lid: LID.into(),
            phone: PHONE.into(),
        }]);
        assert!(!f.on_disk("quokkaolder"), "older under {older}");
        f.apply(vec![said(PHONE, "a", "first")]);
        assert_eq!(f.words(), ["newer"], "older under {older}");
    }
}

#[test]
fn a_member_list_without_names_keeps_them() {
    let mut f = Fx::new();
    let mut spoke = said(PHONE, "a", "hello");
    if let Event::Message { chat, .. } = &mut spoke {
        *chat = at(GROUP);
    }
    f.apply(vec![spoke, group("Allotment", PHONE)]);
    assert_eq!(
        f.value("SELECT name FROM members").as_deref(),
        Some("Sam Example")
    );
    f.apply(vec![Event::LidPn {
        lid: LID.into(),
        phone: PHONE.into(),
    }]);
    f.apply(vec![Event::NumberChanged {
        old: PHONE.into(),
        new: NEW.into(),
        new_lid: None,
    }]);
    assert_eq!(
        f.value("SELECT name FROM members").as_deref(),
        Some("Sam Example")
    );
}

#[test]
fn a_merge_keeps_the_name_of_a_file_only_one_side_knew() {
    let mut f = Fx::new();
    let mut doc = said(LID, "a", "");
    if let Event::Message { body, .. } = &mut doc {
        *body = Body::Media {
            kind: MediaKind::Document,
            caption: None,
            name: Some("plan.pdf".into()),
            media: None,
        };
    }
    f.apply(vec![said(PHONE, "a", "text"), doc]);
    f.apply(vec![Event::LidPn {
        lid: LID.into(),
        phone: PHONE.into(),
    }]);
    assert_eq!(
        f.value("SELECT file_name FROM messages").as_deref(),
        Some("plan.pdf")
    );
}

#[test]
fn a_link_code_and_a_forgotten_account_leave_nothing_of_the_old_one() {
    let mut f = Fx::new();
    let state = |state| Event::State { state };
    f.apply(vec![
        Event::Paired { jid: ME.into() },
        state(ConnState::Qr {
            code: "code".into(),
        }),
        state(ConnState::Offline),
    ]);
    assert!(!f.store.link().unwrap().paired());
    f.apply(vec![state(ConnState::Banned { for_ms: 60_000 })]);
    f.store.forget_account().unwrap();
    assert_eq!(f.store.link().unwrap().banned_until, None);
}

#[test]
fn another_persons_held_change_does_not_stand_in_for_the_senders() {
    let mut f = Fx::new();
    f.apply(vec![
        revoke(PHONE, "a", ME),
        edit(PHONE, "b", ME, "forged", 1_700_000_000_900),
        revoke(PHONE, "a", PHONE),
        edit(PHONE, "b", PHONE, "mended", 1_700_000_000_500),
        said(PHONE, "a", "gone"),
        said(PHONE, "b", "old"),
    ]);
    assert_eq!(f.words(), ["mended"]);
}

#[test]
fn a_log_a_reader_held_open_is_scrubbed_by_a_later_batch() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "quokkasecret")]);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    other
        .execute_batch("BEGIN; SELECT count(*) FROM messages")
        .unwrap();
    other
        .query_row("SELECT count(*) FROM messages", [], |_| Ok(()))
        .unwrap();
    f.apply(vec![revoke(PHONE, "a", PHONE)]);
    assert!(f.on_disk("quokkasecret"), "the reader is in the way");
    drop(other);
    f.apply(vec![said(PHONE, "b", "later")]);
    assert!(!f.on_disk("quokkasecret"));
}

#[test]
fn messages_read_in_the_order_they_were_said() {
    let mut f = Fx::new();
    let events = [("c", 3000), ("b", 2000), ("a", 1000)].map(|(id, time)| {
        let mut e = said(PHONE, id, id);
        if let Event::Message { at_ms, .. } = &mut e {
            *at_ms = time;
        }
        e
    });
    f.apply(events.to_vec());
    assert_eq!(f.words(), ["a", "b", "c"]);
}

impl Fx {
    fn value(&self, sql: &str) -> Option<String> {
        let db = rusqlite::Connection::open(self.dir.path().join(brain_chats::FILE)).unwrap();
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn group(name: &str, member: &str) -> Event {
    Event::Chat {
        chat: at(GROUP),
        is_group: true,
        name: Some(name.into()),
        members: Some(vec![Member {
            jid: member.into(),
            alt: None,
            push_name: None,
        }]),
    }
}

const GROUP: &str = "1200000000@g.us";

#[test]
fn a_replay_does_not_bring_an_old_name_back() {
    let mut f = Fx::new();
    let old = numbered(1, vec![group("Old", PHONE)]);
    f.store.apply(&old).unwrap();
    f.apply(vec![group("New", PHONE)]);
    f.store.apply(&old).unwrap();
    assert_eq!(f.store.chats().unwrap()[0].name.as_deref(), Some("New"));
}

#[test]
fn an_id_of_another_kind_does_not_join_two_chats() {
    let mut f = Fx::new();
    let mut e = said(PHONE, "b", "person");
    if let Event::Message { chat, .. } = &mut e {
        chat.alt = Some(GROUP.into());
    }
    f.apply(vec![group("Allotment", ME), e]);
    assert_eq!(f.store.chats().unwrap().len(), 2);
    f.apply(vec![Event::NumberChanged {
        old: PHONE.into(),
        new: GROUP.into(),
        new_lid: None,
    }]);
    assert_eq!(f.store.chats().unwrap().len(), 2);
}

#[test]
fn a_changed_number_changes_in_group_lists() {
    let mut f = Fx::new();
    f.apply(vec![
        group("Allotment", PHONE),
        Event::NumberChanged {
            old: PHONE.into(),
            new: NEW.into(),
            new_lid: None,
        },
    ]);
    assert_eq!(f.value("SELECT jid FROM members").as_deref(), Some(NEW));
}

#[test]
fn a_document_name_a_voice_length_and_the_account_are_kept_until_deleted() {
    let mut f = Fx::new();
    let body = |body: Body, id: &str| {
        let mut e = said(PHONE, id, "");
        if let Event::Message { body: was, .. } = &mut e {
            *was = body;
        }
        e
    };
    f.apply(vec![
        Event::Paired {
            jid: "64210000000:7@s.whatsapp.net".into(),
        },
        body(
            Body::Media {
                kind: MediaKind::Document,
                caption: None,
                name: Some("quokkaplan.pdf".into()),
                media: None,
            },
            "a",
        ),
        body(
            Body::Voice {
                seconds: 12,
                media: None,
            },
            "b",
        ),
    ]);
    let chat = f.store.chats().unwrap().remove(0);
    let kept = f.store.messages(&chat.id).unwrap();
    assert_eq!(kept[0].file_name.as_deref(), Some("quokkaplan.pdf"));
    assert_eq!(kept[1].seconds, Some(12));
    assert_eq!(
        f.value("SELECT account FROM messages LIMIT 1").as_deref(),
        Some(ME)
    );
    f.apply(vec![revoke(PHONE, "a", PHONE)]);
    assert!(!f.on_disk("quokkaplan"));
}

#[test]
fn a_connection_ends_the_ban() {
    let mut f = Fx::new();
    for (state, banned) in [
        (ConnState::Banned { for_ms: 60_000 }, true),
        (ConnState::Connected, false),
    ] {
        f.apply(vec![Event::State { state }]);
        assert_eq!(f.store.link().unwrap().banned_until.is_some(), banned);
    }
}

#[test]
fn a_numbers_new_holder_cannot_delete_what_the_last_one_said_in_a_group() {
    let mut f = Fx::new();
    let mut spoke = said(PHONE, "a", "first person");
    if let Event::Message { chat, .. } = &mut spoke {
        *chat = at(GROUP);
    }
    let pair = |lid: &str| Event::LidPn {
        lid: lid.into(),
        phone: PHONE.into(),
    };
    f.apply(vec![spoke, pair(LID), pair(OTHER_LID)]);
    f.apply(vec![revoke(GROUP, "a", PHONE)]);
    assert_eq!(f.words(), ["first person"]);
}

#[test]
fn a_change_onto_a_used_number_does_not_hand_messages_to_its_last_holder() {
    let mut f = Fx::new();
    let in_group = |mut e: Event| {
        if let Event::Message { chat, .. } = &mut e {
            *chat = at(GROUP);
        }
        e
    };
    f.apply(vec![
        Event::LidPn {
            lid: OTHER_LID.into(),
            phone: NEW.into(),
        },
        in_group(said(NEW, "s", "stranger")),
        in_group(said(PHONE, "f", "friend")),
        Event::NumberChanged {
            old: PHONE.into(),
            new: NEW.into(),
            new_lid: None,
        },
    ]);
    f.apply(vec![revoke(GROUP, "f", OTHER_LID)]);
    assert_eq!(f.words(), ["stranger", "friend"], "not theirs to delete");
    f.apply(vec![revoke(GROUP, "f", NEW)]);
    assert_eq!(f.words(), ["stranger"]);
}

#[test]
fn an_obeyed_delete_takes_every_held_change_of_the_message() {
    let mut f = Fx::new();
    f.apply(vec![
        said(PHONE, "a", "first"),
        edit(PHONE, "a", LID, "quokkadraft", 1_700_000_000_500),
        revoke(PHONE, "a", PHONE),
    ]);
    assert!(!f.on_disk("quokkadraft"));
}

/// Enough edits and deletes that SQLite moves rows between pages, which leaves copies behind.
#[test]
fn removed_words_leave_the_file_after_pages_are_rearranged() {
    // A xorshift generator: the same events every run.
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut f = Fx::new();
    // What each message says now; `None` once edited or deleted.
    let mut live: Vec<Option<String>> = Vec::new();
    let mut gone: Vec<String> = Vec::new();
    for _ in 0..150 {
        let mut events = Vec::new();
        for _ in 0..30 {
            if live.is_empty() || below(2) == 0 {
                let word = format!("W{:06}w", live.len());
                let text = word.repeat(1 + below(100) as usize);
                events.push(said(PHONE, &format!("m{}", live.len()), &text));
                live.push(Some(word));
                continue;
            }
            let i = below(live.len() as u64) as usize;
            let Some(old) = live[i].take() else { continue };
            gone.push(old);
            let id = format!("m{i}");
            events.push(if below(2) == 0 {
                let text = "new".repeat(1 + below(250) as usize);
                edit(PHONE, &id, PHONE, &text, 1_700_000_000_500)
            } else {
                revoke(PHONE, &id, PHONE)
            });
        }
        f.apply(events);
    }
    let mut disk = Vec::new();
    for entry in std::fs::read_dir(f.dir.path()).unwrap() {
        disk.extend(std::fs::read(entry.unwrap().path()).unwrap());
    }
    let found: std::collections::HashSet<&[u8]> = disk.windows(8).collect();
    let left: Vec<&String> = gone
        .iter()
        .filter(|w| found.contains(w.as_bytes()))
        .collect();
    assert!(
        left.is_empty(),
        "{} of {} still on disk",
        left.len(),
        gone.len()
    );
}

#[test]
fn a_delete_that_arrives_through_a_merge_takes_the_held_edit() {
    let mut f = Fx::new();
    let mut mine = said(PHONE, "a", "first");
    if let Event::Message {
        sender, from_me, ..
    } = &mut mine
    {
        *sender = at(ME);
        *from_me = true;
    }
    f.apply(vec![
        mine,
        revoke(PHONE, "a", ME),
        edit(LID, "a", OTHER_LID, "quokkadraft", 1_700_000_000_500),
    ]);
    assert!(f.on_disk("quokkadraft"), "held: nobody knows whose it is");
    f.apply(vec![Event::LidPn {
        lid: LID.into(),
        phone: PHONE.into(),
    }]);
    assert!(!f.on_disk("quokkadraft"));
}

const TEAM: &str = "120363000000000009@g.us";

fn in_team(id: &str, member: &str, words: &str) -> Event {
    let mut event = said(TEAM, id, words);
    if let Event::Message { sender, .. } = &mut event {
        *sender = at(member);
    }
    event
}

fn admin_delete(id: &str, admin: &str, whose: &str) -> Event {
    let mut event = revoke(TEAM, id, admin);
    if let Event::Revoke { author, .. } = &mut event {
        *author = Some(whose.into());
    }
    event
}

#[test]
fn an_admins_delete_removes_the_members_words() {
    let mut f = Fx::new();
    f.apply(vec![in_team("a", PHONE, "quokkasecret")]);
    f.apply(vec![admin_delete("a", ME, PHONE)]);
    assert!(f.words().is_empty());
    assert!(!f.on_disk("quokkasecret"));
}

#[test]
fn an_admins_delete_that_comes_first_removes_the_words_on_arrival() {
    let mut f = Fx::new();
    f.apply(vec![admin_delete("a", ME, PHONE)]);
    f.apply(vec![in_team("a", PHONE, "quokkasecret")]);
    assert!(f.words().is_empty());
    assert!(!f.on_disk("quokkasecret"));
}

#[test]
fn an_admins_delete_counts_however_the_group_is_named() {
    let upper = at(&TEAM.to_uppercase());
    let only_alt = ChatRef {
        jid: String::new(),
        alt: Some(TEAM.into()),
    };
    for named in [upper, only_alt] {
        let mut f = Fx::new();
        let mut delete = admin_delete("a", ME, PHONE);
        if let Event::Revoke { chat, .. } = &mut delete {
            *chat = named.clone();
        }
        f.apply(vec![in_team("a", PHONE, "quokkasecret"), delete]);
        assert!(f.words().is_empty(), "{named:?}");
    }
}

#[test]
fn a_merge_that_brings_a_newer_edit_drops_an_older_held_one() {
    const NEW: &str = "64215550199@s.whatsapp.net";
    let mut f = Fx::new();
    f.apply(vec![
        said(PHONE, "a", "first"),
        // From an id not known to be theirs, so it is held.
        edit(PHONE, "a", LID, "quokkadraft", 1_700_000_000_100),
        said(NEW, "a", "first"),
        edit(NEW, "a", NEW, "mended", 1_700_000_000_900),
    ]);
    assert!(f.on_disk("quokkadraft"));
    f.apply(vec![Event::NumberChanged {
        old: PHONE.into(),
        new: NEW.into(),
        new_lid: None,
    }]);
    assert_eq!(f.words(), ["mended"]);
    assert!(!f.on_disk("quokkadraft"));
}

#[test]
fn an_author_named_outside_a_group_gives_no_right_to_delete() {
    let mut f = Fx::new();
    let mut forged = revoke(PHONE, "a", ME);
    if let Event::Revoke { author, .. } = &mut forged {
        *author = Some(PHONE.into());
    }
    f.apply(vec![said(PHONE, "a", "kept"), forged]);
    assert_eq!(f.words(), ["kept"]);
}

#[test]
fn words_a_reader_kept_in_the_log_go_at_the_next_open() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "quokkasecret")]);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    other.execute_batch("BEGIN").unwrap();
    other
        .query_row("SELECT count(*) FROM messages", [], |_| Ok(()))
        .unwrap();
    f.apply(vec![revoke(PHONE, "a", PHONE)]);
    // The reader lets go but stays connected, so closing the store leaves the log as it is.
    other.execute_batch("COMMIT").unwrap();
    let Fx { dir, store } = f;
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let f = Fx { dir, store };
    assert!(!f.on_disk("quokkasecret"));
    drop(other);
}

#[test]
fn an_obeyed_edit_leaves_no_older_held_edit() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "first")]);
    // From an id not yet known to be theirs, so it is held.
    f.apply(vec![edit(
        PHONE,
        "a",
        LID,
        "quokkadraft",
        1_700_000_000_100,
    )]);
    assert!(f.on_disk("quokkadraft"));
    f.apply(vec![edit(PHONE, "a", PHONE, "mended", 1_700_000_000_900)]);
    assert_eq!(f.words(), ["mended"]);
    assert!(!f.on_disk("quokkadraft"));
}

#[test]
fn a_second_delete_of_a_deleted_message_holds_nothing() {
    let mut f = Fx::new();
    f.apply(vec![said(PHONE, "a", "gone")]);
    f.apply(vec![revoke(PHONE, "a", PHONE)]);
    f.apply(vec![revoke(PHONE, "a", LID)]);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    let held: u32 = other
        .query_row("SELECT count(*) FROM held", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
}

#[test]
fn a_hosted_id_is_the_persons_own() {
    let hosted = crate::PHONE
        .replace('@', ":99@")
        .replace("s.whatsapp.net", "hosted");
    let dir = tempfile::tempdir().unwrap();
    let mut store = brain_chats::Store::open(dir.path()).unwrap();
    let both = vec![
        crate::said(crate::PHONE, "a", "first"),
        crate::said(&hosted, "b", "second"),
        crate::said(crate::LID, "c", "third"),
        crate::said(&crate::LID.replace("@lid", ":99@hosted.lid"), "d", "fourth"),
    ];
    store.apply(&crate::numbered(1, both)).unwrap();
    let chats = store.chats().unwrap();
    // The phone's chat and the LID's: nothing here says they are one person.
    assert_eq!(chats.len(), 2);
    for c in &chats {
        assert_eq!(store.messages(&c.id).unwrap().len(), 2);
    }
}

#[test]
fn a_chat_of_a_kind_not_kept_is_not_filed_under_the_person_it_names() {
    for jid in [
        "status@broadcast",
        "120000000000000001@newsletter",
        "120000000000000001@bot",
        "120000000000000001@call",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = brain_chats::Store::open(dir.path()).unwrap();
        let mut post = crate::said(crate::PHONE, "a", "to everyone");
        let brain_whatsapp_wire::proto::Event::Message { chat, .. } = &mut post else {
            unreachable!()
        };
        chat.jid = jid.into();
        chat.alt = Some(crate::PHONE.into());
        store.apply(&crate::numbered(1, vec![post])).unwrap();
        assert_eq!(store.chats().unwrap(), [], "{jid}");
    }
}
