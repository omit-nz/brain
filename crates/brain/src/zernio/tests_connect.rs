//! `connect` against what a person may type or a store may do: a key pasted twice, a blank line
//! before the answer, accounts brain cannot read, and a store whose earlier key cannot be read.
//! Every value is invented, as in `tests`.

use std::cell::{Cell, RefCell};
use std::io;

use super::tests::{ACCOUNTS, API, FakeSecrets, fake, test_key};
use super::tests_key::{connect_with, home};
use super::{Key, Secrets, connect};
use crate::config::Config;

#[test]
fn a_key_pasted_twice_is_never_shown() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    // A key with a comma in it, so the answer cannot be split and redacted part by part.
    for k in [
        test_key(),
        ["zk", "live", "Q7,fake", "0123456789"].join("_"),
    ] {
        let (r, said) = connect_with(&dirs, &fake(), &s, &format!("{k}\n{k}\n"));
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("type numbers from 1 to 3, or all"), "{e}");
        for (text, part) in [(&e, "error"), (&said, "output")] {
            assert!(!text.contains(&k), "the key is in the {part}: {text}");
            for piece in k.split(',') {
                assert!(
                    !text.contains(piece),
                    "part of the key is in the {part}: {text}"
                );
            }
        }
        assert!(s.kept.borrow().is_none());
    }
}

#[test]
fn an_empty_line_after_the_key_is_skipped() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = test_key();
    // The key pasted with its own newline, then Enter.
    let (r, said) = connect_with(&dirs, &fake(), &s, &format!("{k}\n\n1\n"));
    assert_eq!(r.unwrap(), ["acc_ig"], "{said}");
    // Blank lines without end still stop it, with a word for why.
    let (r, _) = connect_with(&dirs, &fake(), &s, &format!("{k}\n\n\n\n\n\n1\n"));
    assert!(format!("{:#}", r.unwrap_err()).contains("no account was ticked"));
}

#[test]
fn an_account_brain_cannot_read_is_not_offered() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = test_key();
    let accounts = ACCOUNTS.replace(
        r#"{"_id":"acc_yt","platform":"youtube""#,
        r#"{"_id":"acc_li","platform":"linkedin","username":"garden-co"},
           {"_id":"acc_yt","platform":"youtube""#,
    );
    let t = fake().on("/accounts", 200, &accounts);
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{k}\nall\n"));
    assert_eq!(r.unwrap(), ["acc_ig", "acc_yt", "acc_other"], "{said}");
    assert!(said.contains("2. youtube: Garden Notes Video"), "{said}");
    assert!(!said.contains(". linkedin:"), "{said}");
    assert!(
        said.contains("Not read by brain, so not offered: linkedin @garden-co"),
        "{said}"
    );
    assert_eq!(
        Config::load(&dirs).unwrap().feed.zernio.accounts,
        ["acc_ig", "acc_yt", "acc_other"]
    );

    // A key that sees only accounts brain cannot read stops, and keeps nothing.
    let only = r#"{"accounts":[{"_id":"acc_li","platform":"linkedin","username":"garden-co"}]}"#;
    let s = FakeSecrets::default();
    let (r, _) = connect_with(
        &dirs,
        &fake().on("/accounts", 200, only),
        &s,
        &format!("{k}\n1\n"),
    );
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("no Instagram or YouTube account"), "{e}");
    assert!(s.kept.borrow().is_none());
}

/// A store whose earlier item cannot be read, which counts what is done to it.
#[derive(Default)]
struct Unreadable {
    kept: RefCell<Option<String>>,
    forgot: Cell<usize>,
}

impl Secrets for Unreadable {
    fn store(&self, key: &Key) -> io::Result<()> {
        *self.kept.borrow_mut() = Some(key.expose().to_string());
        Ok(())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the system's secret store: an item it could not read",
        ))
    }

    fn forget(&self) -> io::Result<()> {
        self.forgot.set(self.forgot.get() + 1);
        *self.kept.borrow_mut() = None;
        Ok(())
    }
}

