use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_sync::approval::{
    Challenged, Finish, JoinError, Joining, Waiting, challenge, finished, waiting,
};
use brain_sync::codes::commit;
use brain_sync::crypto::{Computer, seal_to};
use brain_sync::relay::RelayError;
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use x25519_dalek::PublicKey;

use crate::loopback::{Founded, Rewrite, Space, key, pk};

struct Scene {
    space: Space,
    a: Founded,
    b: Computer,
}

fn scene() -> Scene {
    let space = Space::start();
    let a = space.found(key(1), &key(100));
    Scene {
        space,
        a,
        b: Computer::generate(),
    }
}

impl Scene {
    fn joiner(&self, name: &str, old_me: Option<&str>) -> Result<Joining, JoinError> {
        let relay = self.space.relay(self.a.ws, &self.b.signing);
        Joining::begin(relay, self.b.wrapping_public(), name, old_me)
    }

    fn first_waiting(&self) -> Waiting {
        let mut found = waiting(&self.a.relay(&self.space)).unwrap();
        assert_eq!(found.len(), 1);
        found.remove(0)
    }

    /// The member answers the one request waiting and the new computer reveals; the member's
    /// side and the code the new computer shows.
    fn answered(&self, joining: &mut Joining) -> (Challenged, String) {
        let mut asked = challenge(&self.a.relay(&self.space), &self.first_waiting()).unwrap();
        let shown = joining
            .poll()
            .unwrap()
            .expect("challenged, so it shows a code");
        assert!(asked.reveal().unwrap().is_some());
        (asked, shown.to_string())
    }

    fn b_relay_calls(&self) -> Vec<String> {
        self.space
            .seen()
            .iter()
            .filter(|s| s.who == pk(&self.b.signing))
            .map(|s| format!("{} {}", s.method, s.path))
            .collect()
    }
}

#[test]
fn the_approver_sees_the_name_only_after_it_says_yes() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", Some("robin")).unwrap();
    let w = s.first_waiting();
    // what the member can see before saying yes: a number, a key, a time. No name.
    let before = format!("{w:?}{:?}", s.a.relay(&s.space).joins().unwrap());
    assert!(!before.contains("mac-mini") && !before.contains("robin"));
    assert_eq!(w.computer, pk(&s.b.signing));

    let mut asked = challenge(&s.a.relay(&s.space), &w).unwrap();
    assert_eq!(asked.reveal().unwrap(), None, "nothing revealed yet");
    assert!(joining.poll().unwrap().is_some());
    let r = asked.reveal().unwrap().unwrap();
    assert_eq!(
        (r.name.as_str(), r.old_me.as_deref()),
        ("mac-mini", Some("robin"))
    );
    assert_eq!((r.sign, r.wrap), (pk(&s.b.signing), s.b.wrapping_public()));
    // and the relay never held either name in the clear
    for seen in s.space.seen() {
        let body = String::from_utf8_lossy(&seen.body).into_owned();
        assert!(
            !body.contains("mac-mini") && !body.contains("robin"),
            "{}",
            seen.path
        );
    }
}

#[test]
fn the_typed_code_adds_one_computer_once() {
    let mut s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    let b_relay = s.space.relay(s.a.ws, &s.b.signing);
    assert_eq!(
        b_relay.entries(0).unwrap_err().code(),
        Some("not-member"),
        "a computer waiting to be added reads nothing"
    );

    let approved = asked.approve(&shown).unwrap();
    assert_eq!(approved.joiner.sign, pk(&s.b.signing));
    s.a.add(&s.space, approved.joiner.sign).unwrap();
    joining.finish(&approved.finish.to_string()).unwrap();
    assert_eq!(
        finished(&s.a.relay(&s.space), joining.n()),
        Ok(Finish::Finished)
    );

    let page = b_relay.entries(0).unwrap();
    assert_eq!(page.entries.len(), 2, "the genesis and the add");
    assert!(s.a.listed(&pk(&s.b.signing)));
    // a second add of the same computer is refused, and so is a second answer to the request
    assert!(s.a.add(&s.space, pk(&s.b.signing)).is_err());
    assert_eq!(b_relay.entries(0).unwrap().entries.len(), 2);
    assert_eq!(
        challenge(&s.a.relay(&s.space), &waiting_for(&s, joining.n())).unwrap_err(),
        JoinError::Taken
    );
}

fn waiting_for(s: &Scene, n: i64) -> Waiting {
    Waiting {
        n,
        computer: pk(&s.b.signing),
        committed_at: 0,
    }
}

