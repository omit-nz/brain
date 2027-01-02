//! The secret store behind its four calls. Where a test may not use this system's store (a test
//! binary on a Mac, a Linux machine with no Secret Service), a debug build's files stand in for it,
//! in a process of its own so the variable that asks for them is no other test's.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Command;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, FEED_SERVICE, SERVICE, Service};
use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

#[test]
fn the_secret_store_keeps_its_four_signatures() {
    let _: fn(&Dirs, &str, &[u8]) -> io::Result<()> = secret::store;
    let _: fn(&Dirs, &str) -> Loaded = secret::load;
    let _: fn(&Dirs, &str) -> io::Result<()> = secret::forget;
    let _: fn() -> [u8; 32] = secret::machine_hash;
}

#[test]
fn sync_and_the_feed_have_services_of_their_own() {
    assert_eq!(SERVICE, "nz.omit.brain.sync");
    assert_eq!(FEED_SERVICE, "nz.omit.brain.feed");
}

/// Team sync, `store`'s items and the feed keep an item of one name apart.
pub fn two_services() {
    let at = Scratch::new();
    let of = |service| {
        secret::load_in(service, &at.dirs, "seed")
            .unwrap()
            .map(|held| held.to_vec())
    };
    let all = [Service::Team, Service::Sync, Service::Feed];
    for (n, service) in all.into_iter().enumerate() {
        secret::store_in(service, &at.dirs, "seed", &[n as u8]).unwrap();
    }
    for (n, service) in all.into_iter().enumerate() {
        assert_eq!(of(service), Some(vec![n as u8]), "{service:?}");
        secret::forget_in(service, &at.dirs, "seed").unwrap();
        assert_eq!(of(service), None, "{service:?}");
    }
}

#[test]
fn two_services_never_share_a_secret() {
    in_files("two_services_in_files");
    #[cfg(windows)]
    two_services();
}

#[test]
#[ignore = "run by two_services_never_share_a_secret"]
fn two_services_in_files() {
    two_services();
}

/// What a test of the Mac's login keychain prints in place of running, or nothing where it runs.
/// That keychain is a person's own, and a call to it can stop at a window nobody sees and hold up
/// the whole Mac. A runner GitHub hosts is made for one job and thrown away. Off a Mac the store a
/// test reaches is not this one.
fn skip_line(test: &str, mac: bool, runner: Option<&OsStr>) -> Option<String> {
    (mac && runner != Some(OsStr::new("github-hosted"))).then(|| {
        format!(
            "SKIPPED {test}: it uses the login keychain, and runs only on a runner GitHub hosts"
        )
    })
}

/// Whether this is a GitHub job on a Mac that does not say what its runner is. An empty name says
/// no more than an absent one.
fn no_runner_named(mac: bool, github_job: bool, runner: Option<&OsStr>) -> bool {
    mac && github_job && runner.is_none_or(OsStr::is_empty)
}

/// What the door fails with in such a job.
const NO_RUNNER: &str = "this GitHub job names no runner in RUNNER_ENVIRONMENT";

/// The one door to a body that reaches the Mac's login keychain. A GitHub job that does not say
/// what its runner is fails, so that CI never skips these without a sound.
fn where_the_keychain_is_thrown_away(test: &str, body: fn()) {
    let mac = cfg!(target_os = "macos");
    let runner = std::env::var_os("RUNNER_ENVIRONMENT");
    let github_job = std::env::var_os("GITHUB_ACTIONS").is_some();
    assert!(
        !no_runner_named(mac, github_job, runner.as_deref()),
        "{test}: {NO_RUNNER}"
    );
    match skip_line(test, mac, runner.as_deref()) {
        Some(line) => eprintln!("{line}"),
        None => body(),
    }
}

/// Run by the test below, each time with a runner of its own. The body reaches nothing.
#[test]
#[ignore = "run by the_door_opens_only_on_a_hosted_runner"]
fn a_body_behind_the_door() {
    where_the_keychain_is_thrown_away("a_body_behind_the_door", || println!("the body ran"));
}

