//! The store, ported from the port's tests where they touch only the tables kept here. brain has
//! no reader of the store, so these count rows through a connection of their own.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};

use brain_index::{db, files};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_screen::{Keys, Kind, MIGRATIONS, Never, NewSegment, Store};
use rusqlite::Connection;
use zeroize::Zeroizing;

pub(crate) const NOTES: &str = "com.example.notes";

/// A key store a test holds: a key, or none yet, or one that cannot be read.
#[derive(Default)]
pub(crate) struct TestKeys {
    key: Mutex<Option<Vec<u8>>>,
    unreadable: bool,
    refuses_store: bool,
}

impl TestKeys {
    fn with(key: &[u8]) -> TestKeys {
        TestKeys {
            key: Mutex::new(Some(key.to_vec())),
            ..TestKeys::default()
        }
    }

    pub(crate) fn key(&self) -> Option<Vec<u8>> {
        self.key.lock().unwrap().clone()
    }
}

impl Keys for TestKeys {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        if self.unreadable {
            return Err(io::Error::other("the secret store is locked"));
        }
        Ok(self.key().map(Zeroizing::new))
    }

    fn store(&self, key: &[u8]) -> io::Result<()> {
        if self.refuses_store {
            return Err(io::Error::other("the secret store refused the item"));
        }
        *self.key.lock().unwrap() = Some(key.to_vec());
        Ok(())
    }
}

pub(crate) struct Opened {
    pub(crate) _home: tempfile::TempDir,
    pub(crate) dirs: Dirs,
    pub(crate) keys: TestKeys,
    pub(crate) store: Store,
}

pub(crate) fn open() -> Opened {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let keys = TestKeys::default();
    let store = Store::open(&dirs, &keys).unwrap();
    Opened {
        _home: home,
        dirs,
        keys,
        store,
    }
}

pub(crate) fn file(dirs: &Dirs) -> PathBuf {
    dirs.data.join(files::SCREEN)
}

pub(crate) fn raw(o: &Opened) -> Connection {
    db::open_keyed(&file(&o.dirs), MIGRATIONS, &o.keys.key().unwrap()).unwrap()
}

pub(crate) fn segment(title: &str, url: &str, at: i64) -> NewSegment {
    NewSegment {
        bundle_id: NOTES.into(),
        title: title.into(),
        url: url.into(),
        started_at: at,
        private: false,
        stretch_id: Some(7),
    }
}

#[test]
fn the_first_open_keeps_a_random_key_and_the_next_reads_it() {
    let o = open();
    let key = o.keys.key().unwrap();
    assert_eq!(key.len(), 32);
    assert_ne!(key, vec![0; 32]);
    drop(o.store);
    Store::open(&o.dirs, &o.keys).unwrap();
    assert_eq!(o.keys.key().unwrap(), key);
}

#[test]
fn a_wrong_key_is_refused_naming_the_file() {
    let o = open();
    drop(o.store);
    let err = Store::open(&o.dirs, &TestKeys::with(&[6; 32]))
        .err()
        .unwrap();
    assert!(format!("{err:#}").contains("screen.db"), "{err:#}");
}

#[test]
fn an_unreadable_key_opens_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let locked = TestKeys {
        unreadable: true,
        ..TestKeys::default()
    };
    let err = Store::open(&dirs, &locked).err().unwrap();
    assert!(format!("{err:#}").contains("secret store"), "{err:#}");
    assert!(!dirs.data.exists(), "made {}", dirs.data.display());

    let refusing = TestKeys {
        refuses_store: true,
        ..TestKeys::default()
    };
    assert!(Store::open(&dirs, &refusing).is_err());
    assert!(!file(&dirs).exists());

    let short = TestKeys::with(&[5; 16]);
    assert!(Store::open(&dirs, &short).is_err());
    assert!(!file(&dirs).exists());
}

#[test]
fn a_store_whose_key_is_gone_is_refused_and_no_new_key_is_kept() {
    let o = open();
    drop(o.store);
    let lost = TestKeys::default();
    let err = Store::open(&o.dirs, &lost).err().unwrap();
    assert!(format!("{err:#}").contains("key is gone"), "{err:#}");
    assert_eq!(lost.key(), None);
    Store::open(&o.dirs, &o.keys).unwrap();
}