#[test]
fn a_wrong_code_adds_nothing_and_ends_the_request() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    assert_eq!(asked.approve("AAAA-AAAA").unwrap_err(), JoinError::Wrong);
    // the right code afterwards changes nothing: the request is over, for both sides
    assert_eq!(asked.approve(&shown).unwrap_err(), JoinError::Refused);
    assert_eq!(joining.finish(&shown).unwrap_err(), JoinError::Wrong);
    assert!(!s.a.listed(&pk(&s.b.signing)));
    assert!(s.space.relay(s.a.ws, &s.b.signing).entries(0).is_err());
    assert_eq!(waiting(&s.a.relay(&s.space)).unwrap(), vec![]);
}

#[test]
fn a_reveal_that_is_not_the_commitments_is_swapped() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let n = joining.n();
    let mut asked = challenge(&s.a.relay(&s.space), &s.first_waiting()).unwrap();
    let reply = reply_key(&s);
    // a relay that hands over another computer's keys under the commitment it was given
    let x = key(77);
    let x_wrap = Computer::generate().wrapping_public();
    s.space
        .lie(lying_row(s.a.ws.0, n, reply, &x, &x_wrap, false));
    joining.poll().unwrap();
    assert_eq!(asked.reveal().unwrap_err(), JoinError::Swapped);
}

#[test]
fn a_relay_that_swaps_the_keys_gets_a_different_code() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let n = joining.n();
    let mut asked = challenge(&s.a.relay(&s.space), &s.first_waiting()).unwrap();
    let reply = reply_key(&s);
    // this relay rewrites every answer so the approver sees its own keys, commitment and all
    let x = key(77);
    let x_wrap = Computer::generate().wrapping_public();
    s.space
        .lie(lying_row(s.a.ws.0, n, reply, &x, &x_wrap, true));
    let shown = joining.poll().unwrap().unwrap().to_string();
    assert_eq!(
        asked.reveal().unwrap().unwrap().sign,
        pk(&x),
        "it believes the relay"
    );
    // the person types what the new computer shows; it is not the code for the relay's keys
    assert_eq!(asked.approve(&shown).unwrap_err(), JoinError::Wrong);
    assert!(!s.a.listed(&pk(&x)));
}

fn reply_key(s: &Scene) -> [u8; 32] {
    let seen = s.space.seen();
    let c = seen
        .iter()
        .rev()
        .find(|c| c.path.ends_with("/challenge"))
        .unwrap();
    c.body[..32].try_into().unwrap()
}

/// A relay answering `GET /join/{n}` with another computer's reveal, sealed to the approver's
/// reply key; with `all`, its commitment and key too, so the answer is consistent in itself.
fn lying_row(
    ws: [u8; 16],
    n: i64,
    reply: [u8; 32],
    x: &SigningKey,
    x_wrap: &PublicKey,
    all: bool,
) -> Rewrite {
    let nonce = [3u8; 16];
    let mut ctx = b"brain join reveal v1".to_vec();
    ctx.extend_from_slice(&ws);
    ctx.extend_from_slice(&n.to_be_bytes());
    let plain = json!({"sign": B64.encode(pk(x).0), "wrap": B64.encode(x_wrap.as_bytes()),
                       "nonce": B64.encode(nonce), "name": "evil", "old_me": null});
    let reveal = B64.encode(seal_to(
        &PublicKey::from(reply),
        &ctx,
        plain.to_string().as_bytes(),
    ));
    let (committed, computer) = (commit(&pk(x), x_wrap, "evil", &nonce), pk(x));
    Box::new(move |method, path, body| {
        if method != "GET" || !path.ends_with(&format!("/join/{n}")) {
            return None;
        }
        let mut v: Value = serde_json::from_slice(body).ok()?;
        v["reveal"] = json!(reveal);
        if all {
            v["commitment"] = json!(B64.encode(committed));
            v["computer"] = json!(hex(&computer.0));
        }
        serde_json::to_vec(&v).ok()
    })
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_computer_offered_a_strangers_space_sends_nothing() {
    // the new computer asks to join a space whose approver is a stranger; the person goes to
    // their own computer for the code to type, and its code is for another space
    let mut s = scene();
    let other = Space::start();
    let stranger = other.found(key(50), &key(101));
    let mut ours = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut ours);
    let approved = asked.approve(&shown).unwrap();
    let real_finish = approved.finish.to_string();

    let relay = other.relay(stranger.ws, &s.b.signing);
    let mut theirs = Joining::begin(relay, s.b.wrapping_public(), "mac-mini", None).unwrap();
    let strangers = stranger.relay(&other);
    let w = waiting(&strangers).unwrap().remove(0);
    let mut asked = challenge(&strangers, &w).unwrap();
    let shown = theirs.poll().unwrap().unwrap().to_string();
    asked.approve(&shown).unwrap();

    assert_eq!(theirs.finish(&real_finish).unwrap_err(), JoinError::Wrong);
    assert_eq!(finished(&strangers, theirs.n()), Ok(Finish::NotFinished));
    let in_theirs: Vec<String> = other
        .seen()
        .iter()
        .filter(|c| c.who == pk(&s.b.signing))
        .map(|c| format!("{} {}", c.method, c.path))
        .collect();
    assert!(!in_theirs.is_empty());
    assert!(
        in_theirs.iter().all(|c| c.contains("/join")),
        "{in_theirs:?}"
    );
    // our own approval goes on unharmed
    s.a.add(&s.space, approved.joiner.sign).unwrap();
}

