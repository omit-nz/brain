//! `brain open`: the browser it hands the launch file to, its waits, and what it says. Every run
//! goes through `confined`, so one that forgot its stand ins finds no browser and no launchctl.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brain_platform::ipc;
use serde_json::Value;

use crate::Home;
#[cfg(unix)]
use crate::connect::script;
use crate::daemon::Daemon;
#[cfg(unix)]
use crate::daemon::{
    assert_runs_9_9_9, fetch, port_of, post_to, releases, stderr_with, updating_daemon,
};

const NOT_RUNNING: &str = "brain is not running; run `brain daemon`, then ask again";
const OLDER: &str = "brain is running an older release: restart brain";
/// The log is named only where brain runs the daemon as a service that has one.
const NO_ENDPOINT: &str = if brain_platform::service::SUPPORTED {
    "brain is running but cannot be asked for its page; restart brain, and if that does not help its log says why"
} else {
    "brain is running but cannot be asked for its page; restart brain, and if that does not help stop it and run `brain daemon` in a terminal, which prints why"
};
const NO_ANSWER: &str = "brain is running but did not answer; ask again";

/// A stand in browser that writes its arguments to `calls` beside it and says something of its
/// own, which must reach no stream of brain's.
#[cfg(unix)]
fn browser(h: &Home) -> PathBuf {
    let program = h.user.path().join("browser");
    let calls = h.user.path().join("calls");
    script(
        &program,
        &format!(
            "echo \"$@\" >> '{}'\necho browser-said\necho browser-said >&2",
            calls.display()
        ),
    );
    program
}

/// No browser: a test that needs none sees any try fail.
#[cfg(not(unix))]
fn browser(h: &Home) -> PathBuf {
    h.user.path().join("no-browser")
}

/// A stand in launchctl that writes its arguments to `launchctl-calls`, and runs `then` on a
/// bootstrap.
#[cfg(unix)]
fn launchctl_doing(h: &Home, then: &str) -> PathBuf {
    let program = h.user.path().join("launchctl");
    let calls = h.user.path().join("launchctl-calls");
    script(
        &program,
        &format!(
            "echo \"$@\" >> '{}'\ncase \"$1\" in bootstrap) {then} ;; esac",
            calls.display()
        ),
    );
    program
}

#[cfg(unix)]
fn launchctl(h: &Home) -> PathBuf {
    launchctl_doing(h, ":")
}

/// No launchctl: off macOS nothing asks for one.
#[cfg(not(unix))]
fn launchctl(h: &Home) -> PathBuf {
    h.user.path().join("no-launchctl")
}

fn calls(h: &Home, name: &str) -> String {
    fs::read_to_string(h.user.path().join(name)).unwrap_or_default()
}

/// `brain open <args>`, not at a terminal unless `env` says so, with each wait at `wait_ms`.
fn open(h: &Home, args: &[&str], wait_ms: u64, env: &[(&str, &str)]) -> Output {
    open_with(h, &launchctl(h), args, wait_ms, env)
}

fn open_with(
    h: &Home,
    launchctl: &Path,
    args: &[&str],
    wait_ms: u64,
    env: &[(&str, &str)],
) -> Output {
    h.command()
        .arg("open")
        .args(args)
        .env("BRAIN_BROWSER", browser(h))
        .env("BRAIN_LAUNCHCTL", launchctl)
        .env("BRAIN_OPEN_WAIT_MS", wait_ms.to_string())
        .env_remove("BRAIN_TEST_TERMINAL")
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The launch file the browser was handed, and the code in it.
#[cfg(unix)]
fn handed(h: &Home) -> (PathBuf, String) {
    let file = PathBuf::from(calls(h, "calls").trim());
    let page = fs::read_to_string(&file).unwrap();
    let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
    (file, code.to_string())
}

/// A stand in daemon over this home's data folder: `daemon.lock`, held now or only once
/// `bind_after` has passed, and then a control endpoint that answers each message with what
/// `answer` gives, or reads it and closes with none. It runs to the end of the test process.
struct Fake {
    asked: Arc<Mutex<Vec<Value>>>,
}

fn fake(
    h: &Home,
    lock_now: bool,
    bind_after: Duration,
    answer: impl Fn(&Value) -> Option<Value> + Send + 'static,
) -> Fake {
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let lock_path = data.join(brain_index::files::DAEMON_LOCK);
    let held = lock_now.then(|| brain_platform::fs::Lock::acquire(&lock_path).unwrap());
    // With no wait, bound before this returns, so no test meets a daemon with no endpoint yet.
    let bind = move || {
        let lock = held.unwrap_or_else(|| brain_platform::fs::Lock::acquire(&lock_path).unwrap());
        (lock, ipc::Server::bind(&data, ipc::CONTROL).unwrap())
    };
    let bound = if bind_after.is_zero() {
        Ok(bind())
    } else {
        Err(bind)
    };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || {
        let (_lock, server) = bound.unwrap_or_else(|bind| {
            std::thread::sleep(bind_after);
            bind()
        });
        answer_all(&server, &kept, answer);
    });
    Fake { asked }
}

