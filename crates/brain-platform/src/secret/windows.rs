//! The Credential Manager. A credential is this computer's alone (`Local`): the store crate's
//! default, `Enterprise`, roams with a domain profile.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::Duration;

use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use windows_native_keyring_store::Store;
use windows_sys::Win32::Foundation::{
    LocalFree, WAIT_ABANDONED, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use zeroize::Zeroizing;

use super::{Service, entry, hash_of_id};

fn item(service: Service, account: &str) -> io::Result<Entry> {
    let local = HashMap::from([("persistence", "Local")]);
    Store::new()
        .and_then(|store| store.build(service.name(), account, Some(&local)))
        .map_err(entry::refused)
}

/// How long a call waits for its turn at the store before it is an error.
const TURN_WAIT: Duration = Duration::from_secs(10);

pub(super) fn store(service: Service, account: &str, secret: &[u8]) -> io::Result<()> {
    store_within(TURN_WAIT, service, account, secret)
}

pub(super) fn load(service: Service, account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    load_within(TURN_WAIT, service, account)
}

pub(super) fn forget(service: Service, account: &str) -> io::Result<()> {
    forget_within(TURN_WAIT, service, account)
}

fn store_within(limit: Duration, service: Service, account: &str, secret: &[u8]) -> io::Result<()> {
    in_turn(store_mutex()?, limit, || {
        entry::store(&item(service, account)?, secret)
    })
}

fn load_within(
    limit: Duration,
    service: Service,
    account: &str,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    in_turn(store_mutex()?, limit, || {
        entry::load_probed(account, || Ok(()), |account| item(service, account))
    })
}

fn forget_within(limit: Duration, service: Service, account: &str) -> io::Result<()> {
    in_turn(store_mutex()?, limit, || {
        entry::forget_probed(account, || Ok(()), |account| item(service, account))
    })
}

/// The one mutex of this user's calls to the store, in every process and every session.
fn store_mutex() -> io::Result<&'static OwnedHandle> {
    static MUTEX: OnceLock<OwnedHandle> = OnceLock::new();
    if let Some(mutex) = MUTEX.get() {
        return Ok(mutex);
    }
    let sid = this_user()?;
    let mutex = named_mutex(&store_mutex_name(&sid), &sid)?;
    Ok(MUTEX.get_or_init(|| mutex))
}

/// The SID the store's mutex is named after and opens to.
fn this_user() -> io::Result<String> {
    crate::fs::current_user_sid().map_err(turn_not_taken)
}

fn store_mutex_name(sid: &str) -> String {
    format!(r"Global\nz.omit.brain.secret-{sid}")
}

/// Never the system's own kind of error: a refusal here is not a locked store.
fn turn_not_taken(why: impl fmt::Display) -> io::Error {
    io::Error::other(format!("the secret store's turn could not be taken: {why}"))
}

/// The mutex of this name, made if there is none. One made here opens to the user of `sid`, run
/// as administrator or not. A call whose turn could not be taken fails with an error.
fn named_mutex(name: &str, sid: &str) -> io::Result<OwnedHandle> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (name, sddl) = (wide(name), wide(&format!("D:P(A;;GA;;;{sid})")));
    let mut descriptor = null_mut();
    // SAFETY: `sddl` is NUL-terminated and `descriptor` is a valid out pointer.
    let made = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    };
    if made == 0 {
        return Err(turn_not_taken(io::Error::last_os_error()));
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: `name` is NUL-terminated, and `attributes` and its descriptor outlive the call.
    let handle = unsafe { CreateMutexW(&attributes, 0, name.as_ptr()) };
    let mutex = if handle.is_null() {
        Err(turn_not_taken(io::Error::last_os_error()))
    } else {
        // SAFETY: a handle just made, owned by no one else.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    };
    // SAFETY: allocated by the conversion above, freed once.
    unsafe { LocalFree(descriptor) };
    mutex
}

/// What `call` answers while this thread holds `mutex`, or an error once `limit` has passed. A
/// mutex whose holder ended without a release counts as taken.
fn in_turn<T>(
    mutex: &OwnedHandle,
    limit: Duration,
    call: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    struct Held<'a>(&'a OwnedHandle);
    impl Drop for Held<'_> {
        fn drop(&mut self) {
            // SAFETY: this thread took the mutex below, and the handle is open.
            unsafe { ReleaseMutex(self.0.as_raw_handle()) };
        }
    }
    // SAFETY: a mutex handle that is open for the call.
    let _held = match unsafe {
        WaitForSingleObject(mutex.as_raw_handle(), limit.as_millis() as u32)
    } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Held(mutex),
        WAIT_TIMEOUT => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the secret store's turn could not be taken: another call has not ended, try again",
            ));
        }
        WAIT_FAILED => return Err(turn_not_taken(io::Error::last_os_error())),
        other => return Err(turn_not_taken(format!("the wait answered {other}"))),
    };
    call()
}

pub(super) fn machine_hash() -> [u8; 32] {
    hash_of_id([machine_guid()]).expect("this computer gave no machine id")
}