#[test]
fn two_first_opens_keep_one_key() {
    /// Both opens find no key before either keeps one.
    struct Racing {
        lock: PathBuf,
        keys: TestKeys,
        loads: AtomicUsize,
        both_looked: Barrier,
    }
    impl Keys for Racing {
        /// The first two loads meet at the barrier; each later one is the second look, which
        /// is only safe under the key lock.
        fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
            let key = self.keys.load();
            if self.loads.fetch_add(1, Ordering::SeqCst) < 2 {
                self.both_looked.wait();
            } else {
                assert!(Lock::is_held(&self.lock), "a second look with no lock held");
            }
            key
        }
        fn store(&self, key: &[u8]) -> io::Result<()> {
            self.keys.store(key)
        }
    }

    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let racing = Arc::new(Racing {
        lock: dirs.data.join(files::SCREEN_KEY_LOCK),
        keys: TestKeys::default(),
        loads: AtomicUsize::new(0),
        both_looked: Barrier::new(2),
    });
    let opens: Vec<_> = (0..2)
        .map(|_| {
            let (dirs, racing) = (dirs.clone(), racing.clone());
            std::thread::spawn(move || Store::open(&dirs, &*racing).map(drop))
        })
        .collect();
    for open in opens {
        open.join().unwrap().unwrap();
    }
    Store::open(&dirs, &racing.keys).unwrap();
}

#[test]
fn never_holds_four_kinds() {
    let o = open();
    let rows = [
        Never {
            kind: Kind::App,
            key: NOTES.into(),
            names: vec![],
        },
        Never {
            kind: Kind::Site,
            key: "Bank.Example.".into(),
            names: vec![],
        },
        Never {
            kind: Kind::Client,
            key: "c-7".into(),
            names: vec![
                "Harbour Joinery".into(),
                "harbourjoinery.test".into(),
                "Ana Rivera <ana@harbourjoinery.test>".into(),
            ],
        },
        Never {
            kind: Kind::Folder,
            key: "Payroll".into(),
            names: vec![],
        },
    ];
    for row in &rows {
        o.store.set_never(row).unwrap();
    }
    let mut want = rows.to_vec();
    want[1].key = "bank.example".into();
    assert_eq!(o.store.never().unwrap(), want);

    let renamed = Never {
        names: vec!["Harbour Joinery Ltd".into()],
        ..rows[2].clone()
    };
    o.store.set_never(&renamed).unwrap();
    assert_eq!(o.store.never().unwrap()[2], renamed);

    assert!(o.store.remove_never(Kind::Folder, "Payroll").unwrap());
    assert!(!o.store.remove_never(Kind::Folder, "Payroll").unwrap());
    assert!(o.store.remove_never(Kind::Site, "BANK.example").unwrap());
    assert_eq!(o.store.never().unwrap().len(), 2);

    let err = raw(&o)
        .execute("INSERT INTO never (kind, key) VALUES ('person', 'x')", [])
        .unwrap_err();
    assert!(err.to_string().contains("CHECK"), "{err}");
}

#[test]
fn set_never_rejects_a_key_that_names_nothing() {
    let o = open();
    for rule in [
        "",
        ".",
        "localhost",
        "  ",
        "https://bank.example/",
        "bank.example/login",
        "bank.example?x=1",
        "me@bank.example",
        "bank.example#top",
        "bank example.com",
        "*",
        "*.",
        ".",
        "a*.bank.example",
        "bank.example,other.example",
        "bank.example;",
        "https:bank.example",
        "bank.example\\login",
        "bank.example\tother.example",
        "..bank.example",
        "bank..example",
        "*bank.example",
        "bank.example!",
        // Outside ASCII with no `xn--` form: UTS 46 refuses a label that starts with a mark.
        "\u{301}bank.example",
        // Part of an IPv4 address: a browser reads it as another address, so it gates nothing.
        "192.168.1",
        "3.14",
        // A last label of `0x` and hex digits is a number too.
        "192.168.1.0x14",
        "192.168.0x1",
        "10.0.0.0xff",
        "10.0x",
    ] {
        let row = Never {
            kind: Kind::Site,
            key: rule.into(),
            names: vec![],
        };
        assert!(o.store.set_never(&row).is_err(), "{rule:?}");
    }
    let empty = Never {
        kind: Kind::App,
        key: " ".into(),
        names: vec![],
    };
    assert!(o.store.set_never(&empty).is_err());
    assert!(o.store.never().unwrap().is_empty());
}

