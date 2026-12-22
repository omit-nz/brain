//! `brain open`: the browser it hands the launch file to, its waits, and what it says. Every run
//! goes through `confined`, so one that forgot its stand ins finds no browser and no launchctl.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use crate::Home;
use crate::connect::script;
use crate::daemon::{
    Daemon, assert_runs_9_9_9, fetch, port_of, post_to, releases, stderr_with, updating_daemon,
};

const NOT_RUNNING: &str = "brain is not running; run `brain daemon`, then ask again";
const OLDER: &str = "brain is running an older release: restart brain";

/// A stand in browser that writes its arguments to `calls` beside it and says something of its
/// own, which must reach no stream of brain's.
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

/// A stand in launchctl that writes its arguments to `launchctl-calls`.
fn launchctl(h: &Home) -> PathBuf {
    let program = h.user.path().join("launchctl");
    let calls = h.user.path().join("launchctl-calls");
    script(&program, &format!("echo \"$@\" >> '{}'", calls.display()));
    program
}

fn calls(h: &Home, name: &str) -> String {
    fs::read_to_string(h.user.path().join(name)).unwrap_or_default()
}

/// `brain open <args>`, not at a terminal unless `env` says so, with each wait at `wait_ms`.
fn open(h: &Home, args: &[&str], wait_ms: u64, env: &[(&str, &str)]) -> Output {
    h.command()
        .arg("open")
        .args(args)
        .env("BRAIN_BROWSER", browser(h))
        .env("BRAIN_LAUNCHCTL", launchctl(h))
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
fn handed(h: &Home) -> (PathBuf, String) {
    let file = PathBuf::from(calls(h, "calls").trim());
    let page = fs::read_to_string(&file).unwrap();
    let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
    (file, code.to_string())
}

/// Whether `text` holds a run of 64 hex digits, as a code is.
fn holds_a_code(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .any(|run| run.len() >= 64)
}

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
}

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
    assert!(post_to(port, "/session", "", code).starts_with("HTTP/1.1 200"));

    // A page that loads within the wait is said to be open, and no address is printed.
    fs::remove_file(h.user.path().join("calls")).unwrap();
    let spender = std::thread::spawn({
        let calls = h.user.path().join("calls");
        move || {
            let started = Instant::now();
            while !calls.exists() {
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
}

#[test]
fn brain_open_starts_the_daemon_or_says_it_cannot() {
    let h = Home::new();
    if brain_platform::service::SUPPORTED {
        // `brain start` needs an install to point launchd at.
        let current = h.home.path().join("data/bin/brain-current");
        fs::create_dir_all(&current).unwrap();
        fs::copy(crate::built(), current.join(brain::update::exe_name())).unwrap();
    }
    let out = open(&h, &["status"], 300, &[]);
    assert!(!out.status.success());
    assert!(said(&out).contains(NOT_RUNNING), "{}", said(&out));
    let started = calls(&h, "launchctl-calls");
    if brain_platform::service::SUPPORTED {
        // The stand in launchctl starts nothing, so after its wait the line is said all the same.
        assert!(started.contains("bootstrap"), "{started}");
    } else {
        assert_eq!(started, "", "launchctl was asked off macOS");
        assert!(
            !said(&out).contains("did not start"),
            "a start was tried off macOS"
        );
    }
    assert!(
        !calls(&h, "calls").contains("open-"),
        "a browser was opened"
    );
}

#[test]
fn brain_open_names_an_older_daemon() {
    let h = Home::new();
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let lock =
        brain_platform::fs::Lock::acquire(&data.join(brain_index::files::DAEMON_LOCK)).unwrap();

    // Older than the endpoint: it holds its lock and never binds one.
    let out = open(&h, &["status"], 300, &[]);
    assert!(!out.status.success());
    assert!(said(&out).contains(OLDER), "{}", said(&out));

    // Older than `open`: its endpoint answers only `views`.
    let server = brain_platform::ipc::Server::bind(&data, brain_platform::ipc::CONTROL).unwrap();
    let answering = std::thread::spawn(move || {
        let mut stream = server.accept().unwrap();
        let _ = brain_platform::ipc::read_frame(&mut stream);
        brain_platform::ipc::write_frame(
            &mut stream,
            br#"{"error":"not a message this daemon knows"}"#,
        )
        .unwrap();
    });
    let out = open(&h, &["status"], 300, &[]);
    answering.join().unwrap();
    assert!(!out.status.success());
    assert!(said(&out).contains(OLDER), "{}", said(&out));
    assert_eq!(
        calls(&h, "launchctl-calls"),
        "",
        "an older daemon was restarted"
    );
    assert_eq!(calls(&h, "calls"), "", "a browser was opened");
    drop(lock);
}

/// A daemon waiting for setup installs a newer release and hands over to it.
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
    assert!(!Path::new(&h.home.path().join("config.toml")).exists());
}