fn connect_to(
    dirs: &brain_platform::dirs::Dirs,
    t: &super::tests::Fake,
    s: &dyn Secrets,
    typed: &str,
) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut typed = io::Cursor::new(typed.as_bytes().to_vec());
    connect(dirs, t, super::tests::API, t, s, &mut typed, &mut out)
}

#[test]
fn an_unreadable_old_key_is_not_called_nothing() {
    let (_dir, dirs) = home();
    let s = Unreadable::default();
    let refused = fake().on("/accounts", 401, r#"{"error":"Invalid API key"}"#);
    let e = format!(
        "{:#}",
        connect_to(&dirs, &refused, &s, &format!("{}\nall\n", test_key())).unwrap_err()
    );
    assert!(!e.contains("Nothing was kept"), "{e}");
    // On a first connect there was none: the words must not say one was kept.
    assert!(!e.contains("the key kept before"), "{e}");
    assert!(
        e.contains("whether a key was kept before could not be read"),
        "{e}"
    );
    assert!(e.contains("nothing there was changed"), "{e}");
    assert_eq!(s.forgot.get(), 0);

    // A connect that works still replaces it.
    let k = test_key();
    connect_to(&dirs, &fake(), &s, &format!("{k}\n1\n")).unwrap();
    assert_eq!(s.kept.borrow().as_deref(), Some(k.as_str()));
}

#[test]
fn a_failed_save_after_an_unreadable_key_forgets_nothing() {
    let (_dir, dirs) = home();
    let s = Unreadable::default();
    let config = dirs.config.join("config.toml");
    brain_platform::fs::remove(&config).unwrap();
    brain_platform::fs::create_dir_private(&config).unwrap();
    let e = format!(
        "{:#}",
        connect_to(&dirs, &fake(), &s, &format!("{}\nall\n", test_key())).unwrap_err()
    );
    assert_eq!(
        s.forgot.get(),
        0,
        "an item brain could not read was forgotten: {e}"
    );
    assert!(!e.contains("Nothing was kept"), "{e}");
    assert!(!e.contains("the key kept before"), "{e}");
    assert!(
        e.contains("whether a key was kept before could not be read"),
        "{e}"
    );
    assert!(e.contains("connect again"), "{e}");
}

/// A store that does not answer.
struct Unanswered;

impl Secrets for Unanswered {
    fn store(&self, _: &Key) -> io::Result<()> {
        panic!("stored after the store had not answered")
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the secret store has not answered: a window may be waiting",
        ))
    }

    fn forget(&self) -> io::Result<()> {
        panic!("forgot after the store had not answered")
    }
}

/// A person who must not be asked for anything.
struct NeverAsked;

impl super::Input for NeverAsked {
    fn key(&mut self) -> io::Result<zeroize::Zeroizing<String>> {
        panic!("asked for a key")
    }

    fn line(&mut self) -> io::Result<String> {
        panic!("asked for a choice")
    }
}

#[test]
fn no_key_is_asked_for_while_the_secret_store_has_not_answered() {
    let (_dir, dirs) = home();
    let t = fake();
    let mut out = Vec::new();
    let e = connect(
        &dirs,
        &t,
        super::tests::API,
        &t,
        &Unanswered,
        &mut NeverAsked,
        &mut out,
    )
    .unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.starts_with("the secret store has not answered: a window may be waiting. No key was"),
        "{e}"
    );
    assert!(e.contains("Answer the window if one is open"), "{e}");
    assert!(out.is_empty(), "a prompt was shown");
}

/// A store that opens and then fails, as macOS and Windows stores do at the read.
struct FailsAtRead;

impl Secrets for FailsAtRead {
    fn store(&self, _: &Key) -> io::Result<()> {
        panic!("a key was kept in a store that had failed");
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Err(io::Error::other(
            "the system's secret store: no logon session",
        ))
    }

    fn forget(&self) -> io::Result<()> {
        panic!("a store that had failed was asked to forget");
    }
}

#[test]
fn a_store_that_fails_at_the_read_asks_for_no_key() {
    let (_dir, dirs) = home();
    let e = format!(
        "{:#}",
        connect_to(
            &dirs,
            &fake(),
            &FailsAtRead,
            &format!("{}\nall\n", test_key())
        )
        .unwrap_err()
    );
    assert!(e.contains("no logon session. No key was asked for"), "{e}");
}