/// A site written as its hosts (`*.bank.example`, `.bank.example`) is kept as the domain, which
/// gates the domain and every host under it; kept as written it would match no host.
#[test]
fn a_site_written_as_its_hosts_gates_the_domain() {
    let o = open();
    for rule in [".bank.example", "*.bank.example", " *.Bank.Example. "] {
        let row = Never {
            kind: Kind::Site,
            key: rule.into(),
            names: vec![],
        };
        o.store.set_never(&row).unwrap();
    }
    let kept: Vec<String> = o
        .store
        .never()
        .unwrap()
        .into_iter()
        .map(|n| n.key)
        .collect();
    assert_eq!(kept, ["bank.example"]);
    for host in ["bank.example", "www.bank.example"] {
        assert!(
            brain_platform::screen::domain_rule_matches(&kept[0], host),
            "{host}"
        );
    }
}

#[test]
fn sensitive_on_lists_the_entries_turned_on() {
    let o = open();
    assert!(o.store.sensitive_on().unwrap().is_empty());
    raw(&o)
        .execute_batch(
            "INSERT INTO sensitive_on (kind, key) VALUES ('site', 'bank.example');
             INSERT INTO sensitive_on (kind, key) VALUES ('app', 'com.example.vault');",
        )
        .unwrap();
    assert_eq!(
        o.store.sensitive_on().unwrap(),
        [
            (Kind::App, "com.example.vault".to_string()),
            (Kind::Site, "bank.example".to_string()),
        ]
    );
    let err = raw(&o)
        .execute(
            "INSERT INTO sensitive_on (kind, key) VALUES ('client', 'c-1')",
            [],
        )
        .unwrap_err();
    assert!(err.to_string().contains("CHECK"), "{err}");
}

#[test]
fn a_never_row_that_does_not_read_is_an_error_not_a_shorter_list() {
    let o = open();
    raw(&o)
        .execute(
            "INSERT INTO never (kind, key, names) VALUES ('client', 'c-1', 'not json')",
            [],
        )
        .unwrap();
    assert!(o.store.never().is_err());
}

#[test]
fn a_segment_is_kept_scrubbed_and_closes() {
    let o = open();
    let mut new = segment(
        "Card 4111 1111 1111 1111 - Checkout",
        "https://user:pw@shop.example/pay?token=x",
        100,
    );
    new.bundle_id = "com.example.browser".into();
    let id = o.store.open_segment(&new).unwrap();
    o.store.close_segment(id, 160).unwrap();
    type Row = (
        String,
        String,
        String,
        i64,
        Option<i64>,
        bool,
        Option<i64>,
        i64,
    );
    let row: Row = raw(&o)
        .query_row(
            "SELECT bundle_id, title, url, started_at, ended_at, private, stretch_id, marked
             FROM screen_segments",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "com.example.browser".into(),
            "Card [CARD] - Checkout".into(),
            "https://shop.example/pay".into(),
            100,
            Some(160),
            false,
            Some(7),
            0
        )
    );
}

#[test]
fn the_file_holds_nothing_in_plain_text() {
    let o = open();
    o.store
        .open_segment(&segment("pelican canary title", "", 1))
        .unwrap();
    let client = Never {
        kind: Kind::Client,
        key: "c-9".into(),
        names: vec!["Heron Plumbing".into()],
    };
    o.store.set_never(&client).unwrap();
    // Read while the store is open: the last connection to close takes the WAL with it, and the
    // WAL is where the newest titles are.
    let wal = std::fs::read(file(&o.dirs).with_extension("db-wal")).unwrap();
    assert!(!wal.is_empty(), "the WAL holds the writes");
    let mut bytes = std::fs::read(file(&o.dirs)).unwrap();
    bytes.extend(wal);
    for plain in [&b"pelican"[..], b"Heron", b"CREATE TABLE"] {
        let found = bytes.windows(plain.len()).any(|w| w == plain);
        assert!(!found, "{} is in the file", String::from_utf8_lossy(plain));
    }
}