/// Answers each message with what `answer` gives, and keeps it in `kept`. A client that left
/// before it sent one is passed over.
fn answer_all(
    server: &ipc::Server,
    kept: &Mutex<Vec<Value>>,
    answer: impl Fn(&Value) -> Option<Value>,
) {
    while let Ok(mut stream) = server.accept() {
        let Ok(message) = ipc::read_frame(&mut stream) else {
            continue;
        };
        let message: Value = serde_json::from_slice(&message).unwrap();
        let said = answer(&message);
        kept.lock().unwrap().push(message);
        if let Some(said) = said {
            let _ = ipc::write_frame(&mut stream, said.to_string().as_bytes());
        }
    }
}

/// A stand in daemon that takes no client yet, and whose queue is full. A client that left stays
/// in the queue on Linux, so filling it holds no file open.
#[cfg(target_os = "linux")]
fn full(h: &Home) -> (brain_platform::fs::Lock, ipc::Server) {
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let lock =
        brain_platform::fs::Lock::acquire(&data.join(brain_index::files::DAEMON_LOCK)).unwrap();
    let server = ipc::Server::bind(&data, ipc::CONTROL).unwrap();
    let wait = Duration::from_secs(1);
    let refused = (0..1_000_000).find_map(|_| ipc::connect(&data, ipc::CONTROL, wait, wait).err());
    assert!(
        matches!(refused, Some(ipc::ConnectError::Timeout)),
        "{refused:?}"
    );
    (lock, server)
}

impl Fake {
    fn kinds(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter_map(|m| m.as_object()?.keys().next().cloned())
            .collect()
    }
}

/// A stand in launch file for a fake's `open` answer.
#[cfg(unix)]
fn launch_file(h: &Home) -> PathBuf {
    let file = h.user.path().join("open-fake.html");
    fs::write(&file, "a page").unwrap();
    file
}

/// Whether `text` holds a run of 64 hex digits, as a code is.
#[cfg(unix)]
fn holds_a_code(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .any(|run| run.len() >= 64)
}

#[cfg(unix)]
#[test]
fn the_browser_is_opened_with_no_secret_in_its_arguments() {
    let h = Home::new();
    let d = Daemon::start(&h);
    port_of(&h, &d);
    let out = open(&h, &["status"], 30_000, &[]);
    assert!(out.status.success(), "{}", said(&out));
    let args = calls(&h, "calls");
    let (file, code) = handed(&h);
    assert_eq!(
        args.trim(),
        file.to_str().unwrap(),
        "the file is the one argument"
    );
    assert!(
        !args.contains(&code) && !args.contains("127.0.0.1"),
        "{args}"
    );
    let words = said(&out);
    assert!(
        !words.contains("browser-said"),
        "the browser had brain's streams: {words}"
    );
    assert!(
        !holds_a_code(&words) && !words.contains(file.to_str().unwrap()),
        "{words}"
    );

    // A browser that fails, and one that is not there (what `confined` gives a test that forgot
    // its stand in), are said with why and are no success.
    let failing = h.user.path().join("failing-browser");
    script(&failing, "exit 3");
    for program in [failing, h.user.path().join("no-browser")] {
        let out = h
            .command()
            .args(["open", "status"])
            .env("BRAIN_BROWSER", &program)
            .output()
            .unwrap();
        let words = said(&out);
        assert!(!out.status.success(), "{words}");
        assert!(words.contains("could not open your browser"), "{words}");
        assert!(words.contains(program.to_str().unwrap()), "{words}");
        assert!(!holds_a_code(&words) && !words.contains("open-"), "{words}");
    }
}