#[test]
fn the_door_opens_only_on_a_hosted_runner() {
    let mac = cfg!(target_os = "macos");
    // The runner, whether this is a GitHub job, and whether the body runs on a Mac.
    for (runner, actions, opens) in [
        (None, false, false),
        (Some("self-hosted"), true, false),
        (Some("github-hosted"), true, true),
        (None, true, false),
        (Some(""), true, false),
    ] {
        let mut run = Command::new(std::env::current_exe().unwrap());
        run.args(["secret::a_body_behind_the_door", "--exact", "--ignored"])
            .arg("--nocapture")
            .env_remove("RUNNER_ENVIRONMENT")
            .env_remove("GITHUB_ACTIONS");
        if let Some(runner) = runner {
            run.env("RUNNER_ENVIRONMENT", runner);
        }
        if actions {
            run.env("GITHUB_ACTIONS", "true");
        }
        let out = run.output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        let case = format!("{runner:?}, actions {actions}: {said}\n{err}");
        let silent_ci = mac && actions && runner.is_none_or(str::is_empty);
        assert_eq!(said.contains("the body ran"), !mac || opens, "{case}");
        assert_eq!(
            err.contains("SKIPPED a_body_behind_the_door"),
            mac && !opens && !silent_ci,
            "{case}"
        );
        assert_eq!(out.status.success(), !silent_ci, "{case}");
        let refused = err.contains(&format!("a_body_behind_the_door: {NO_RUNNER}"));
        assert_eq!(refused, silent_ci, "{case}");
    }
}

/// The child above fails on a Mac alone, so what it goes by is held here on every system.
#[test]
fn a_github_job_on_a_mac_has_to_name_its_runner() {
    for (mac, github_job, runner, fails) in [
        (true, true, None, true),
        (true, true, Some(""), true),
        (true, true, Some("self-hosted"), false),
        (true, true, Some("github-hosted"), false),
        (true, false, None, false),
        (true, false, Some(""), false),
        (false, true, None, false),
        (false, true, Some(""), false),
    ] {
        assert_eq!(
            no_runner_named(mac, github_job, runner.map(OsStr::new)),
            fails,
            "mac {mac}, GitHub job {github_job}, runner {runner:?}"
        );
    }
}

#[test]
fn only_a_hosted_runner_reaches_the_login_keychain() {
    let on_a_mac = |runner: Option<&str>| skip_line("a_test", true, runner.map(OsStr::new));
    for runner in [None, Some(""), Some("self-hosted"), Some("true")] {
        assert_eq!(
            on_a_mac(runner).as_deref(),
            Some(
                "SKIPPED a_test: it uses the login keychain, and runs only on a runner GitHub hosts"
            ),
            "{runner:?}"
        );
    }
    assert_eq!(on_a_mac(Some("github-hosted")), None);
    assert_eq!(skip_line("a_test", false, None), None);
}

/// Whether nextest shows what `secret::{name}` prints when it passes: an override that is for that
/// test by name, in a filter of names joined by `|`, sets `success-output` to a value that shows it.
fn output_is_shown(nextest: &str, name: &str) -> bool {
    let config: toml::Table = toml::from_str(nextest).unwrap();
    let named = format!("test(=secret::{name})");
    let overrides = config["profile"]["default"]["overrides"].as_array();
    overrides.unwrap().iter().any(|entry| {
        let text = |key| entry.get(key).and_then(toml::Value::as_str);
        text("filter").is_some_and(|f| f.split('|').any(|one| one.trim() == named))
            && matches!(
                text("success-output"),
                Some("final" | "immediate" | "immediate-final")
            )
    })
}

#[test]
fn an_override_shows_a_skip_only_with_success_output() {
    let with = |filter: &str, rest: &str| {
        format!("[[profile.default.overrides]]\nfilter = '{filter}'\n{rest}\n")
    };
    let both = "test(=secret::other) | test(=secret::a_test)";
    for (filter, rest, shown) in [
        (both, "success-output = 'final'", true),
        (both, "success-output = 'immediate'", true),
        (both, "success-output = 'immediate-final'", true),
        (both, "success-output = 'never'", false),
        (both, "failure-output = 'final'", false),
        (both, "", false),
        ("test(=secret::other)", "success-output = 'final'", false),
        (
            "not test(=secret::a_test)",
            "success-output = 'final'",
            false,
        ),
    ] {
        let config = with(filter, rest);
        assert_eq!(output_is_shown(&config, "a_test"), shown, "{config}");
    }
}