#[test]
fn a_store_that_cannot_be_read_is_paused_and_off() {
    let o = open();
    o.store.set_enabled(true).unwrap();
    assert!(o.store.enabled());
    assert!(!o.store.paused(100));
    raw(&o)
        .execute_batch("DROP TABLE screen_pauses; DROP TABLE screen_settings;")
        .unwrap();
    assert!(o.store.paused(100));
    assert!(!o.store.enabled());
}

#[test]
fn the_store_has_no_text_link_client_or_change_table() {
    let o = open();
    let tables: Vec<String> = raw(&o)
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        tables,
        [
            "history_moved",
            "never",
            "schema_migrations",
            "screen_marks",
            "screen_pauses",
            "screen_purges",
            "screen_segments",
            "screen_settings",
            "sensitive_on",
        ]
    );
}

#[test]
fn pause_and_resume_write_pause_rows() {
    let o = open();
    let store = &o.store;
    assert!(!store.paused(100));
    assert_eq!(store.paused_until(100).unwrap(), None);
    store.pause(100, 200, "manual").unwrap();
    assert!(store.paused(150));
    assert_eq!(store.paused_until(150).unwrap(), Some(200));
    assert!(!store.paused(200));
    store.resume(120).unwrap();
    assert!(!store.paused(150));
    let row: (i64, i64, String) = raw(&o)
        .query_row(
            "SELECT started_at, ended_at, reason FROM screen_pauses",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (100, 120, "manual".into()));
}

#[test]
fn settings_and_enabled_default_off() {
    let o = open();
    let store = &o.store;
    assert!(!store.enabled());
    store.set_enabled(true).unwrap();
    assert!(store.enabled());
    store.set_enabled(false).unwrap();
    assert!(!store.enabled());
    assert_eq!(store.setting("k").unwrap(), None);
    store.set_setting("k", "v").unwrap();
    assert_eq!(store.setting("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn the_screen_folder_and_file_are_owner_only() {
    let o = open();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&o.dirs.data.join(files::SCREEN_DIR)), 0o700);
        assert_eq!(mode(&file(&o.dirs)), 0o600);
    }
    #[cfg(not(unix))]
    assert!(file(&o.dirs).exists());
}

/// A rule written outside ASCII is kept in the form a browser gives its host in, so it gates the
/// host however the address is written.
#[test]
fn a_site_outside_ascii_gates_its_ascii_host() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "Bücher.example".into(),
        names: vec![],
    };
    o.store.set_never(&row).unwrap();
    let kept = o.store.never().unwrap().remove(0).key;
    assert_eq!(kept, "xn--bcher-kva.example");
    for host in ["xn--bcher-kva.example", "www.bücher.example"] {
        assert!(
            brain_platform::screen::domain_rule_matches(&kept, host),
            "{host}"
        );
    }
}

/// The store's times are seconds since 1970. A time too large to be one, as a millisecond time
/// is, is refused rather than kept as a pause or segment thousands of years away; asked whether it
/// is paused at such a time, the store says yes.
#[test]
fn the_store_takes_its_times_in_seconds() {
    let o = open();
    let now_s = 1_766_400_000;
    o.store.pause(now_s, now_s + 3_600, "manual").unwrap();
    assert!(o.store.paused(now_s + 1_800));
    assert!(!o.store.paused(now_s + 3_600));
    assert_eq!(o.store.paused_until(now_s).unwrap(), Some(now_s + 3_600));

    let now_ms = now_s * 1_000;
    assert!(o.store.pause(now_ms, now_ms + 60_000, "manual").is_err());
    // Each end is checked alone, and a time before 1970 is no time either.
    assert!(o.store.pause(now_s, now_ms, "manual").is_err());
    assert!(o.store.pause(now_ms, now_s, "manual").is_err());
    assert!(o.store.pause(-1, now_s, "manual").is_err());
    assert!(o.store.paused(now_ms));
    assert!(o.store.resume(now_ms).is_err());
    assert!(o.store.paused_until(now_ms).is_err());
    assert!(o.store.open_segment(&segment("t", "", now_ms)).is_err());
    let id = o.store.open_segment(&segment("t", "", now_s)).unwrap();
    assert!(o.store.close_segment(id, now_ms).is_err());
    o.store.close_segment(id, now_s + 60).unwrap();
    // The last second of the year 9999 is the last time kept.
    o.store.pause(now_s, 253_402_300_799, "manual").unwrap();
    assert!(o.store.pause(now_s, 253_402_300_800, "manual").is_err());
}

