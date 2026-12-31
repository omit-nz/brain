//! What is Linux's own. The tests of a real Secret Service use its default keyring, and one locks
//! it, so they are ignored, and CI's Linux job runs them in throwaway ones.

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixListener;
use std::process::Command;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE, Service};
use secret_service::EncryptionType;
use secret_service::blocking::SecretService;
use sha2::{Digest, Sha256};
use zbus::blocking::connection::Builder;
use zbus::fdo;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

/// The bus itself, which greets a new connection.
struct Bus;

#[zbus::interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn hello(&self) -> String {
        ":1.1".into()
    }
}

/// What a bus says to the first call to the Secret Service, and the session that call asked for.
struct Secrets {
    answer: fdo::Error,
    asked: Sender<String>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Secrets {
    fn open_session(
        &self,
        algorithm: &str,
        _input: Value<'_>,
    ) -> fdo::Result<(OwnedValue, OwnedObjectPath)> {
        self.asked.send(algorithm.into()).unwrap();
        Err(self.answer.clone())
    }
}

const KIND: &str = "BRAIN_TEST_SECRET_KIND";

/// Asks for an item in a process of its own, whose session bus is at `address`.
fn is_refused_as(address: &str, kind: ErrorKind) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["secret_linux::asks_a_bus", "--exact", "--ignored"])
        .env_remove("BRAIN_TEST_SECRETS")
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env(KIND, format!("{kind:?}"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{address}: {said}"
    );
}

#[test]
#[ignore = "run by the tests of what a bus that fails reads as"]
fn asks_a_bus() {
    let home = tempfile::tempdir().unwrap();
    let err = secret::load_in(Service::Team, &Dirs::from_home(home.path()), "seed").unwrap_err();
    assert_eq!(
        format!("{:?}", err.kind()),
        std::env::var(KIND).unwrap(),
        "{err}"
    );
}

/// A caller says there is no store for `Unsupported`, so only no session bus may read as that.
#[test]
fn only_a_missing_session_bus_is_no_store() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| format!("unix:path={}", dir.path().join(name).display());
    // A socket nothing listens on, as a session that has ended leaves.
    drop(UnixListener::bind(dir.path().join("left")).unwrap());
    let dropping = UnixListener::bind(dir.path().join("dropping")).unwrap();
    std::thread::spawn(move || dropping.incoming().for_each(drop));

    is_refused_as("disabled:", ErrorKind::Unsupported);
    is_refused_as(&at("nothing"), ErrorKind::Unsupported);
    is_refused_as(&at("left"), ErrorKind::Unsupported);
    is_refused_as(&at("dropping"), ErrorKind::Other);
}

/// As `only_a_missing_session_bus_is_no_store`, for the service on a bus. No secret is read over
/// the connection that asks, so it asks for no key exchange.
#[test]
#[allow(deprecated)] // `unix_stream`, as in `screen_linux`
fn only_a_missing_secret_service_is_no_store() {
    let none = || String::from("made up");
    for (n, (answer, kind)) in [
        (fdo::Error::ServiceUnknown(none()), ErrorKind::Unsupported),
        (fdo::Error::NameHasNoOwner(none()), ErrorKind::Unsupported),
        (fdo::Error::AccessDenied(none()), ErrorKind::Other),
        (fdo::Error::SpawnExecFailed(none()), ErrorKind::Other),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("bus");
        let listener = UnixListener::bind(&socket).unwrap();
        let (asked, session) = mpsc::channel();
        // The connection is the thread's answer, so it lasts as long as the handle.
        let _bus = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            Builder::unix_stream(stream)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop/DBus", Bus)
                .unwrap()
                .serve_at("/org/freedesktop/secrets", Secrets { answer, asked })
                .unwrap()
                .build()
                .unwrap()
        });
        is_refused_as(&format!("unix:path={}", socket.display()), kind);
        assert_eq!(session.try_recv().as_deref(), Ok("plain"), "answer {n}");
    }
}

#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash();
    assert_eq!(hash, secret::machine_hash());
    let id = std::fs::read_to_string("/etc/machine-id")
        .or_else(|_| std::fs::read_to_string("/var/lib/dbus/machine-id"))
        .unwrap();
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(id.trim())));
}

