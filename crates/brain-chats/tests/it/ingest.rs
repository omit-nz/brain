use crate::{LID, ME, PHONE, at, edit, numbered, revoke, said};
use brain_chats::Store;
use brain_whatsapp_wire::proto::{ConnState, Envelope, Event};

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
    assert_eq!(f.words(), ["also kept", "kept"]);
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
