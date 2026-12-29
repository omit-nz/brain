//! The log, folder and merge interfaces as the plan freezes them: names and signatures. The
//! behaviour comes with Tasks 7, 8, 9 and 15, and nothing here calls it.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use brain_note::Vault;
use brain_seal::Change;
use brain_sync::folder::{
    Arrived, Changed, Conflict, Excluded, FolderError, Here, Judge, LeftOut, Why, apply, excluded,
    local_changes, safe_path,
};
use brain_sync::keys::{Access, Keys, Secrets, SystemSecrets};
use brain_sync::merge::merge;
use brain_sync::testing::{FakePushes, FakeTransport, InjectedWaiter, MemorySecrets};
use brain_sync::{
    Applied, Local, Pulled, Pushed, SkipReason, Skipped, State, SyncError, Transport, pull, push,
};
use brain_wire::{Id, Refused};

type Pulling = Result<Pulled, SyncError>;
type Pushing = Result<Pushed, SyncError>;
type PushFn =
    fn(&State, &dyn Transport, &Access, Id, &Keys, &[Local], &dyn Fn(Id) -> bool) -> Pushing;
type Applying = Result<Arrived, FolderError>;
type Reading = Result<Changed, FolderError>;

#[test]
fn a_log_is_pulled_and_pushed_through_a_transport() {
    let _: fn(&State, &dyn Transport, &Access, Id, &Keys) -> Pulling = pull;
    let _: PushFn = push;
    // A push says which entries it made, which files the relay would not take and which might no
    // longer go. Every field is named, so a fourth does not compile here until it is placed.
    let _ = |pushed: Pushed| {
        let Pushed {
            seqs,
            left_out,
            held_back,
        } = pushed;
        let _: (Vec<u64>, Vec<Id>, Vec<Id>) = (seqs, left_out, held_back);
    };
}

/// A pull reports how far it read, so a pass of control entries or of skipped ones still moves the
/// cursor, what it skipped and why, and whether the log is held or goes on. Every field is
/// named, so a sixth does not compile here until it is placed.
#[test]
fn a_pull_says_how_far_it_read_what_it_skipped_and_whether_it_is_held() {
    let _ = |pulled: Pulled| -> (Vec<Applied>, u64, Vec<Skipped>, bool, bool) {
        let Pulled {
            applied,
            cursor,
            skipped,
            held,
            more,
        } = pulled;
        (applied, cursor, skipped, held, more)
    };
    // Every field of an applied change is named too.
    let _ = |applied: Applied| {
        let Applied {
            seq,
            device,
            at_ms,
            change,
            body,
        } = applied;
        let _: (u64, Id, u64) = (seq, device, at_ms);
        let _: (Change, Option<Vec<u8>>) = (change, body);
    };
    let _ = |skipped: Skipped| -> (u64, Option<Id>, SkipReason) {
        let Skipped { seq, file, why } = skipped;
        (seq, file, why)
    };
    let _ = |why: SkipReason| match why {
        SkipReason::BadSignature
        | SkipReason::AuthorRefused
        | SkipReason::UnknownSigner
        | SkipReason::DoesNotOpen => (),
    };
}

/// A compile check, with nothing to run: an exhaustive match on the real enum, so a ninth
/// variant does not compile here until it is placed, and a caller that handles eight learns of it
/// then.
#[test]
fn a_ninth_way_for_a_sync_to_fail_does_not_compile_until_it_is_placed() {
    let _ = |error: SyncError| match error {
        SyncError::Conflict
        | SyncError::Offline
        | SyncError::ClockWrong
        | SyncError::TicketExpired
        | SyncError::Forked
        | SyncError::Removed
        | SyncError::Refused(_) => (),
        // `sync.db` failed, with what it said: this computer's fault, not the relay's.
        SyncError::Store(said) => {
            let _: String = said;
        }
    };
}

#[test]
fn a_folder_is_read_and_written_by_its_keepers() {
    let _ = |here: Here| -> (PathBuf, String) {
        let Here { save, computer } = here;
        (save, computer)
    };
    fn is_value<T: Clone + std::fmt::Debug + Eq>() {}
    is_value::<Here>();
    let _: fn(&State, &Vault, &Path, Id, &Here, Judge<'_>) -> Reading = local_changes;
    let _: fn(&State, &Vault, &Path, Id, &Pulled, &Here) -> Applying = apply;
    let _: fn(&str) -> Result<PathBuf, Refused> = safe_path;
    let _: fn(&Vault, &Path, &Path, &[u8]) -> Option<Excluded> = excluded;
}

#[test]
fn a_pass_says_what_it_left_out_and_why() {
    fn is_value<T: Clone + std::fmt::Debug + Eq>() {}
    is_value::<LeftOut>();
    is_value::<Changed>();
    is_value::<Arrived>();
    fn is_copy<T: Copy + std::fmt::Debug + Eq>() {}
    is_copy::<Why>();
    let _ = |changed: Changed| {
        let Changed {
            changes,
            left_out,
            asked,
        } = changed;
        let _: (Vec<Local>, Vec<LeftOut>) = (changes, left_out);
        let _: HashMap<Id, (PathBuf, [u8; 32])> = asked;
    };
    let _ = |arrived: Arrived| {
        let Arrived {
            conflicts,
            left_out,
        } = arrived;
        let _: (Vec<Conflict>, Vec<LeftOut>) = (conflicts, left_out);
    };
    let _ = |left_out: LeftOut| {
        let LeftOut { path, why } = left_out;
        let _: (PathBuf, Why) = (path, why);
    };
    let _ = |why: Why| match why {
        Why::Excluded(excluded) => {
            let _: Excluded = excluded;
        }
        Why::Held | Why::NotRead | Why::Unreadable | Why::CannotWrite => (),
    };
}

#[test]
fn two_writers_of_a_note_merge_by_line() {
    let _: fn(&str, &str, &str) -> Option<String> = merge;
}

#[test]
fn secrets_are_kept_through_a_trait_the_tests_replace() {
    fn is_secrets<S: Secrets>() {}
    is_secrets::<SystemSecrets<'static>>();
    is_secrets::<MemorySecrets>();
    let _: fn(&Keys, &dyn Secrets) -> io::Result<()> = Keys::save;
    let _: fn(&dyn Secrets) -> io::Result<Option<Keys>> = Keys::load;
    let _: fn(&dyn Secrets) -> io::Result<()> = Keys::forget;
}

#[test]
fn the_fakes_stand_in_for_the_seams() {
    fn is_transport<T: Transport>() {}
    fn is_pushes<T: brain_sync::Pushes>() {}
    fn is_waiter<T: brain_sync::Waiter>() {}
    is_transport::<FakeTransport>();
    is_pushes::<FakePushes>();
    is_waiter::<InjectedWaiter>();
}
