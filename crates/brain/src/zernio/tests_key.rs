//! Connecting a key, where it is kept, and that it is never written, shown or sent anywhere but
//! Zernio. Every reply is invented, as in `tests`.

use std::io::Cursor;
use std::path::Path;

use brain_platform::dirs::Dirs;
use brain_platform::fs::create_dir_private;

use super::client::Client;
use super::tests::{
    API, BASE, BASE2, Fake, FakeSecrets, POSTS_1, chosen, fake, note_text, run, test_key,
};
use super::{Key, connect};
use crate::config::Config;
use crate::import::provider::write;

/// A home with a config, as `brain init` leaves one.
pub(super) fn home() -> (tempfile::TempDir, Dirs) {
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(&dir.path().join("home"));
    create_dir_private(&dirs.data).unwrap();
    Config::update(&dirs, |_| {
        Ok(Config::new(dir.path().join("vault"), "me".into()))
    })
    .unwrap();
    (dir, dirs)
}

pub(super) fn connect_with(
    dirs: &Dirs,
    t: &Fake,
    s: &FakeSecrets,
    typed: &str,
) -> (anyhow::Result<Vec<String>>, String) {
    let mut out = Vec::new();
    let r = connect(
        dirs,
        t,
        API,
        t,
        s,
        &mut Cursor::new(typed.as_bytes()),
        &mut out,
    );
    (r, String::from_utf8(out).unwrap())
}

/// Every file under `dir`, as bytes.
fn every_file(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().map(Result::unwrap) {
            if e.file_type().unwrap().is_dir() {
                dirs.push(e.path());
            } else {
                out.push((e.path(), std::fs::read(e.path()).unwrap()));
            }
        }
    }
    out
}

fn holds(bytes: &[u8], key: &str) -> bool {
    bytes.windows(key.len()).any(|w| w == key.as_bytes())
}

#[test]
fn key_is_stored_in_the_secret_store_not_a_file() {
    let k = test_key();
    let (dir, dirs) = home();
    let s = FakeSecrets::default();
    let (r, said) = connect_with(&dirs, &fake(), &s, &format!("{k}\n1 2\n"));
    assert_eq!(r.unwrap(), chosen(), "{said}");
    assert_eq!(s.kept.borrow().as_deref(), Some(k.as_str()));
    assert_eq!(Config::load(&dirs).unwrap().feed.zernio.accounts, chosen());
    for (path, bytes) in every_file(dir.path()) {
        assert!(!holds(&bytes, &k), "the key is in {}", path.display());
    }
    assert!(
        said.contains("1. instagram: @garden.notes (Garden Notes), 1520 followers"),
        "{said}"
    );
    assert!(
        said.contains("2. youtube: Garden Notes Video, followers: no data"),
        "{said}"
    );
}