#[cfg(unix)]
#[test]
fn brain_open_with_no_view_opens_status() {
    let h = Home::new();
    let d = Daemon::start(&h);
    let port = port_of(&h, &d);
    let out = open(&h, &[], 30_000, &[]);
    assert!(out.status.success(), "{}", said(&out));
    let (file, _) = handed(&h);
    // The page says how to open it again.
    assert!(fetch(port, "/status").contains("<code>brain open</code>"));
    let page = fs::read_to_string(file).unwrap();
    assert!(
        page.contains(&format!("http://127.0.0.1:{port}/status#c=")),
        "{page}"
    );
    let unknown = open(&h, &["nowhere"], 30_000, &[]);
    assert!(!unknown.status.success());
    assert!(
        said(&unknown).contains("no page named nowhere"),
        "{}",
        said(&unknown)
    );
}

#[cfg(unix)]
#[test]
fn brain_open_outside_a_terminal_prints_no_address() {
    let h = Home::new();
    let d = Daemon::start(&h);
    port_of(&h, &d);
    let started = Instant::now();
    // A wait that a call outside a terminal would be seen to sit through.
    let out = open(&h, &["status"], 30_000, &[]);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "it waited for the page"
    );
    assert!(out.status.success(), "{}", said(&out));
    let words = said(&out);
    assert!(words.contains("brain open status"), "{words}");
    assert!(
        !words.contains("127.0.0.1") && !holds_a_code(&words),
        "{words}"
    );
    assert!(
        !words.contains("open-"),
        "the launch file was named: {words}"
    );

    // Nothing but `open` is asked: no code is made for an address no one will see.
    let h = Home::new();
    let file = launch_file(&h);
    let daemon = fake(&h, true, Duration::ZERO, move |_| {
        Some(serde_json::json!({ "port": 1, "file": file, "id": "fake" }))
    });
    let out = open(&h, &["status"], 30_000, &[]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(daemon.kinds(), ["open"]);
}