/// Read from the source: running an unguarded one to find out is the harm. It holds these two, and
/// a new test of the login keychain has to be added here.
#[test]
fn the_two_login_keychain_bodies_are_reached_only_through_the_door() {
    let source = include_str!("secret.rs").replace("\r\n", "\n");
    let nextest = include_str!("../../../../.config/nextest.toml");
    for (door, body) in [
        (
            "the_mac_keychain_keeps_and_forgets_a_feed_key",
            "a_feed_key_is_kept_and_forgotten",
        ),
        ("released_keys_are_found", "look_for_released_keys"),
    ] {
        let opening = format!("fn {door}() {{\n");
        let (_, rest) = source.split_once(&opening).expect(door);
        let (whole, _) = rest.split_once("\n}\n").expect(door);
        let whole: String = whole.split_whitespace().collect();
        assert_eq!(
            whole.replace(",)", ")"),
            format!("where_the_keychain_is_thrown_away(\"{door}\",{body});"),
            "{door} is more than the door"
        );
        let called = format!("{body}()");
        assert_eq!(
            source.matches(&called).count(),
            1,
            "{body} is called past the door"
        );
    }
    // A skip is only seen where nextest shows a passing test's output.
    for name in [
        "the_mac_keychain_keeps_and_forgets_a_feed_key",
        "keys_a_released_brain_kept_are_found",
    ] {
        assert!(
            output_is_shown(nextest, name),
            "no override in .config/nextest.toml shows what {name} prints"
        );
    }
}

/// The test binary is not signed with a provisioning profile, as brain is not: Apple's protected
/// store refuses both with -34018, the login keychain takes them.
#[cfg(target_os = "macos")]
#[test]
fn the_mac_keychain_keeps_and_forgets_a_feed_key() {
    where_the_keychain_is_thrown_away(
        "the_mac_keychain_keeps_and_forgets_a_feed_key",
        a_feed_key_is_kept_and_forgotten,
    );
}

#[cfg(target_os = "macos")]
fn a_feed_key_is_kept_and_forgotten() {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let name = "round-trip-test";

    /// Takes the test's item out of the real login keychain however the test ends, a panic too.
    struct Forget<'a>(&'a Dirs, &'a str);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            let _ = secret::forget_in(Service::Feed, self.0, self.1);
        }
    }

    let forget = Forget(&dirs, name);
    secret::store_in(Service::Feed, &dirs, name, b"not a real key").unwrap();
    let back = secret::load_in(Service::Feed, &dirs, name).unwrap();
    assert_eq!(
        back.as_deref().map(Vec::as_slice),
        Some(&b"not a real key"[..])
    );
    drop(forget);
    assert!(
        secret::load_in(Service::Feed, &dirs, name)
            .unwrap()
            .is_none()
    );
}

/// Items in the form brain 0.14 wrote a feed's key, which `store` uses too, every part of the
/// lookup a plain value: the service, the account (`name.` then eight bytes of the SHA-256 of the data folder's
/// path as spelled), the login keychain on macOS, and the bytes as they are. On Linux this runs in
/// the throwaway keyring of `secret_linux`.
pub fn released_keys_are_found() {
    where_the_keychain_is_thrown_away("released_keys_are_found", look_for_released_keys);
}