/// One log for every part of a connect, so the order they were used in can be read back.
type Log = RefCell<Vec<String>>;

/// A store that logs each read before it answers.
struct LoggedStore<'a>(&'a Log, FakeSecrets);

impl Secrets for LoggedStore<'_> {
    fn store(&self, key: &Key) -> io::Result<()> {
        self.0.borrow_mut().push("store".into());
        self.1.store(key)
    }
    fn load(&self) -> io::Result<Option<Key>> {
        self.0.borrow_mut().push("load".into());
        self.1.load()
    }
    fn forget(&self) -> io::Result<()> {
        self.1.forget()
    }
}

/// What the person types, logging when the key and each line are read.
struct LoggedInput<'a>(&'a Log, io::Cursor<Vec<u8>>);

impl super::Input for LoggedInput<'_> {
    fn key(&mut self) -> io::Result<zeroize::Zeroizing<String>> {
        self.0.borrow_mut().push("key".into());
        self.1.key()
    }
    fn line(&mut self) -> io::Result<String> {
        self.0.borrow_mut().push("line".into());
        super::Input::line(&mut self.1)
    }
}

/// The screen, logging each whole line as it is written.
struct LoggedOut<'a>(&'a Log);

impl io::Write for LoggedOut<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            self.0.borrow_mut().push(format!("out: {line}"));
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Zernio, logging each call.
struct LoggedZernio<'a>(&'a Log, super::tests::Fake);

impl super::client::Transport for LoggedZernio<'_> {
    fn get(&self, url: &str, key: &str) -> Result<super::client::Reply, super::client::Fault> {
        self.0.borrow_mut().push("get".into());
        self.1.get(url, key)
    }
}

/// The log of one connect that works.
fn logged_connect() -> Vec<String> {
    let (_dir, dirs) = home();
    let log = Log::default();
    let pace = fake();
    let zernio = LoggedZernio(&log, fake());
    let store = LoggedStore(&log, FakeSecrets::default());
    let mut input = LoggedInput(
        &log,
        io::Cursor::new(format!("{}\n1\n", test_key()).into_bytes()),
    );
    connect(
        &dirs,
        &zernio,
        super::tests::API,
        &pace,
        &store,
        &mut input,
        &mut LoggedOut(&log),
    )
    .unwrap();
    log.into_inner()
}

fn first(log: &[String], what: &str) -> usize {
    log.iter()
        .position(|l| l.starts_with(what))
        .unwrap_or_else(|| panic!("{what:?} not in {log:?}"))
}

#[test]
fn the_store_is_read_before_the_key_is_asked_for() {
    // The store can open a dialog of its own; it must be done before the person is asked to
    // paste, or the key goes into the screen with echo on.
    let log = logged_connect();
    let prompt = first(&log, "out: Paste your Zernio API key");
    assert!(first(&log, "load") < prompt, "{log:?}");
    assert!(prompt < first(&log, "key"), "{log:?}");
    assert_eq!(log.iter().filter(|l| *l == "load").count(), 1, "{log:?}");
}

#[test]
fn checking_is_said_before_zernio_is_asked() {
    let log = logged_connect();
    let checking = first(&log, "out: Checking the key with Zernio.");
    assert!(first(&log, "key") < checking, "{log:?}");
    assert!(checking < first(&log, "get"), "{log:?}");
}

#[test]
fn numbers_may_be_apart_by_any_white_space() {
    let k = test_key();
    for typed in ["1\t3", "1 \t 3", "1,\t3", "\t1\t\t3\t"] {
        let (_dir, dirs) = home();
        let s = FakeSecrets::default();
        let (r, _) = connect_with(&dirs, &fake(), &s, &format!("{k}\n{typed}\n"));
        r.unwrap_or_else(|e| panic!("{typed:?}: {e:#}"));
        assert_eq!(
            Config::load(&dirs).unwrap().feed.zernio.accounts,
            ["acc_ig", "acc_other"],
            "{typed:?}"
        );
    }
}

/// The key reads, and the choice after it fails as `kind`.
struct ChoiceFails(io::ErrorKind);