#[test]
fn a_pause_that_ends_before_it_starts_is_refused() {
    let o = open();
    assert!(o.store.pause(1_766_400_000, 3_600, "manual").is_err());
    assert!(
        o.store
            .pause(1_766_400_000, 1_766_400_000, "manual")
            .is_err()
    );
    assert!(!o.store.paused(1_766_400_000));
    o.store
        .pause(1_766_400_000, 1_766_400_001, "manual")
        .unwrap();
}

#[test]
fn a_whole_ipv4_address_is_kept_as_a_site() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "192.168.1.20".into(),
        names: vec![],
    };
    o.store.set_never(&row).unwrap();
    let kept = o.store.never().unwrap().remove(0).key;
    assert_eq!(kept, "192.168.1.20");
    assert!(brain_platform::screen::domain_rule_matches(
        &kept,
        "192.168.1.20:8080"
    ));
}

#[test]
fn a_closing_ideographic_dot_is_no_part_of_a_host() {
    assert!(brain_platform::screen::domain_rule_matches(
        "bank.example",
        "bank.example\u{3002}"
    ));
    assert_eq!(
        brain_platform::screen::normalise_host("bank.example\u{3002}"),
        "bank.example"
    );
}

#[test]
fn an_ascii_rule_gates_a_host_with_no_xn_form() {
    assert!(brain_platform::screen::domain_rule_matches(
        "bank.example",
        "\u{301}x.bank.example"
    ));
}

#[test]
fn a_site_with_digits_and_underscores_is_kept() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "my_bank-24.example".into(),
        names: vec![],
    };
    o.store.set_never(&row).unwrap();
    let kept: Vec<String> = o
        .store
        .never()
        .unwrap()
        .into_iter()
        .map(|n| n.key)
        .collect();
    assert_eq!(kept, ["my_bank-24.example"]);
}

/// A last label that starts with `0x` but holds other than hex digits is no number, so the site
/// is a name and is kept.
#[test]
fn a_last_label_of_0x_and_letters_is_a_name() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "intranet.0xzz".into(),
        names: vec![],
    };
    o.store.set_never(&row).unwrap();
    assert_eq!(o.store.never().unwrap().remove(0).key, "intranet.0xzz");
}

/// A whole IPv6 address is a site, kept in the form a browser's host has, and gates that host
/// however it is written.
#[test]
fn a_whole_ipv6_address_is_kept_as_a_site() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "[2001:db8::1]".into(),
        names: vec![],
    };
    o.store.set_never(&row).unwrap();
    let kept = o.store.never().unwrap().remove(0).key;
    assert_eq!(kept, "2001:db8::1");
    for host in ["[2001:db8::1]", "[2001:0db8:0::1]:8443"] {
        assert!(
            brain_platform::screen::domain_rule_matches(&kept, host),
            "{host}"
        );
    }
    let part = Never {
        kind: Kind::Site,
        key: "[2001:db8::]x".into(),
        names: vec![],
    };
    assert!(o.store.set_never(&part).is_err());
}

#[test]
fn an_id_a_delete_freed_is_never_used_again() {
    let o = open();
    let raw = raw(&o);
    let first = o.store.open_segment(&segment("a", "", 100)).unwrap();
    raw.execute("DELETE FROM screen_segments", []).unwrap();
    assert!(o.store.open_segment(&segment("b", "", 200)).unwrap() > first);

    let purge = || {
        raw.execute("INSERT INTO screen_purges (requested_at) VALUES (1)", [])
            .unwrap();
        raw.last_insert_rowid()
    };
    let first = purge();
    raw.execute("DELETE FROM screen_purges", []).unwrap();
    assert!(purge() > first);
}