fn look_for_released_keys() {
    // A folder no install has, and the first eight bytes of the SHA-256 of its path.
    let mut dirs = Dirs::from_home(Path::new("/nowhere"));
    dirs.data = "/brain-released-form-test".into();

    /// Takes the item out of the real store however the test ends.
    struct Forget(Entry);
    impl Drop for Forget {
        fn drop(&mut self) {
            let _ = self.0.delete_credential();
        }
    }

    // The feed's key, as 0.14.1 wrote it, and the screen store's, as `secret::store` writes it.
    // Each name carries this process's id, so two runs on one machine never share an item.
    for (service, name, at) in [
        ("nz.omit.brain.feed", "zernio-key", Some(Service::Feed)),
        ("nz.omit.brain.sync", "screen", None),
    ] {
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new().unwrap();
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new().unwrap();
        #[cfg(target_os = "linux")]
        let store = zbus_secret_service_keyring_store::Store::new().unwrap();
        #[cfg(windows)]
        let modifiers = std::collections::HashMap::from([("persistence", "Local")]);
        #[cfg(windows)]
        let modifiers = Some(&modifiers);
        #[cfg(not(windows))]
        let modifiers = None;
        let name = &format!("{name}-{}", std::process::id());
        let account = format!("{name}.ad74d218f4c311f5");
        let old = Forget(store.build(service, &account, modifiers).unwrap());
        old.0.set_secret(b"not a real key").unwrap();

        let found = match at {
            Some(service) => secret::load_in(service, &dirs, name),
            None => secret::load(&dirs, name),
        };
        assert_eq!(
            found.unwrap().as_deref().map(Vec::as_slice),
            Some(&b"not a real key"[..]),
            "{name}"
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn keys_a_released_brain_kept_are_found() {
    released_keys_are_found();
}

/// Whether a scratch folder's items may be made here. On a Mac only the files may stand in, or an
/// ignored child run by hand would reach the login keychain, and only a debug build has them: a
/// release build does not read the variable.
fn scratch_allowed(mac: bool, debug: bool, asked: Option<&OsStr>) -> bool {
    !mac || (debug && asked == Some(OsStr::new("1")))
}

#[test]
fn on_a_mac_only_a_debug_build_asked_for_files_makes_a_scratch_folder() {
    for asked in [None, Some(""), Some("0"), Some("true"), Some("1")] {
        for (mac, debug, allowed) in [
            (false, false, true),
            (false, true, true),
            (true, false, false),
            (true, true, asked == Some("1")),
        ] {
            assert_eq!(
                scratch_allowed(mac, debug, asked.map(OsStr::new)),
                allowed,
                "mac {mac}, debug {debug}, asked {asked:?}"
            );
        }
    }
}

/// A scratch data folder whose items are forgotten on the way out, a failed test's included: on
/// Windows and Linux they are in the store of whoever runs it.
struct Scratch {
    _home: tempfile::TempDir,
    dirs: Dirs,
}

impl Scratch {
    fn new() -> Scratch {
        assert!(
            scratch_allowed(
                cfg!(target_os = "macos"),
                cfg!(debug_assertions),
                std::env::var_os("BRAIN_TEST_SECRETS").as_deref()
            ),
            "run this in a debug build through its parent test, which asks for the stand-in files"
        );
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        Scratch { _home: home, dirs }
    }

    fn load(&self) -> Option<Vec<u8>> {
        secret::load_in(Service::Team, &self.dirs, "seed")
            .unwrap()
            .map(|held| held.to_vec())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for service in [Service::Team, Service::Sync, Service::Feed] {
            let _ = secret::forget_in(service, &self.dirs, "seed");
        }
    }
}

/// Every byte value, so a store that keeps only text fails the round trip.
fn seed() -> Vec<u8> {
    (0..=255).collect()
}

pub fn round_trip() {
    let at = Scratch::new();
    assert_eq!(at.load(), None);
    secret::forget_in(Service::Team, &at.dirs, "seed").expect("forgetting what was never stored");
    secret::store_in(Service::Team, &at.dirs, "seed", b"an older one").unwrap();
    secret::store_in(Service::Team, &at.dirs, "seed", &seed()).unwrap();
    assert_eq!(at.load(), Some(seed()));
    secret::forget_in(Service::Team, &at.dirs, "seed").unwrap();
    assert_eq!(at.load(), None);
}

pub fn two_folders() {
    let (a, b) = (Scratch::new(), Scratch::new());
    secret::store_in(Service::Team, &a.dirs, "seed", b"the first folder's").unwrap();
    assert_eq!(b.load(), None);
    secret::store_in(Service::Team, &b.dirs, "seed", b"the second folder's").unwrap();
    assert_eq!(a.load().as_deref(), Some(&b"the first folder's"[..]));
    secret::forget_in(Service::Team, &a.dirs, "seed").unwrap();
    assert_eq!(a.load(), None);
    assert_eq!(b.load().as_deref(), Some(&b"the second folder's"[..]));
}

/// The file stand-in is a debug build's alone.
fn in_files(child: &str) {
    if cfg!(debug_assertions) {
        alone(child, Some("1"));
    }
}

/// Runs the ignored test `child` in a process of its own, with `BRAIN_TEST_SECRETS` as `asked`,
/// and no session bus for a Secret Service to be on.
fn alone(child: &str, asked: Option<&str>) {
    let mut run = Command::new(std::env::current_exe().unwrap());
    run.args([&format!("secret::{child}"), "--exact", "--ignored"])
        .env_remove("BRAIN_TEST_SECRETS")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
    if let Some(asked) = asked {
        run.env("BRAIN_TEST_SECRETS", asked);
    }
    let out = run.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_secret_comes_back_and_is_forgotten() {
    in_files("round_trip_in_files");
    // Windows always has a store a test may use; Linux's is in `secret_linux`.
    #[cfg(windows)]
    round_trip();
}

#[test]
#[ignore = "run by a_secret_comes_back_and_is_forgotten"]
fn round_trip_in_files() {
    round_trip();
}

#[test]
fn two_data_folders_never_share_a_secret() {
    in_files("two_folders_in_files");
    #[cfg(windows)]
    two_folders();
}

#[test]
#[ignore = "run by two_data_folders_never_share_a_secret"]
fn two_folders_in_files() {
    two_folders();
}

/// Set for the copy of this test program that reads the other's item.
#[cfg(any(target_os = "linux", windows))]
const READER_OF: &str = "BRAIN_TEST_SECRET_READER_OF";

/// Run by the test below, in another program of the same user.
#[cfg(any(target_os = "linux", windows))]
#[test]
#[ignore = "run by a_same_user_program_reads_the_key_on_windows_and_linux"]
fn reads_for_another_program() {
    let Some(home) = std::env::var_os(READER_OF) else {
        return;
    };
    let dirs = Dirs::from_home(home.as_ref());
    let read = secret::load_in(Service::Team, &dirs, "seed")
        .unwrap()
        .unwrap();
    println!("read {}", String::from_utf8_lossy(&read));
}

/// The real store, on Windows and Linux: what keeps an item from other people does not keep it
/// from another program of the same person, as `docs/limits.md` says.
#[cfg(any(target_os = "linux", windows))]
#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "uses the default keyring: CI's Linux job runs it in a throwaway one"
)]
fn a_same_user_program_reads_the_key_on_windows_and_linux() {
    #[cfg(target_os = "linux")]
    crate::secret_linux::assert_throwaway();
    let at = Scratch::new();
    let other = at
        .dirs
        .data
        .with_file_name(format!("other{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(std::env::current_exe().unwrap(), &other).unwrap();
    secret::store_in(Service::Team, &at.dirs, "seed", b"made-up key").unwrap();

    let read = Command::new(&other)
        .args([
            "--exact",
            "--ignored",
            "secret::reads_for_another_program",
            "--nocapture",
        ])
        .env_remove("BRAIN_TEST_SECRETS")
        .env(READER_OF, at.dirs.data.parent().unwrap())
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&read.stdout);
    assert!(
        said.contains("read made-up key"),
        "{said}\n{}",
        String::from_utf8_lossy(&read.stderr)
    );
}

/// A release build does with the variable set what a debug build does without it: only `1` asks a
/// debug build for files.
#[test]
fn a_release_build_with_no_secret_store_refuses() {
    let unasked: &[Option<&str>] = if cfg!(debug_assertions) {
        &[None, Some(""), Some("0")]
    } else {
        &[Some("1")]
    };
    for asked in unasked {
        alone("with_no_store", *asked);
    }
}

/// No store: a test binary has no Keychain entitlement, `alone` leaves no session bus for a
/// Secret Service, and on Windows the thread is given a logon session that holds no credentials.
#[test]
#[ignore = "run by a_release_build_with_no_secret_store_refuses"]
fn with_no_store() {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    std::fs::create_dir_all(&dirs.data).unwrap();
    // Asked once as the user first, so that what refuses below is the store itself.
    #[cfg(windows)]
    secret::load_in(Service::Team, &dirs, "seed").unwrap();
    #[cfg(windows)]
    let anonymous = Anonymous::new();
    // A Mac's test binary may use the login keychain, so only team sync's items have no store
    // there.
    let services: &[Service] = if cfg!(target_os = "macos") {
        &[Service::Team]
    } else {
        &[Service::Team, Service::Feed]
    };
    let answers: Vec<_> = services
        .iter()
        .flat_map(|&service| {
            [
                secret::store_in(service, &dirs, "seed", b"not kept"),
                secret::load_in(service, &dirs, "seed").map(drop),
                secret::forget_in(service, &dirs, "seed"),
            ]
        })
        .collect();
    #[cfg(windows)]
    drop(anonymous);
    for (n, answer) in answers.into_iter().enumerate() {
        assert!(answer.is_err(), "call {n} was answered with no store");
    }
    assert_eq!(files_under(home.path()), 0, "a secret went to a file");
}

fn files_under(folder: &Path) -> usize {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| if p.is_dir() { files_under(&p) } else { 1 })
        .sum()
}

/// This thread as the anonymous user, which has no credential set, as a network logon has none.
#[cfg(windows)]
struct Anonymous;

#[cfg(windows)]
impl Anonymous {
    fn new() -> Anonymous {
        use windows_sys::Win32::Security::ImpersonateAnonymousToken;
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        // SAFETY: the pseudo handle of this thread needs no closing.
        let done = unsafe { ImpersonateAnonymousToken(GetCurrentThread()) };
        assert_ne!(done, 0, "{}", io::Error::last_os_error());
        Anonymous
    }
}

#[cfg(windows)]
impl Drop for Anonymous {
    fn drop(&mut self) {
        // SAFETY: it takes nothing and ends what `new` began on this thread.
        unsafe { windows_sys::Win32::Security::RevertToSelf() };
    }
}
