//! `brain_sync::team` against the relay's own logic, run in process: a team made from nothing.

use std::sync::atomic::{AtomicBool, Ordering};

use brain_seal::codes::RecoveryCode;
use brain_sync::team;
use brain_sync::{Offline, State, SyncError, Transport};
use brain_wire::{AccessState, Code, Id, Method, Page, Request, Response, Right, Ticket, Wire};
use ed25519_dalek::SigningKey;

use crate::sync_log::{Computer, ORG, Relay, get, now_ms};

fn ticket(org: Id) -> String {
    let ticket = Ticket {
        org,
        not_after_ms: now_ms() + 86_400_000,
    };
    ticket.sign(&SigningKey::from_bytes(&[4; 32]))
}

pub(crate) fn posts(relay: &Relay) -> usize {
    relay
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| *method == Method::Post)
        .count()
}

#[test]
fn founding_sends_nothing_until_commit_and_the_kit_is_in_no_file() {
    let relay = Relay::default();
    let ticket = ticket(ORG);
    let founding = team::found("https://relay.invalid", &ticket, "desk", "Ada").unwrap();
    assert!(relay.sent.lock().unwrap().is_empty());
    let kit = RecoveryCode::parse(founding.kit()).unwrap();
    assert_eq!(kit.org, ORG.0);
    assert_eq!(kit.relay, "https://relay.invalid");
    assert_eq!(kit.ticket, ticket);
    let kit_seed = kit.seed.to_bytes();
    let kit_text = founding.kit().to_owned();
    // The kit in any grouping, or its seed.
    let holds_kit = |bytes: &[u8]| {
        let plain =
            |text: &[u8]| -> Vec<u8> { text.iter().copied().filter(|b| *b != b'-').collect() };
        let start = plain(&kit_text.as_bytes()[..19]);
        bytes.windows(32).any(|w| w == &kit_seed[..])
            || plain(bytes).windows(start.len()).any(|w| w == start)
    };
    for planted in [kit_text.clone(), kit_text.replace('-', "")] {
        assert!(holds_kit(format!("a line\n{planted}\n").as_bytes()));
    }
    assert!(holds_kit(&kit_seed[..]));

    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let keys = founding.keys();
    founding.commit(&relay, &state).unwrap();
    assert_eq!(keys.org, ORG);
    assert_eq!(keys.genesis, kit.genesis);
    assert_eq!(keys.relay, "https://relay.invalid");
    assert_eq!(keys.inviter, keys.seed.identity(ORG.0).public().hash());
    assert_eq!(posts(&relay), 1, "the first commit and nothing else");

    // Another reading of the log, from the relay, finds the team the founding made.
    let mut founder = Computer::new(1);
    founder.keys = keys;
    founder.access.key = founder.keys.seed.access(ORG.0);
    founder.access.ticket = ticket;
    let read = Computer {
        state: State::open(&dir.path().join("again.db")).unwrap(),
        ..founder
    };
    read.pull_log(&relay, ORG).unwrap();
    let page: Page = get(&relay, &read, ORG, "entries?after=0");
    assert_eq!(page.entries.len(), 1);
    let listed: AccessState = get(&relay, &read, ORG, "access");
    let mine = read.access.key.verifying_key().to_bytes();
    let kit_key = kit.seed.access(ORG.0).verifying_key().to_bytes();
    assert!(
        listed
            .keys
            .iter()
            .any(|l| l.key == mine && l.right == Right::Admin)
    );
    assert!(
        listed
            .keys
            .iter()
            .any(|l| l.key == kit_key && l.right == Right::Recover)
    );

    // Neither the kit's seed nor its text is in any file the founding wrote.
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!holds_kit(&bytes));
    }
}

#[test]
fn a_bad_ticket_relay_or_name_founds_nothing() {
    assert!(team::found("https://relay.invalid", "junk", "desk", "Ada").is_err());
    assert!(team::found("", &ticket(ORG), "desk", "Ada").is_err());
    assert!(team::found("https://relay.invalid", &ticket(ORG), "desk", "").is_err());
}

/// A first commit the relay did not take leaves nothing here that says the team was made.
#[test]
fn a_first_commit_the_relay_refuses_keeps_no_team_and_can_be_sent_again() {
    let relay = Relay::default();
    let founding = team::found("https://relay.invalid", &ticket(ORG), "desk", "Ada").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let refuses = OneConflict {
        relay: &relay,
        log: ORG,
        done: AtomicBool::new(false),
    };
    assert_eq!(founding.commit(&refuses, &state), Err(SyncError::Conflict));
    assert!(state.control(ORG).unwrap().is_empty());
    assert_eq!(state.high_water(ORG).unwrap(), None);
    assert_eq!(state.cursor(ORG).unwrap(), 0);

    founding.commit(&refuses, &state).unwrap();
    assert_eq!(state.control(ORG).unwrap().len(), 1);
}

/// The relay, answering the first commit to `log` as one made on a head it has moved past.
struct OneConflict<'a> {
    relay: &'a Relay,
    log: Id,
    done: AtomicBool,
}

impl Transport for OneConflict<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post
            && req.path.ends_with(&format!("{}/entries", self.log.hex()));
        if commit && !self.done.swap(true, Ordering::SeqCst) {
            return Ok(Response {
                status: 409,
                body: Code::Conflict.to_bytes(),
            });
        }
        self.relay.send(req)
    }
}
