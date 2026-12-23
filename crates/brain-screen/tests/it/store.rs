//! The store, ported from the port's tests where they touch only the tables kept here. brain has
//! no reader of the store, so these count rows through a connection of their own.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};

use brain_index::{db, files};
use brain_platform::dirs::Dirs;
use brain_screen::{Keys, Kind, MIGRATIONS, Never, NewSegment, Store};
use rusqlite::Connection;
use zeroize::Zeroizing;

const NOTES: &str = "com.example.notes";

/// A key store a test holds: a key, or none yet, or one that cannot be read.
#[derive(Default)]
struct TestKeys {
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

    fn key(&self) -> Option<Vec<u8>> {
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

struct Opened {
    _home: tempfile::TempDir,
    dirs: Dirs,
    keys: TestKeys,
    store: Store,
}

fn open() -> Opened {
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

fn file(dirs: &Dirs) -> PathBuf {
    dirs.data.join(files::SCREEN)
}

fn raw(o: &Opened) -> Connection {
    db::open_keyed(&file(&o.dirs), MIGRATIONS, &o.keys.key().unwrap()).unwrap()
}

fn segment(title: &str, url: &str, at: i64) -> NewSegment {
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
        keys: TestKeys,
        loads: AtomicUsize,
        both_looked: Barrier,
    }
    impl Keys for Racing {
        /// The first two loads meet at the barrier; each later one is slow to answer, so two
        /// opens with no lock between them both read no key and keep two.
        fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
            let key = self.keys.load();
            if self.loads.fetch_add(1, Ordering::SeqCst) < 2 {
                self.both_looked.wait();
            } else {
                std::thread::sleep(std::time::Duration::from_millis(100));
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
    Store::open(&dirs, &*racing).unwrap();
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

/// A folder key the rules cannot hold would gate every window, so it is refused while the person
/// is there to hear it; a row already there is still taken off.
#[test]
fn set_never_rejects_a_folder_key_that_holds_nothing() {
    let o = open();
    let folder = |key: &str| Never {
        kind: Kind::Folder,
        key: key.into(),
        names: vec![],
    };
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("Archive/old")).unwrap();
    let gone = format!("{}/Gone/..", home.path().display());
    // It resolves today, and would stop loading when `old` is removed.
    let back = format!("{}/Archive/old/..", home.path().display());
    let keys = [
        ".",
        "./",
        "\u{200e}",
        "clients/..",
        "clients\\..",
        "clients/..\u{200e}",
        &gone,
        &back,
    ];
    let taken: Vec<&str> = (keys.into_iter())
        .filter(|key| o.store.set_never(&folder(key)).is_ok())
        .collect();
    assert!(taken.is_empty(), "{taken:?}");
    assert!(o.store.never().unwrap().is_empty());
    o.store.set_never(&folder("clients/.")).unwrap();
    // An app's id is no path, so it is not read as one.
    let app = Never {
        kind: Kind::App,
        ..folder("./")
    };
    o.store.set_never(&app).unwrap();
    raw(&o)
        .execute("INSERT INTO never (kind, key) VALUES ('folder', './')", [])
        .unwrap();
    assert!(o.store.remove_never(Kind::Folder, "./").unwrap());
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
    let id = o
        .store
        .open_segment(&segment(
            "Card 4111 1111 1111 1111 - Checkout",
            "https://user:pw@shop.example/pay?token=x",
            100,
        ))
        .unwrap();
    o.store.close_segment(id, 160).unwrap();
    let row: (String, String, i64, Option<i64>, Option<i64>, i64) = raw(&o)
        .query_row(
            "SELECT title, url, started_at, ended_at, stretch_id, marked FROM screen_segments",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "Card [CARD] - Checkout".into(),
            "https://shop.example/pay".into(),
            100,
            Some(160),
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
    drop(o.store);
    let mut bytes = std::fs::read(file(&o.dirs)).unwrap();
    if let Ok(wal) = std::fs::read(file(&o.dirs).with_extension("db-wal")) {
        bytes.extend(wal);
    }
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
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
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