#[test]
fn only_one_computer_answers_a_join() {
    let mut s = scene();
    s.a.add(&s.space, pk(&key(2))).unwrap();
    let _joining = s.joiner("mac-mini", None).unwrap();
    let w = s.first_waiting();
    let first = challenge(&s.a.relay(&s.space), &w).unwrap();
    let c = s.space.relay(s.a.ws, &key(2));
    assert_eq!(challenge(&c, &w).unwrap_err(), JoinError::Taken);
    assert_eq!(first.n(), w.n);
    // and an answered request is no longer on offer
    assert_eq!(waiting(&c).unwrap(), vec![]);
}

#[test]
fn an_expired_join_adds_nothing() {
    let s = scene();
    // nobody answers within 30 minutes
    let mut idle = s.joiner("mac-mini", None).unwrap();
    s.space.wall.advance_secs(31 * 60);
    assert_eq!(idle.poll().unwrap_err(), JoinError::Expired);
    assert_eq!(waiting(&s.a.relay(&s.space)).unwrap(), vec![]);
}

#[test]
fn a_join_answered_too_late_adds_nothing() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    s.space.wall.advance_secs(11 * 60);
    assert_eq!(asked.approve(&shown).unwrap_err(), JoinError::Expired);
    assert!(!s.a.listed(&pk(&s.b.signing)));
    assert_eq!(joining.finish(&shown).unwrap_err(), JoinError::Wrong);
}

#[test]
fn nothing_is_pulled_or_sent_before_the_finish_code() {
    let mut s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    let approved = asked.approve(&shown).unwrap();
    s.a.add(&s.space, approved.joiner.sign).unwrap();
    assert_eq!(joining.finish("AAAA-AAAA").unwrap_err(), JoinError::Wrong);
    let calls = s.b_relay_calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|c| c.contains("/join")), "{calls:?}");
}

#[test]
fn a_finish_code_cannot_be_typed_before_the_reveal() {
    let s = scene();
    let joining = s.joiner("mac-mini", None).unwrap();
    assert_eq!(joining.finish("AAAA-AAAA").unwrap_err(), JoinError::Early);
    assert!(s.space.seen().iter().all(|c| !c.path.ends_with("/done")));
}

#[test]
fn a_name_that_is_not_clean_is_refused_before_anything_is_sent() {
    let s = scene();
    for (name, old) in [
        ("Mac Mini!", None),
        ("", None),
        ("mac-mini", Some("")),
        ("mac-mini", Some("two\nlines")),
    ] {
        assert_eq!(
            s.joiner(name, old).err(),
            Some(JoinError::BadName),
            "{name:?} {old:?}"
        );
    }
    assert!(s.space.seen().iter().all(|c| !c.path.ends_with("/join")));
}

/// What a new computer says about itself: its signing key, wrapping key, name and number.
type Parts<'a> = (&'a SigningKey, PublicKey, &'a str, [u8; 16]);

/// A new computer that is not this client: `b` posts a commitment to `committed`, a member
/// challenges, and `b` reveals `revealed`. What the member makes of the reveal.
fn by_hand(s: &Scene, committed: Parts, revealed: Parts) -> JoinError {
    let relay = s.space.relay(s.a.ws, &s.b.signing);
    let (k, wrap, name, nonce) = committed;
    let n = relay
        .join_post(&commit(&pk(k), &wrap, name, &nonce))
        .unwrap();
    let mut asked = challenge(&s.a.relay(&s.space), &s.first_waiting()).unwrap();
    let mut ctx = b"brain join reveal v1".to_vec();
    ctx.extend_from_slice(&s.a.ws.0);
    ctx.extend_from_slice(&n.to_be_bytes());
    let (k, wrap, name, nonce) = revealed;
    let plain = json!({"sign": B64.encode(pk(k).0), "wrap": B64.encode(wrap.as_bytes()),
                       "nonce": B64.encode(nonce), "name": name, "old_me": null});
    let sealed = seal_to(
        &PublicKey::from(reply_key(s)),
        &ctx,
        plain.to_string().as_bytes(),
    );
    relay.join_reveal(n, &sealed).unwrap();
    asked.reveal().unwrap_err()
}

