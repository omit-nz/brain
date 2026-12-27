//! The joining, removal, wipe and recovery interfaces as the plan freezes them: names and
//! signatures. The behaviour comes with Tasks 10, 14 and 16, and nothing here calls it.

use std::path::PathBuf;

use anyhow::Result;
use brain_note::Vault;
use brain_seal::codes::JoinCode;
use brain_seal::join::Welcome;
use brain_seal::{Folder, JoinSeed, Receipt, Team};
use brain_sync::join::{Approved, Approving, Invite, JoinError, Joining, Pending, Polled, Whose};
use brain_sync::keys::{Access, Keys};
use brain_sync::recovery;
use brain_sync::remove::{Finding, Removal, audit, remove_device, remove_from_folder};
use brain_sync::wipe::{receipt, wipe};
use brain_sync::{State, Transport, Waiter};
use brain_wire::{Id, RecoveryState};

type Folders<'a> = &'a [(Id, PathBuf)];

type Challenges =
    fn(&mut Approving, &dyn Transport, &dyn Waiter, &Keys) -> Result<JoinCode, JoinError>;
type Approves =
    fn(Approving, &dyn Transport, &dyn Waiter, &State, &Keys, &str) -> Result<Approved, JoinError>;
type Resumes =
    fn(&dyn Transport, &dyn Waiter, &State, &Access, &Keys, Pending) -> Result<Welcome, JoinError>;

#[test]
fn joining_has_two_sides_and_a_welcome_at_the_end() {
    let _ = Invite {
        relay: "https://relay.example".into(),
        org: Id([1; 16]),
        log: None,
        ticket: "t".into(),
        inviter: [2; 32],
        genesis: [3; 32],
    };
    let _ = JoinError::Expired;
    let _ = Joining::start;
    let _ = Joining::poll;
    let _ = Joining::finish;
    let _ = |t: &dyn Transport, access: &Access, keys: &Keys, n: u64| -> Result<Approving, _> {
        Approving::open(t, access, keys, n)
    };
    let _: Challenges = Approving::challenge;
    let _: Approves = Approving::approve;
    let _: Resumes = Approving::resume;
    let _ = |approved: Approved| match approved {
        Approved::Welcome(welcome) => welcome.request,
        Approved::Waiting(Pending { request, .. }) => request,
    };
}

/// What the secret store keeps of an approval that waits for a second owner: the request number,
/// the join seed and the commitment, so `resume` can answer after a restart.
#[test]
fn a_waiting_approval_keeps_its_request_its_seed_and_the_commitment() {
    let _ = |pending: Pending| -> (u64, JoinSeed, [u8; 32]) {
        (pending.request, pending.ephemeral, pending.commitment)
    };
}

/// Fails to compile when `$ty` implements `$tr`: a type that does is ambiguous between the two
/// impls, which names no one `some_item`.
macro_rules! assert_not {
    ($ty:ty: $($tr:path),+) => {$({
        trait AmbiguousIfImpl<A> {
            fn some_item() {}
        }
        impl<T: ?Sized> AmbiguousIfImpl<()> for T {}
        impl<T: ?Sized + $tr> AmbiguousIfImpl<u8> for T {}
        let _ = <$ty as AmbiguousIfImpl<_>>::some_item;
    })+};
}

/// No code, seed or approval state prints or copies, and an invite does not print its ticket.
#[test]
fn join_secrets_do_not_print() {
    use std::fmt::Debug;
    assert_not!(JoinCode: Debug, Clone);
    assert_not!(Polled: Debug, Clone);
    assert_not!(Joining: Debug, Clone);
    assert_not!(Approving: Debug, Clone);
    assert_not!(Approved: Debug, Clone);
    assert_not!(Pending: Debug, Clone);
    let invite = Invite {
        relay: "https://relay.example".into(),
        org: Id([1; 16]),
        log: None,
        ticket: "TICKET-THE-RELAY-READ".into(),
        inviter: [2; 32],
        genesis: [3; 32],
    };
    let printed = format!("{invite:?} {invite:#?}");
    assert!(!printed.contains("TICKET-THE-RELAY-READ"), "{printed}");
    assert!(printed.contains("relay.example"));
}

#[test]
fn removal_and_the_wipe_keep_their_signatures() {
    let _ = Removal {
        done: vec![],
        waiting: vec![],
    };
    let _ = Finding::RevokeWithoutNewEpoch {
        folder: Id([0; 16]),
    };
    // The auditor names a folder by the id of its log, which the `Folder` it is given holds.
    let _ = |folder: &Folder, device: Id| Finding::MissingGrant {
        folder: Id(folder.log()),
        device,
    };
    let _ = remove_device;
    let _ = remove_from_folder;
    let _: fn(&Team, &[Folder]) -> Vec<Finding> = audit;
    let _: fn(&State, &Vault, Folders<'_>, &Keys) -> Result<()> = wipe;
    let _: fn(&State, &Keys, Id) -> Result<Option<Receipt>> = receipt;
}

#[test]
fn a_recovery_is_started_vetoed_and_released() {
    let _ = recovery::start;
    let _ = recovery::veto;
    let _ = recovery::release;
    let _: fn(&dyn Transport, &Access) -> Result<RecoveryState> = recovery::status;
}

/// The bytes the secret store keeps, and a later version or a cut one refused.
#[test]
fn a_waiting_approval_has_one_spelling_in_the_secret_store() {
    let mut bytes = vec![1, 0, 0, 0, 0, 0, 0, 0, 4];
    bytes.extend([0xa1; 32]);
    bytes.extend([0xc0; 32]);
    bytes.extend([0xd0; 16]);
    let pending = Pending::from_bytes(&bytes).unwrap();
    assert_eq!(pending.request, 4);
    assert_eq!(*pending.ephemeral.to_bytes(), [0xa1; 32]);
    assert_eq!(pending.commitment, [0xc0; 32]);
    assert_eq!(pending.device, [0xd0; 16]);
    assert_eq!(*pending.to_bytes(), bytes);
    let mut later = bytes.clone();
    later[0] = 2;
    for wrong in [&later[..], &bytes[..88], &[&bytes[..], &[0]].concat(), &[]] {
        assert!(Pending::from_bytes(wrong).is_err());
    }
}

#[test]
fn an_owner_says_whose_computer_is_joining() {
    let _ = |a: &mut Approving, t: &dyn Transport, state: &State, keys: &Keys, whose: Whose| {
        let name: Result<String, JoinError> = a.whose(t, state, keys, whose);
        name
    };
    let _ = [Whose::Existing([1; 16]), Whose::New("Ada".into())];
}