impl super::Input for ChoiceFails {
    fn key(&mut self) -> io::Result<zeroize::Zeroizing<String>> {
        Ok(zeroize::Zeroizing::new(test_key()))
    }

    fn line(&mut self) -> io::Result<String> {
        Err(io::Error::new(
            self.0,
            "the line typed is longer than 4096 bytes",
        ))
    }
}

#[test]
fn a_choice_that_cannot_be_read_says_what_is_kept() {
    for (kind, why) in [
        (io::ErrorKind::Interrupted, "stopped with Ctrl-C"),
        (
            io::ErrorKind::InvalidInput,
            "the line typed is longer than 4096 bytes",
        ),
    ] {
        let (_dir, dirs) = home();
        let s = FakeSecrets::default();
        let before = ["zk", "live", "BEFOREfake", "KEY", "0123456789"].join("_");
        *s.kept.borrow_mut() = Some(before.clone());
        let t = fake();
        let mut input = ChoiceFails(kind);
        let e = connect(
            &dirs,
            &t,
            super::tests::API,
            &t,
            &s,
            &mut input,
            &mut Vec::new(),
        )
        .unwrap_err();
        assert_eq!(
            format!("{e:#}"),
            format!("{why}. Nothing changed: the key connected before is still kept.")
        );
        assert_eq!(s.kept.borrow().as_deref(), Some(before.as_str()));
    }
}

#[test]
fn a_ctrl_v_that_did_not_paste_says_how_to() {
    // What a console that leaves Ctrl+V to brain sends: the one control character, no paste.
    let hint = "paste with a right click";
    for (typed, told) in [("\u{16}\n", true), ("two words\n", false)] {
        let (_dir, dirs) = home();
        let (r, _) = connect_with(&dirs, &fake(), &FakeSecrets::default(), typed);
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("does not look like a Zernio key"), "{e}");
        assert_eq!(e.contains(hint), told, "{e}");
        assert!(e.contains("Nothing was kept"), "{e}");
    }
}

/// A store brain has none of, or may not use: every use of it is refused with this kind.
struct NoStore(io::ErrorKind);

impl Secrets for NoStore {
    fn store(&self, _: &Key) -> io::Result<()> {
        Err(io::Error::new(self.0, "the system's secret store: refused"))
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Err(io::Error::new(self.0, "the system's secret store: refused"))
    }

    fn forget(&self) -> io::Result<()> {
        Err(io::Error::new(self.0, "the system's secret store: refused"))
    }
}

#[test]
fn a_store_brain_cannot_use_is_said_before_the_key_is_asked_for() {
    for (kind, todo) in [
        (io::ErrorKind::Unsupported, "such as GNOME Keyring"),
        (
            io::ErrorKind::PermissionDenied,
            "Unlock your keychain or keyring, let brain use it, and connect again",
        ),
        (
            io::ErrorKind::Other,
            "delete the nz.omit.brain.feed item in this computer's keychain, keyring or Credential \
             Manager",
        ),
        (io::ErrorKind::TimedOut, "Answer the window if one is open"),
    ] {
        let (_dir, dirs) = home();
        let t = fake();
        let mut typed = std::io::Cursor::new(format!("{}\nall\n", test_key()).into_bytes());
        let mut out = Vec::new();
        let e = connect(&dirs, &t, API, &t, &NoStore(kind), &mut typed, &mut out).unwrap_err();
        let e = format!("{e:#}");
        assert!(e.contains("the system's secret store: refused"), "{e}");
        assert!(e.contains(todo), "{e}");
        assert!(e.contains("No key was asked for"), "{e}");
        assert_eq!(typed.position(), 0, "the key was read");
        assert_eq!(String::from_utf8(out).unwrap(), "");
        assert!(t.calls.borrow().is_empty(), "Zernio was asked");
    }
}

/// Connecting replaces an item only where it is there and is no key.
#[test]
fn a_kept_item_that_is_no_key_reads_as_bad_data() {
    for bytes in [&[0xff, 0xfe][..], b"two words"] {
        let kind = super::kept_key(bytes).map(drop).map_err(|e| e.kind());
        assert_eq!(kind, Err(io::ErrorKind::InvalidData), "{bytes:?}");
    }
}