#[test]
fn a_private_segment_keeps_app_and_times_only() {
    let o = open();
    let mut new = segment("pelican", "https://shop.example/pay", 100);
    new.private = true;
    o.store.open_segment(&new).unwrap();
    let row: (String, String, String, i64) = raw(&o)
        .query_row(
            "SELECT bundle_id, title, url, started_at FROM screen_segments",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(row, (NOTES.into(), "".into(), "".into(), 100));
}

#[test]
fn a_pause_holds_and_resumes_when_the_clock_is_set_back() {
    let o = open();
    o.store.pause(1000, 4600, "manual").unwrap();
    assert!(o.store.paused(990));
    assert_eq!(o.store.paused_until(990).unwrap(), Some(4600));
    o.store.resume(995).unwrap();
    assert!(!o.store.paused(995));
    assert!(!o.store.paused(1000));
}

#[test]
fn a_segment_never_ends_before_it_starts() {
    let o = open();
    let id = o.store.open_segment(&segment("a", "", 1000)).unwrap();
    o.store.close_segment(id, 990).unwrap();
    let end: i64 = raw(&o)
        .query_row("SELECT ended_at FROM screen_segments", [], |r| r.get(0))
        .unwrap();
    assert_eq!(end, 1000);
}

#[test]
fn the_tables_refuse_a_time_or_flag_the_store_would() {
    let o = open();
    let raw = raw(&o);
    for values in [
        "1766400000000, NULL, 0, 0",
        "-1, NULL, 0, 0",
        "100, 99, 0, 0",
        "100, 1766400000000, 0, 0",
        "100, NULL, 2, 0",
        "100, NULL, 0, 2",
    ] {
        let sql = format!(
            "INSERT INTO screen_segments (bundle_id, title, url, started_at, ended_at, private, marked)
             VALUES ('a', '', '', {values})"
        );
        assert!(raw.execute(&sql, []).is_err(), "{values}");
    }
    for sql in [
        "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (1766400000000, NULL, '')",
        "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (1, 1766400000000, '')",
        "INSERT INTO screen_marks (at) VALUES (1766400000000)",
    ] {
        assert!(raw.execute(sql, []).is_err(), "{sql}");
    }
}

#[test]
fn a_mark_id_a_delete_freed_is_never_used_again() {
    let o = open();
    let raw = raw(&o);
    let mark = || {
        raw.execute("INSERT INTO screen_marks (at) VALUES (1)", [])
            .unwrap();
        raw.last_insert_rowid()
    };
    let first = mark();
    raw.execute("DELETE FROM screen_marks", []).unwrap();
    assert!(mark() > first);
}

#[test]
fn a_refused_site_is_not_quoted_in_the_error() {
    let o = open();
    let row = Never {
        kind: Kind::Site,
        key: "https://me:hunter2@bank.example/reset?token=abc".into(),
        names: vec![],
    };
    let errors = [
        o.store.set_never(&row).unwrap_err(),
        o.store.remove_never(Kind::Site, &row.key).unwrap_err(),
    ];
    for err in errors {
        let said = format!("{err:#}");
        assert!(
            !said.contains("hunter2") && !said.contains("token=abc"),
            "{said}"
        );
    }
}

#[test]
fn a_damaged_never_row_is_not_quoted_in_the_error() {
    let o = open();
    raw(&o)
        .execute(
            "INSERT INTO never (kind, key, names) VALUES ('client', 'c-1', '\"Heron Plumbing\"')",
            [],
        )
        .unwrap();
    let said = format!("{:#}", o.store.never().unwrap_err());
    assert!(!said.contains("Heron"), "{said}");
}

#[test]
fn debug_shows_no_title_address_or_name() {
    let new = segment("pelican", "https://shop.example/pay", 1);
    let client = Never {
        kind: Kind::Client,
        key: "c-9".into(),
        names: vec!["Heron Plumbing".into()],
    };
    let said = format!("{new:?} {client:?}");
    for held in ["pelican", "shop.example", "Heron"] {
        assert!(!said.contains(held), "{said}");
    }
}