#[test]
fn bad_key_stores_nothing() {
    let k = test_key();
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let t = Fake::default().on(
        "/accounts",
        401,
        &format!(r#"{{"error":"invalid key {k}"}}"#),
    );
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{k}\nall\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert_eq!(e, "Zernio did not accept this key. Nothing was kept.");
    assert!(s.kept.borrow().is_none());
    assert!(Config::load(&dirs).unwrap().feed.zernio.accounts.is_empty());
    assert!(!said.contains(k.as_str()));

    // No store on this computer: refused, and nothing written anywhere else.
    let refusing = FakeSecrets {
        refuse: true,
        ..FakeSecrets::default()
    };
    let (r, _) = connect_with(&dirs, &fake(), &refusing, &format!("{k}\nall\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains("only in this computer's secret store") && e.ends_with("Nothing was kept."),
        "{e}"
    );
    assert!(Config::load(&dirs).unwrap().feed.zernio.accounts.is_empty());
}

#[test]
fn reconnect_replaces_key_and_choice() {
    let k = test_key();
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    connect_with(&dirs, &fake(), &s, &format!("{k}\nall\n"))
        .0
        .unwrap();
    assert_eq!(Config::load(&dirs).unwrap().feed.zernio.accounts.len(), 3);
    let second = ["zk", "live", "SECONDfake", "KEY", "9876543210"].join("_");
    connect_with(&dirs, &fake(), &s, &format!("{second}\n2\n"))
        .0
        .unwrap();
    assert_eq!(s.kept.borrow().as_deref(), Some(second.as_str()));
    assert_eq!(
        Config::load(&dirs).unwrap().feed.zernio.accounts,
        ["acc_yt"]
    );
}

#[test]
fn no_plaintext_key_on_disk() {
    let k = test_key();
    let (dir, dirs) = home();
    let s = FakeSecrets::default();
    connect_with(&dirs, &fake(), &s, &format!("{k}\n1 2\n"))
        .0
        .unwrap();
    let vault = dir.path().join("vault");
    create_dir_private(&vault).unwrap();
    let p = run(&fake(), &chosen());
    write(&vault, &[p.note.unwrap()]).unwrap();
    let files = every_file(dir.path());
    assert!(files.iter().any(|(p, _)| p.ends_with("config.toml")));
    assert!(files.iter().any(|(p, _)| p.ends_with("2026-W51.md")));
    for (path, bytes) in files {
        assert!(!holds(&bytes, &k), "the key is in {}", path.display());
    }
}

#[test]
fn key_never_appears_in_errors_or_notes() {
    let k = test_key();
    // A failing call whose body and network error both echo the key.
    let echo = format!(r#"{{"error":"bad request for {k}"}}"#);
    let p1_fails = fake().on("/analytics?postId=p1", 500, &echo);
    let p = run(&p1_fails, &chosen());
    let failing = Fake::default().on("/accounts", 500, &echo);
    let key = Key::parse(&k).unwrap();
    let client = Client::new(&failing, API, &key, &failing);
    let error = client.accounts().unwrap_err().to_string();
    let nothing = Fake::default();
    let lost = Client::new(&nothing, API, &key, &nothing);
    let network = format!("{}", lost.posts().unwrap_err());
    // A successful pull whose post text holds the key.
    let echoed = fake().on(
        "/posts?limit=100&page=1&includeHidden=true",
        200,
        &POSTS_1.replace("Seed swap", &k),
    );
    let ok = run(&echoed, &chosen());
    let mut said = vec![
        error,
        network,
        format!("{key:?}"),
        note_text(&p),
        note_text(&ok),
    ];
    said.extend(p.lines.clone());
    said.extend(ok.lines.clone());
    said.extend(p.rows.iter().chain(&ok.rows).map(|r| format!("{r:?}")));
    assert!(
        said[0].contains("Zernio answered 500") && said[0].contains("[key]"),
        "{}",
        said[0]
    );
    assert!(note_text(&p).contains("Not read:"), "{}", note_text(&p));
    for s in &said {
        assert!(!s.contains(k.as_str()), "the key is in: {s}");
    }
    // The key went to Zernio's base alone, as the bearer, every time.
    let calls = echoed.calls.borrow();
    assert!(
        calls
            .iter()
            .all(|(u, sent, _)| (u.starts_with(BASE) || u.starts_with(BASE2)) && *sent == k)
    );
}

#[test]
fn client_makes_no_write_call() {
    let k = test_key();
    // The transport brain hands a key to has one method, a GET, and the real one asks its HTTP client for
    // nothing else.
    let source = include_str!("client.rs");
    for write in [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        ".request(",
        "Method::",
    ] {
        assert!(!source.contains(write), "the client names {write}");
    }
    // A whole connect and pull asks only for paths that read.
    let (_dir, dirs) = home();
    let t = fake();
    connect_with(&dirs, &t, &FakeSecrets::default(), &format!("{k}\nall\n"))
        .0
        .unwrap();
    run(&t, &chosen());
    let calls = t.calls.borrow();
    assert!(calls.len() > 5);
    for (url, _, _) in calls.iter() {
        let path = url.trim_start_matches(BASE2).trim_start_matches(BASE);
        let reads = [
            "/accounts",
            "/posts?",
            "/analytics?postId=",
            "/external-posts?",
        ];
        assert!(reads.iter().any(|r| path.starts_with(r)), "{url}");
        assert!(
            !path.contains("/syncs") && !path.contains("billing"),
            "{url}"
        );
    }
}

#[test]
fn bad_config_save_keeps_no_key() {
    let k = test_key();
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    // A folder where the config file goes: it can be neither read nor saved.
    let config = dirs.config.join("config.toml");
    brain_platform::fs::remove(&config).unwrap();
    create_dir_private(&config).unwrap();
    let (r, _) = connect_with(&dirs, &fake(), &s, &format!("{k}\n1 2\n"));
    assert!(
        r.is_err(),
        "a connect whose config cannot be saved succeeded"
    );
    assert!(
        s.kept.borrow().is_none(),
        "the key was kept with no choice saved"
    );
}

/// A key with a quote in it, so its JSON form (`\"`) is not the key as typed.
fn quoted_key() -> String {
    ["zk", "live", "Q7\"fake", "doNotUse", "0123456789"].join("_")
}

#[test]
fn quota_reset_that_is_not_a_string_is_redacted() {
    let (dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = quoted_key();
    let escaped = serde_json::to_string(&k).unwrap();
    let escaped = escaped.trim_matches('"');
    let quota = serde_json::json!({"details": {"quotaExhausted": true, "resetsAt": {"at": k}}});
    let t = Fake::default().on("/accounts", 429, &quota.to_string());
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{k}\nall\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("try again after"), "{e}");
    for text in [&e, &said] {
        assert!(!text.contains(&k), "the key is in: {text}");
        assert!(
            !text.contains(escaped),
            "the key, as JSON writes it, is in: {text}"
        );
    }
    for (path, bytes) in every_file(dir.path()) {
        assert!(
            !holds(&bytes, &k) && !holds(&bytes, escaped),
            "{}",
            path.display()
        );
    }
    assert!(s.kept.borrow().is_none());
}

#[test]
fn failed_reconnect_keeps_the_working_key() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = test_key();
    connect_with(&dirs, &fake(), &s, &format!("{k}\n1 2\n"))
        .0
        .unwrap();
    let config = dirs.config.join("config.toml");
    brain_platform::fs::remove(&config).unwrap();
    create_dir_private(&config).unwrap();
    let second = ["zk", "live", "SECONDfake", "KEY", "9876543210"].join("_");
    let (r, _) = connect_with(&dirs, &fake(), &s, &format!("{second}\nall\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert_eq!(
        s.kept.borrow().as_deref(),
        Some(k.as_str()),
        "the working key was not kept"
    );
    assert!(e.contains("the key that worked before is kept"), "{e}");
}

#[test]
fn zernio_key_lives_under_the_feed_service() {
    assert_eq!(super::STORED_UNDER, brain_platform::secret::Service::Feed);
    assert_ne!(
        super::STORED_UNDER.name(),
        brain_platform::secret::SERVICE,
        "the feed key would share sync's service"
    );
}

/// Typing that ends in Ctrl-C at the hidden prompt, as `console::read_line_hidden` reports it.
struct CtrlC;

impl super::Input for CtrlC {
    fn key(&mut self) -> std::io::Result<zeroize::Zeroizing<String>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "stopped with Ctrl-C",
        ))
    }

    fn line(&mut self) -> std::io::Result<String> {
        panic!("asked for a choice after Ctrl-C")
    }
}