/// The id Windows writes when it is installed.
fn machine_guid() -> io::Result<String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"SOFTWARE\Microsoft\Cryptography");
    let value = wide("MachineGuid");
    let mut guid = [0u16; 64];
    let mut bytes = size_of_val(&guid) as u32;
    // SAFETY: both names end in a nul, `guid` is `bytes` long, and all outlive the call.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            guid.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // `bytes` counts the string's nul, which `hash_of_id` takes off.
    Ok(String::from_utf16_lossy(&guid[..bytes as usize / 2]))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::ptr::null_mut;
    use std::sync::mpsc;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{DuplicateHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::Security::{ImpersonateAnonymousToken, RevertToSelf};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, MUTEX_MODIFY_STATE, WaitForSingleObject,
    };

    use super::super::Service;
    use super::super::entry::probe_account;
    use super::{
        TURN_WAIT, forget, forget_within, in_turn, item, load, load_within, named_mutex, store,
        store_mutex, store_mutex_name, store_within, this_user,
    };
    use crate::fs::{Privacy, write_atomic};

    fn test_name(name: &str) -> String {
        format!(r"Global\nz.omit.brain.test-{name}-{}", std::process::id())
    }

    fn mutex(name: &str) -> OwnedHandle {
        named_mutex(&test_name(name), &crate::fs::current_user_sid().unwrap()).unwrap()
    }

    /// What a thread of its own gets for a turn at `mutex` with no wait. The thread that had the
    /// turn before must still run, or its end would pass for a release.
    fn turn_elsewhere(mutex: &OwnedHandle) -> io::Result<()> {
        std::thread::scope(|s| {
            s.spawn(|| in_turn(mutex, Duration::ZERO, || Ok(())))
                .join()
                .unwrap()
        })
    }

    /// What `test` answers while another thread holds the store's own mutex.
    fn while_held<T>(test: impl FnOnce() -> T) -> T {
        let (taken, is_taken) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        std::thread::scope(|s| {
            s.spawn(move || {
                in_turn(store_mutex().unwrap(), TURN_WAIT, || {
                    taken.send(()).unwrap();
                    // Ends when the test lets go of `release`, a failed test's too.
                    let _ = released.recv();
                    Ok(())
                })
            });
            is_taken.recv().expect("the holder got no turn");
            let answer = test();
            drop(release);
            answer
        })
    }

    /// With the store's own mutex held by another thread, each call runs out of time.
    #[test]
    fn every_call_takes_its_turn() {
        let account = format!("never-stored/turn-{}", std::process::id());
        let (now, service) = (Duration::ZERO, Service::Team);
        let answers = while_held(|| {
            [
                ("store", store_within(now, service, &account, b"made up")),
                ("load", load_within(now, service, &account).map(drop)),
                ("forget", forget_within(now, service, &account)),
            ]
        });
        // Clears what a store out of turn wrote.
        forget(Service::Team, &account).unwrap();
        for (call, answer) in answers {
            let kind = answer.map_err(|e| e.kind());
            assert_eq!(kind, Err(io::ErrorKind::TimedOut), "{call}");
        }
    }

    /// The folder the second process writes its mutex's name and its call's answer to.
    const SECOND_PROCESS: &str = "BRAIN_TEST_SECOND_PROCESS";
    const ANSWER: &str = "answer";

    /// While this process has its turn, a call of another process runs out of time.
    #[test]
    fn a_turn_holds_between_two_processes() {
        let home = tempfile::tempdir().unwrap();
        let ended = while_held(|| {
            Command::new(std::env::current_exe().unwrap())
                .args(["secret::windows::tests::second_process", "--exact"])
                .arg("--ignored")
                .env(SECOND_PROCESS, home.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        });
        assert!(ended.unwrap().success(), "the second process failed");
        let written = std::fs::read_to_string(home.path().join(ANSWER)).unwrap();
        let (name, answer) = written.split_once('\n').unwrap();
        assert_eq!(answer, timed_out(), "the call did not wait for its turn");
        assert!(name.starts_with(r"Global\"), "the name is one session's");
        let own = store_mutex_name(&this_user().unwrap());
        assert!(name == own, "the two processes name two mutexes");
    }

    fn timed_out() -> String {
        format!("{:?}", Err::<(), _>(io::ErrorKind::TimedOut))
    }

    #[test]
    #[ignore = "run by a_turn_holds_between_two_processes"]
    fn second_process() {
        let home = std::env::var_os(SECOND_PROCESS).expect("the test gives the folder");
        let account = format!("never-stored/second-{}", std::process::id());
        let answer = load_within(Duration::ZERO, Service::Team, &account)
            .map(drop)
            .map_err(|e| e.kind());
        let name = store_mutex_name(&this_user().unwrap());
        let text = format!("{name}\n{answer:?}");
        write_atomic(
            Path::new(&home),
            Path::new(ANSWER),
            text.as_bytes(),
            Privacy::Normal,
        )
        .unwrap();
    }

    /// Two handles of one name, as two processes have.
    #[test]
    fn a_wait_for_a_turn_that_runs_out_is_an_error() {
        let (first, second) = (mutex("held"), mutex("held"));
        let mut called = false;
        let answer = in_turn(&first, Duration::ZERO, || {
            Ok(std::thread::scope(|s| {
                s.spawn(|| {
                    in_turn(&second, Duration::ZERO, || {
                        called = true;
                        Ok(())
                    })
                })
                .join()
                .unwrap()
            }))
        })
        .unwrap();
        assert_eq!(answer.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(!called, "the call was made out of turn");
        turn_elsewhere(&second).unwrap();
    }

    #[test]
    fn a_panic_inside_a_turn_releases_it() {
        let mutex = mutex("panic");
        let turn = || {
            in_turn(&mutex, Duration::ZERO, || -> io::Result<()> {
                panic!("made up")
            })
        };
        assert!(catch_unwind(AssertUnwindSafe(turn)).is_err());
        turn_elsewhere(&mutex).unwrap();
    }

    /// The kind of a locked store's refusal has the person told to unlock it.
    fn assert_turn_not_taken(e: &io::Error) {
        assert_eq!(e.kind(), io::ErrorKind::Other, "{e}");
        assert!(e.to_string().contains("turn could not be taken"), "{e}");
    }

    #[test]
    fn a_mutex_that_may_not_be_opened_is_a_turn_not_taken() {
        let name = test_name("refused");
        // The system's own account alone may open this one.
        let _theirs = named_mutex(&name, "SY").unwrap();
        let e = named_mutex(&name, &crate::fs::current_user_sid().unwrap()).unwrap_err();
        assert_turn_not_taken(&e);
    }

    #[test]
    fn a_user_that_may_not_be_read_is_a_turn_not_taken() {
        // On a thread of its own, which ends as the anonymous user if the way back fails.
        let answer = std::thread::spawn(|| {
            // SAFETY: the pseudo handle of this thread needs no closing.
            let done = unsafe { ImpersonateAnonymousToken(GetCurrentThread()) };
            assert_ne!(done, 0, "{}", io::Error::last_os_error());
            let answer = this_user();
            // SAFETY: it takes nothing and ends what began above on this thread.
            unsafe { RevertToSelf() };
            answer
        })
        .join()
        .unwrap();
        assert_turn_not_taken(&answer.unwrap_err());
    }

    #[test]
    fn a_descriptor_that_may_not_be_made_is_a_turn_not_taken() {
        let e = named_mutex(&test_name("descriptor"), "not a user").unwrap_err();
        assert_turn_not_taken(&e);
    }

    /// The handle may release the mutex and may not wait for it.
    #[test]
    fn a_wait_that_is_refused_is_a_turn_not_taken() {
        let whole = mutex("no-wait");
        let mut handle = null_mut();
        // SAFETY: the pseudo handle of this process, an open mutex and a valid out pointer.
        let done = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                whole.as_raw_handle(),
                GetCurrentProcess(),
                &mut handle,
                MUTEX_MODIFY_STATE,
                0,
                0,
            )
        };
        assert_ne!(done, 0, "{}", io::Error::last_os_error());
        // SAFETY: a handle just made, owned by no one else.
        let part = unsafe { OwnedHandle::from_raw_handle(handle) };
        let e = in_turn(&part, Duration::ZERO, || Ok(())).unwrap_err();
        assert_turn_not_taken(&e);
    }

    #[test]
    fn a_mutex_its_holder_never_released_is_taken() {
        let (first, second) = (mutex("abandoned"), mutex("abandoned"));
        std::thread::spawn(move || {
            // SAFETY: a mutex handle that is open for the call.
            let took = unsafe { WaitForSingleObject(first.as_raw_handle(), 0) };
            assert_eq!(took, WAIT_OBJECT_0);
        })
        .join()
        .unwrap();
        assert_eq!(in_turn(&second, Duration::ZERO, || Ok(7)).unwrap(), 7);
        // It was released again, for a thread that is not this one.
        turn_elsewhere(&second).unwrap();
    }

    #[test]
    fn a_credential_stays_on_this_computer() {
        let account = format!("never-stored/local-{}", std::process::id());
        for service in [Service::Team, Service::Sync, Service::Feed] {
            store(service, &account, b"a made-up secret").unwrap();
            let held = item(service, &account).unwrap().get_attributes();
            forget(service, &account).unwrap();
            assert_eq!(held.unwrap()["persistence"], "Local");
        }
    }

    /// Something left where the probe writes is gone once the probe has run.
    #[test]
    fn nothing_is_taken_to_be_missing_before_a_write_is_accepted() {
        let absent = format!("never-stored/absent-{}", std::process::id());
        let probe = probe_account();
        /// Takes what was left there out however the test ends.
        struct Forget<'a>(&'a str);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                let _ = forget(Service::Team, self.0);
            }
        }
        let _left = Forget(&probe);
        for call in [
            |a: &str| load(Service::Team, a).map(drop),
            |a: &str| forget(Service::Team, a),
        ] {
            store(Service::Team, &probe, b"left here").unwrap();
            call(&absent).unwrap();
            assert!(
                load(Service::Team, &probe).unwrap().is_none(),
                "no write was asked"
            );
        }
    }
}