#[cfg(unix)]
#[test]
fn brain_open_prints_a_fresh_address_when_the_page_did_not_load() {
    let h = Home::new();
    let d = Daemon::start(&h);
    let port = port_of(&h, &d);
    let out = open(&h, &["status"], 300, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(out.status.success(), "{}", said(&out));
    let words = said(&out);
    let (_, first) = handed(&h);
    let address = words
        .split_whitespace()
        .find(|w| w.starts_with("http://"))
        .unwrap_or_else(|| panic!("no address: {words}"));
    let code = address
        .strip_prefix(&format!("http://127.0.0.1:{port}/status#c="))
        .unwrap();
    assert_ne!(code, first, "the address carries a fresh code");
    assert!(words.contains("good once, for the next minute"), "{words}");
    let waited = String::from_utf8_lossy(&out.stderr);
    assert!(waited.contains("Waiting for the page to load"), "{waited}");
    assert!(post_to(port, "/session", "", code).starts_with("HTTP/1.1 200"));

    // A page that loads within the wait is said to be open, and no address is printed.
    fs::remove_file(h.user.path().join("calls")).unwrap();
    let spender = std::thread::spawn({
        let calls = h.user.path().join("calls");
        move || {
            let started = Instant::now();
            // Read once the stand in has written its whole line.
            while !fs::read_to_string(&calls).is_ok_and(|c| c.ends_with('\n')) {
                assert!(started.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(20));
            }
            let file = PathBuf::from(fs::read_to_string(&calls).unwrap().trim());
            let page = fs::read_to_string(file).unwrap();
            let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
            post_to(port, "/session", "", code)
        }
    });
    let out = open(&h, &["status"], 20_000, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(spender.join().unwrap().starts_with("HTTP/1.1 200"));
    let words = said(&out);
    assert!(out.status.success(), "{words}");
    assert!(words.contains("is open in your browser"), "{words}");
    assert!(!words.contains("http://"), "{words}");

    // The address names the port the fresh code was given on.
    let h = Home::new();
    let file = launch_file(&h);
    fake(&h, true, Duration::ZERO, move |asked| {
        Some(match asked.as_object()?.keys().next()?.as_str() {
            "open" => serde_json::json!({ "port": 1, "file": file, "id": "fake" }),
            "spent" => serde_json::json!({ "spent": false }),
            _ => serde_json::json!({ "port": 2, "code": "c".repeat(64), "id": "fresh" }),
        })
    });
    let out = open(&h, &["status"], 300, &[("BRAIN_TEST_TERMINAL", "1")]);
    let words = said(&out);
    assert!(
        words.contains(&format!("http://127.0.0.1:2/status#c={}", "c".repeat(64))),
        "{words}"
    );
}

/// A look at whether the code was spent that gets no answer is "not yet", not the end.
#[cfg(unix)]
#[test]
fn brain_open_waits_through_a_failed_poll() {
    let h = Home::new();
    let file = launch_file(&h);
    let looks = std::sync::atomic::AtomicUsize::new(0);
    fake(&h, true, Duration::ZERO, move |asked| {
        match asked.as_object()?.keys().next()?.as_str() {
            "open" => Some(serde_json::json!({ "port": 1, "file": file, "id": "fake" })),
            // The first look is closed with no answer, as by a daemon away for a moment.
            "spent" if looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 => None,
            "spent" => Some(serde_json::json!({ "spent": true })),
            _ => None,
        }
    });
    let out = open(&h, &["status"], 20_000, &[("BRAIN_TEST_TERMINAL", "1")]);
    let words = said(&out);
    assert!(out.status.success(), "{words}");
    assert!(words.contains("is open in your browser"), "{words}");
}

/// `brain start` needs an install to point launchd at.
fn plant_install(h: &Home) {
    let current = h.home.path().join("data/bin/brain-current");
    fs::create_dir_all(&current).unwrap();
    fs::copy(crate::built(), current.join(brain::update::exe_name())).unwrap();
}

#[test]
fn brain_open_starts_the_daemon_or_says_it_cannot() {
    let h = Home::new();
    let supported = brain_platform::service::SUPPORTED;
    if supported {
        // With no install the start fails, and is said.
        let out = open(&h, &["status"], 300, &[]);
        assert!(!out.status.success());
        let words = said(&out);
        assert!(words.contains("brain's daemon did not start"), "{words}");
        assert!(words.contains(NOT_RUNNING), "{words}");
        plant_install(&h);
    }
    let out = open(&h, &["status"], 300, &[]);
    assert!(!out.status.success());
    let words = said(&out);
    assert!(words.contains(NOT_RUNNING), "{words}");
    assert!(
        !words.contains("could not open your browser"),
        "a browser was asked: {words}"
    );
    let started = calls(&h, "launchctl-calls");
    if supported {
        // The stand in launchctl starts nothing, so after its wait the line is said all the same.
        assert!(started.contains("bootstrap"), "{started}");
        assert!(
            words.contains("starts at every login"),
            "the start was not said: {words}"
        );
    } else {
        assert_eq!(started, "", "launchctl was asked off macOS");
        assert!(
            !words.contains("did not start"),
            "a start was tried off macOS"
        );
    }
}

/// On macOS only the account's own home folder changes the daemon: a brain in another one starts
/// none, asks launchd for nothing and says why.
#[test]
fn brain_open_in_another_home_leaves_the_daemon_alone() {
    if !brain_platform::service::SUPPORTED {
        return;
    }
    let h = Home::new();
    plant_install(&h);
    let account = tempfile::tempdir().unwrap();
    let env = [("BRAIN_TEST_ACCOUNT_HOME", account.path().to_str().unwrap())];
    let out = open(&h, &["status"], 300, &env);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    let why = format!(
        "brain's daemon did not start: HOME is {}, and this account's home folder is {};",
        h.user.path().display(),
        account.path().display()
    );
    assert!(words.contains(&why), "{words}");
    assert!(words.contains("left as it is"), "{words}");
    assert!(words.contains(NOT_RUNNING), "{words}");
    assert!(!words.contains("`brain start`"), "{words}");
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
    assert!(!h.user.path().join("Library").exists(), "{words}");

    // One run by hand there has no log to read.
    let lock = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::DAEMON_LOCK);
    let _daemon = brain_platform::fs::Lock::acquire(&lock).unwrap();
    let words = said(&open(&h, &["status"], 300, &env));
    assert!(words.contains("cannot be asked for its page"), "{words}");
    assert!(words.contains("which prints why"), "{words}");
    assert!(!words.contains("its log"), "{words}");
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
}

/// On macOS a start's failure reaches the person only through `terminal()`.
#[cfg(unix)]
#[test]
fn a_failed_start_is_said_with_no_control_characters() {
    if !brain_platform::service::SUPPORTED {
        return;
    }
    let h = Home::new();
    plant_install(&h);
    let launchctl = launchctl_doing(&h, "printf '\\033[31mred' >&2; exit 1");
    let out = open_with(&h, &launchctl, &["status"], 300, &[]);
    let words = said(&out);
    assert!(words.contains("did not start"), "{words}");
    assert!(!words.contains('\x1b'), "{words:?}");
}

/// On macOS the daemon `brain open` starts is the one it opens the page with.
#[cfg(unix)]
#[test]
fn brain_open_opens_the_daemon_it_started() {
    if !brain_platform::service::SUPPORTED {
        return;
    }
    let h = Home::new();
    plant_install(&h);
    let asked = h.user.path().join("launchctl-calls");
    std::thread::scope(|scope| {
        let starting = scope.spawn(|| {
            let started = Instant::now();
            while !fs::read_to_string(&asked).is_ok_and(|c| c.contains("bootstrap")) {
                assert!(started.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(20));
            }
            let d = Daemon::start(&h);
            port_of(&h, &d);
            d
        });
        // Each wait 10 seconds: 10 for an endpoint before the start, then 10 for the daemon.
        let out = open(&h, &["status"], 10_000, &[]);
        // Kept running until the open has its answer.
        drop(starting.join().unwrap());
        assert!(out.status.success(), "{}", said(&out));
        assert!(calls(&h, "calls").contains("open-"));
    });
}

/// A daemon this call started that holds its lock and does not answer is no older release.
#[cfg(unix)]
#[test]
fn brain_open_does_not_call_a_daemon_it_started_older() {
    if !brain_platform::service::SUPPORTED {
        return;
    }
    let h = Home::new();
    plant_install(&h);
    let asked = h.user.path().join("launchctl-calls");
    let lock_path = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::DAEMON_LOCK);
    let holder = std::thread::spawn(move || {
        let started = Instant::now();
        while !fs::read_to_string(&asked).is_ok_and(|c| c.contains("bootstrap")) {
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(20));
        }
        brain_platform::fs::Lock::acquire(&lock_path).unwrap()
    });
    let out = open(&h, &["status"], 1_000, &[]);
    // Held until the open has said what it says.
    drop(holder.join().unwrap());
    let words = said(&out);
    assert!(!out.status.success());
    assert!(
        words.contains("brain started but does not answer; its log is"),
        "{words}"
    );
    assert!(!words.contains("older release"), "{words}");
}