#[test]
fn ctrl_c_at_the_key_prompt_stops_and_keeps_nothing() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let t = fake();
    let mut out = Vec::new();
    let e = connect(&dirs, &t, API, &t, &s, &mut CtrlC, &mut out).unwrap_err();
    assert_eq!(format!("{e:#}"), "stopped with Ctrl-C. Nothing was kept.");
    assert!(t.calls.borrow().is_empty(), "Zernio was asked after Ctrl-C");
    assert!(s.kept.borrow().is_none());
}

/// A line too long at the hidden prompt, as `console::read_line_hidden` reports it.
struct TooLong;

impl super::Input for TooLong {
    fn key(&mut self) -> std::io::Result<zeroize::Zeroizing<String>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the line typed is longer than 4096 bytes",
        ))
    }

    fn line(&mut self) -> std::io::Result<String> {
        panic!("asked for a choice after a refused key")
    }
}

#[test]
fn a_line_too_long_at_the_key_prompt_says_what_is_kept() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    *s.kept.borrow_mut() = Some(test_key());
    let t = fake();
    let e = connect(&dirs, &t, API, &t, &s, &mut TooLong, &mut Vec::new()).unwrap_err();
    assert_eq!(
        format!("{e:#}"),
        "the line typed is longer than 4096 bytes. Nothing changed: the key connected before is \
         still kept."
    );
    assert_eq!(s.kept.borrow().as_deref(), Some(test_key().as_str()));
}