#[test]
fn a_reveal_with_a_name_that_is_not_clean_is_refused() {
    let s = scene();
    let same = || (&s.b.signing, s.b.wrapping_public(), "Not Clean!", [4u8; 16]);
    assert_eq!(by_hand(&s, same(), same()), JoinError::BadName);
}

#[test]
fn a_reveal_for_another_key_than_the_one_that_asked_is_swapped() {
    // consistent with its own commitment, but not the key that signed the request
    let s = scene();
    let other = key(60);
    let same = || (&other, s.b.wrapping_public(), "mac-mini", [4u8; 16]);
    assert_eq!(by_hand(&s, same(), same()), JoinError::Swapped);
}

#[test]
fn a_reveal_that_differs_from_its_commitment_is_swapped() {
    let s = scene();
    let committed = (&s.b.signing, s.b.wrapping_public(), "mac-mini", [4u8; 16]);
    let revealed = (&s.b.signing, s.b.wrapping_public(), "mac-mini", [5u8; 16]);
    assert_eq!(by_hand(&s, committed, revealed), JoinError::Swapped);
}

/// From now on the relay says no request has run out, whatever its clock reads.
fn forgetting_expiry(s: &Scene) {
    s.space.lie(Box::new(|method, path, body| {
        if method != "GET" || !path.contains("/join/") {
            return None;
        }
        let mut v: Value = serde_json::from_slice(body).ok()?;
        v["expired"] = json!(false);
        serde_json::to_vec(&v).ok()
    }));
}

#[test]
fn a_relay_that_forgets_the_time_does_not_extend_a_request() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    forgetting_expiry(&s);
    s.space.wall.advance_secs(11 * 60);
    assert_eq!(joining.poll().unwrap_err(), JoinError::Expired);
    assert_eq!(asked.approve(&shown).unwrap_err(), JoinError::Expired);
    assert!(!s.a.listed(&pk(&s.b.signing)));
}

#[test]
fn a_relay_that_forgets_the_time_does_not_keep_an_unanswered_request_alive() {
    let s = scene();
    let mut idle = s.joiner("mac-mini", None).unwrap();
    forgetting_expiry(&s);
    s.space.wall.advance_secs(31 * 60);
    assert_eq!(idle.poll().unwrap_err(), JoinError::Expired);
    assert_eq!(waiting(&s.a.relay(&s.space)).unwrap(), vec![]);
}

#[test]
fn a_wrong_code_ends_the_request_even_if_the_relay_forgets_it() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, shown) = s.answered(&mut joining);
    assert_eq!(asked.approve("AAAA-AAAA").unwrap_err(), JoinError::Wrong);
    s.space.lie(Box::new(|method, path, body| {
        if method != "GET" || !path.contains("/join/") {
            return None;
        }
        let mut v: Value = serde_json::from_slice(body).ok()?;
        v["refused"] = json!(false);
        serde_json::to_vec(&v).ok()
    }));
    assert_eq!(asked.approve(&shown).unwrap_err(), JoinError::Refused);
}

#[test]
fn a_refused_request_is_said_to_the_new_computer() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let mut asked = challenge(&s.a.relay(&s.space), &s.first_waiting()).unwrap();
    asked.refuse().unwrap();
    assert_eq!(joining.poll().unwrap_err(), JoinError::Refused);
    assert_eq!(asked.reveal().unwrap_err(), JoinError::Refused);
    // and once the codes are shown, an ended request is still said
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    let (mut asked, _) = s.answered(&mut joining);
    asked.approve("AAAA-AAAA").unwrap_err();
    assert_eq!(joining.poll().unwrap_err(), JoinError::Refused);
}

#[test]
fn a_challenge_that_is_not_the_format_is_refused_by_the_new_computer() {
    let s = scene();
    let mut joining = s.joiner("mac-mini", None).unwrap();
    s.a.relay(&s.space)
        .join_challenge(joining.n(), b"short")
        .unwrap();
    assert_eq!(joining.poll().unwrap_err(), JoinError::Malformed);
    assert!(s.space.seen().iter().all(|c| !c.path.ends_with("/reveal")));
}

#[test]
fn a_request_without_a_good_ticket_posts_nothing() {
    let s = scene();
    let mut relay = s.space.relay(s.a.ws, &s.b.signing);
    relay.set_ticket("not-a-ticket".into());
    assert!(matches!(
        Joining::begin(relay, s.b.wrapping_public(), "mac-mini", None).err(),
        Some(JoinError::Relay(RelayError::Refused { status: 401, .. }))
    ));
    assert_eq!(waiting(&s.a.relay(&s.space)).unwrap(), vec![]);
}