/// A bus that takes the connection and never says a word, as a hung service is.
#[test]
fn a_secret_service_that_never_answers_is_given_up_on() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("bus");
    let _silent = UnixListener::bind(&socket).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["secret_linux::asks_a_silent_bus", "--exact", "--ignored"])
        .env_remove("BRAIN_TEST_SECRETS")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", socket.display()),
        )
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let begun = Instant::now();
    let done = loop {
        if let Some(done) = child.try_wait().unwrap() {
            break done;
        }
        if begun.elapsed() > Duration::from_secs(60) {
            child.kill().unwrap();
            panic!("the call never came back");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut said = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(
        done.success() && said.contains("1 passed"),
        "{done}: {said}"
    );
}

#[test]
#[ignore = "run by a_secret_service_that_never_answers_is_given_up_on"]
fn asks_a_silent_bus() {
    let home = tempfile::tempdir().unwrap();
    let err = secret::load_in(Service::Team, &Dirs::from_home(home.path()), "seed").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "{err}");
}

#[test]
#[ignore = "locks the default keyring: CI's Linux job runs it in a throwaway one"]
fn a_secret_service_keeps_secrets_and_a_locked_one_is_refused() {
    assert_throwaway();
    crate::secret::round_trip();
    crate::secret::two_folders();
    crate::secret::two_services();
    crate::secret::released_keys_are_found();

    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    secret::store_in(Service::Team, &dirs, "seed", &[0xff, 0x00, 0x80]).unwrap();
    let service = SecretService::connect(EncryptionType::Plain).unwrap();
    let ours = service
        .search_items(HashMap::from([("service", SERVICE)]))
        .unwrap();
    assert_eq!(ours.unlocked.len(), 1);
    let raw = ours.unlocked[0].get_secret().unwrap();
    assert!(
        std::str::from_utf8(&raw).is_ok(),
        "KDE's wallet keeps only text: {raw:?}"
    );

    service.get_default_collection().unwrap().lock().unwrap();
    let answers = [
        (
            "store",
            secret::store_in(Service::Team, &dirs, "seed", b"newer"),
        ),
        (
            "load",
            secret::load_in(Service::Team, &dirs, "seed").map(drop),
        ),
        (
            "load of nothing",
            secret::load_in(Service::Team, &dirs, "none").map(drop),
        ),
        ("forget", secret::forget_in(Service::Team, &dirs, "seed")),
        (
            "load of a feed's key",
            secret::load_in(Service::Feed, &dirs, "seed").map(drop),
        ),
        (
            "forget of nothing",
            secret::forget_in(Service::Team, &dirs, "none"),
        ),
    ];
    for (call, answer) in answers {
        let err = answer.expect_err(call);
        assert!(
            err.to_string().contains("keyring is locked"),
            "{call}: {err}"
        );
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{call}");
    }

    // The default keyring is now another, open one, and the item is in the locked one.
    let moved = Command::new("dbus-send")
        .args(["--session", "--print-reply"])
        .args(["--dest=org.freedesktop.secrets", "/org/freedesktop/secrets"])
        .args(["org.freedesktop.Secret.Service.SetAlias", "string:default"])
        .arg("objpath:/org/freedesktop/secrets/collection/session")
        .output()
        .unwrap();
    assert!(moved.status.success(), "{moved:?}");
    let err = secret::load_in(Service::Team, &dirs, "seed").expect_err("an item that is locked");
    assert!(err.to_string().contains("keyring is locked"), "{err}");
}

#[test]
#[ignore = "needs a Secret Service where no keyring was made: CI's Linux job runs it in one"]
fn a_secret_service_with_no_default_keyring_is_refused() {
    assert_throwaway();
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let answers = [
        (
            "store",
            secret::store_in(Service::Team, &dirs, "seed", b"not kept"),
        ),
        (
            "load",
            secret::load_in(Service::Team, &dirs, "seed").map(drop),
        ),
        ("forget", secret::forget_in(Service::Team, &dirs, "seed")),
    ];
    for (call, answer) in answers {
        let err = answer.expect_err(call);
        assert!(
            err.to_string().contains("no default keyring"),
            "{call}: {err}"
        );
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported, "{call}");
    }
}

/// These tests use the default keyring as their own and one locks it, so they run only where the
/// keyring is made for them. A new session bus does not move the keyring files: they are under the
/// home folder.
pub(crate) fn assert_throwaway() {
    assert_eq!(
        std::env::var("BRAIN_TEST_THROWAWAY_KEYRING").as_deref(),
        Ok("1"),
        "this test is for a throwaway keyring"
    );
    for home in ["HOME", "XDG_DATA_HOME"] {
        let held = std::env::var_os(home).map(std::path::PathBuf::from);
        assert!(
            held.is_some_and(|held| held.starts_with(std::env::temp_dir())),
            "{home} is not a temporary folder: this may be your own keyring"
        );
    }
}