#[test]
fn brain_open_names_an_older_daemon() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // So a start, if one were wrongly tried, would reach launchctl.
        plant_install(&h);
    }
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let lock =
        brain_platform::fs::Lock::acquire(&data.join(brain_index::files::DAEMON_LOCK)).unwrap();

    // Older than the endpoint, it holds its lock and never binds one: nothing says it is older.
    let out = open(&h, &["status"], 300, &[]);
    assert!(!out.status.success());
    assert!(said(&out).contains(NO_ENDPOINT), "{}", said(&out));
    assert!(!said(&out).contains(OLDER), "{}", said(&out));
    assert!(!said(&out).contains("did not start"), "{}", said(&out));
    drop(lock);

    // Older than `open`: its endpoint answers only `views`.
    let daemon = fake(&h, true, Duration::ZERO, |_| {
        Some(serde_json::json!({ "error": "not a message this daemon knows" }))
    });
    let out = open(&h, &["status"], 300, &[]);
    // Its endpoint was reached: the line is for the answer, not for no endpoint.
    assert_eq!(daemon.kinds(), ["open"]);
    assert!(!out.status.success());
    assert!(said(&out).contains(OLDER), "{}", said(&out));
    assert_eq!(
        calls(&h, "launchctl-calls"),
        "",
        "an older daemon was restarted"
    );
    assert!(
        !said(&out).contains("could not open your browser"),
        "{}",
        said(&out)
    );
}

/// A daemon whose endpoint could not start is no older release: a restart may not help, so where
/// to read why is said too.
#[cfg(unix)]
#[test]
fn brain_open_does_not_call_a_daemon_with_no_endpoint_older() {
    let h = Home::new();
    // A folder where the control socket goes, which a bind cannot replace.
    fs::create_dir_all(h.home.path().join("data/control.sock/kept")).unwrap();
    let d = Daemon::start(&h);
    let started = Instant::now();
    while !d.stderr().contains("the control endpoint did not start") {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{}",
            d.stderr()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = open(&h, &["status"], 300, &[]);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(words.contains(NO_ENDPOINT), "{words}");
    assert!(!words.contains("older release"), "{words}");
}

#[test]
fn brain_open_says_a_daemon_did_not_answer() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // So a start, if one were wrongly tried, would reach launchctl.
        plant_install(&h);
    }
    let daemon = fake(&h, true, Duration::ZERO, |_| None);
    let out = open(&h, &["status"], 2_000, &[]);
    let words = said(&out);
    assert!(!out.status.success());
    assert!(words.contains(NO_ANSWER), "{words}");
    assert!(!words.contains("is not running"), "{words}");
    // Asked again until the deadline, and nothing started beside it.
    let asked = daemon.kinds();
    assert!(asked.len() > 1, "{asked:?}");
    assert!(asked.iter().all(|kind| kind == "open"), "{asked:?}");
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
}

/// One that listens is never started beside, though `daemon.lock` is free and it gives no answer.
#[test]
fn brain_open_starts_nothing_beside_an_endpoint_that_listens() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // So a start, if one were tried, would reach launchctl.
        plant_install(&h);
    }
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let server = ipc::Server::bind(&data, ipc::CONTROL).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || answer_all(&server, &kept, |_| None));
    let out = open(&h, &["status"], 2_000, &[]);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(words.contains(NOT_RUNNING), "{words}");
    assert!(asked.lock().unwrap().len() > 1, "it did not ask again");
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
}

/// A daemon that closes a connection with no answer, as one that is stopping, is asked again.
#[cfg(unix)]
#[test]
fn brain_open_asks_again_when_a_daemon_closes_with_no_answer() {
    let h = Home::new();
    let file = launch_file(&h);
    let asks = std::sync::atomic::AtomicUsize::new(0);
    let daemon = fake(&h, true, Duration::ZERO, move |_| {
        let first = asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
        (!first).then(|| serde_json::json!({ "port": 1, "file": file, "id": "fake" }))
    });
    let out = open(&h, &["status"], 10_000, &[]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(daemon.kinds(), ["open", "open"]);
    // One browser, for the one answer.
    assert_eq!(calls(&h, "calls").lines().count(), 1);
}

/// A connection is waited for no longer than the time there is, not for the 5 seconds an answer
/// has. On Windows a pipe with no free instance is one that waits.
#[cfg(windows)]
#[test]
fn brain_open_waits_for_a_busy_pipe_no_longer_than_its_time() {
    let h = Home::new();
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let _lock =
        brain_platform::fs::Lock::acquire(&data.join(brain_index::files::DAEMON_LOCK)).unwrap();
    let _server = ipc::Server::bind(&data, ipc::CONTROL).unwrap();
    let wait = Duration::from_secs(5);
    // Takes the one instance there is until the server accepts, which it never does.
    let _taken = ipc::connect(&data, ipc::CONTROL, wait, wait).unwrap();
    let started = Instant::now();
    let out = open(&h, &["status"], 300, &[]);
    let took = started.elapsed();
    let words = said(&out);
    assert!(words.contains(NO_ANSWER), "{words}");
    assert!(took < Duration::from_secs(4), "{took:?}");
}

/// A daemon whose queue is full for a moment is asked again.
#[cfg(target_os = "linux")]
#[test]
fn brain_open_waits_for_a_full_queue() {
    let h = Home::new();
    let (lock, server) = full(&h);
    std::thread::spawn(move || {
        let _lock = lock;
        std::thread::sleep(Duration::from_millis(500));
        answer_all(&server, &Mutex::default(), |_| {
            Some(serde_json::json!({ "unknown": "status" }))
        });
    });
    let out = open(&h, &["status"], 10_000, &[]);
    let words = said(&out);
    assert!(words.contains("no page named status"), "{words}");
}

/// A daemon whose queue stays full is there and did not answer.
#[cfg(target_os = "linux")]
#[test]
fn brain_open_says_a_daemon_whose_queue_stays_full_did_not_answer() {
    let h = Home::new();
    let _full = full(&h);
    let out = open(&h, &["status"], 300, &[]);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(words.contains(NO_ANSWER), "{words}");
    assert!(!words.contains(NO_ENDPOINT), "{words}");
}

/// On every system, a daemon between two releases, its lock free for a moment, is waited for and
/// never started beside.
#[test]
fn brain_open_finds_a_daemon_that_is_just_starting() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // So a start, if one were tried before the wait, would reach launchctl.
        plant_install(&h);
    }
    fake(&h, false, Duration::from_millis(500), |_| {
        Some(serde_json::json!({ "unknown": "status" }))
    });
    let out = open(&h, &["status"], 5_000, &[]);
    let words = said(&out);
    assert!(words.contains("no page named status"), "{words}");
    // On macOS too: waited for, never started beside it.
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
    assert!(!words.contains("starts at every login"), "{words}");
}

/// A daemon that holds its lock and binds its endpoint a moment later is no older release.
#[test]
fn brain_open_waits_for_a_new_daemons_endpoint() {
    let h = Home::new();
    fake(&h, true, Duration::from_millis(500), |_| {
        Some(serde_json::json!({ "unknown": "status" }))
    });
    let out = open(&h, &["status"], 10_000, &[]);
    let words = said(&out);
    assert!(words.contains("no page named status"), "{words}");
    assert!(!words.contains(NO_ENDPOINT), "{words}");
}

#[test]
fn brain_open_says_why_views_are_off() {
    let h = Home::new();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_NO_LISTEN", "1")]);
    let started = Instant::now();
    while crate::daemon::ask_views(&h).is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{}",
            d.stderr()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = open(&h, &["status"], 300, &[]);
    let words = said(&out);
    assert!(!out.status.success());
    assert!(
        words.contains("brain's views are off: the web host could not listen"),
        "{words}"
    );
    assert!(!words.contains("could not open your browser"), "{words}");
}

/// A stand in daemon for a terminal's open: `open` answered with a launch file, `spent` with
/// `spent`, and `code` with `code`, or nothing for a message it should not get.
#[cfg(unix)]
fn terminal_fake(h: &Home, spent: bool, code: Option<Value>) -> Fake {
    let file = launch_file(h);
    fake(h, true, Duration::ZERO, move |asked| {
        Some(match asked.as_object()?.keys().next()?.as_str() {
            "open" => serde_json::json!({ "port": 1, "file": file, "id": "fake" }),
            "spent" => serde_json::json!({ "spent": spent }),
            _ => code.clone()?,
        })
    })
}

/// The look at whether the code was spent is made once more after the time is up, so a page that
/// loaded during the last sleep is said to be open.
#[cfg(unix)]
#[test]
fn brain_open_looks_once_more_when_the_time_is_up() {
    let h = Home::new();
    let daemon = terminal_fake(&h, true, None);
    // A wait of none: the one look is the one after the time is up.
    let out = open(&h, &["status"], 0, &[("BRAIN_TEST_TERMINAL", "1")]);
    let words = said(&out);
    assert!(out.status.success(), "{words}");
    assert!(words.contains("is open in your browser"), "{words}");
    assert_eq!(daemon.kinds(), ["open", "spent"]);
}

/// A fresh answer without its port is an older daemon's, not the first answer's port.
#[cfg(unix)]
#[test]
fn a_fresh_answer_without_a_port_is_an_older_daemons() {
    let h = Home::new();
    terminal_fake(
        &h,
        false,
        Some(serde_json::json!({ "code": "c".repeat(64), "id": "fresh" })),
    );
    let out = open(&h, &["status"], 300, &[("BRAIN_TEST_TERMINAL", "1")]);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(words.contains(OLDER), "{words}");
    assert!(
        !words.contains("http://") && !holds_a_code(&words),
        "{words}"
    );
}

/// The ask for a fresh code never starts a daemon: one stopped in the minute stays stopped.
#[cfg(unix)]
#[test]
fn the_fresh_ask_starts_no_daemon() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // So a start, if one were tried, would reach launchctl.
        plant_install(&h);
    }
    let calls_file = h.user.path().join("calls");
    let d = Daemon::start(&h);
    port_of(&h, &d);
    // Stopped once the browser was handed the file: a person ran `brain stop` in the minute.
    let stopping = std::thread::spawn(move || {
        let started = Instant::now();
        while !fs::read_to_string(&calls_file).is_ok_and(|c| c.ends_with('\n')) {
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(d);
    });
    let out = open(&h, &["status"], 1_000, &[("BRAIN_TEST_TERMINAL", "1")]);
    stopping.join().unwrap();
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(words.contains(NOT_RUNNING), "{words}");
    assert_eq!(calls(&h, "launchctl-calls"), "", "{words}");
}

/// A launch file that cannot be written is one open that failed, not views that are off.
#[test]
fn brain_open_says_why_a_launch_file_could_not_be_written() {
    let h = Home::new();
    let d = Daemon::start(&h);
    crate::daemon::port_of(&h, &d);
    let web = h.home.path().join("data").join("web");
    fs::write(&web, "a file where the folder goes").unwrap();
    let out = open(&h, &["status"], 300, &[]);
    let words = said(&out);
    assert!(!out.status.success(), "{words}");
    assert!(
        words.contains("brain could not open its status page: its launch file"),
        "{words}"
    );
    assert!(words.contains(web.to_str().unwrap()), "{words}");
    assert!(!words.contains("views are off"), "{words}");
}

/// A daemon waiting for setup looks for an update once, not at every look for a config.
#[cfg(unix)]
#[test]
fn a_waiting_daemon_looks_for_an_update_once() {
    let h = Home::new();
    let current = h.home.path().join("data/bin/brain-current");
    fs::create_dir_all(current.join("lib")).unwrap();
    let exe = current.join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    let (dir, hex) = releases(8);
    let d = updating_daemon(&h, &exe, dir.path(), &hex);
    stderr_with(&h, "update failed");
    // Past two looks for a config, 2 seconds apart.
    std::thread::sleep(Duration::from_secs(5));
    let err = fs::read_to_string(h.home.path().join("daemon.err")).unwrap();
    drop(d);
    assert_eq!(err.matches("update failed").count(), 1, "{err}");
}

/// A daemon waiting for setup installs a newer release and hands over to it.
#[cfg(unix)]
#[test]
fn a_waiting_daemon_takes_an_update() {
    let h = Home::new();
    let current = h.home.path().join("data/bin/brain-current");
    fs::create_dir_all(current.join("lib")).unwrap();
    let exe = current.join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &exe, dir.path(), &hex);
    assert_runs_9_9_9(&h, d, dir.path());
    let err = stderr_with(&h, "installed brain 9.9.9");
    let waiting = err.find("waiting for setup").expect(&err);
    assert!(
        waiting < err.find("installed brain 9.9.9").unwrap(),
        "{err}"
    );
    assert!(!h.home.path().join("config/config.toml").exists());
}
