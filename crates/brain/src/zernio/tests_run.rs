//! `brain feed zernio pull` as the command runs it: what it says, and that only a note new or
//! updated goes to the index. Every value is invented, as in `tests`.

use std::cell::RefCell;
use std::path::PathBuf;

use brain_index::store::Updating;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_dir_private, remove, write_atomic};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::tests::{API, Fake, FakeSecrets, P1_NUMBERS, fake, test_key};
use super::tests_key::home;
use super::{Source, index_pulled, pull_and_save};
use crate::config::Config;
use crate::import::provider::{Provider, export_memory};

const QUOTA: &str = r#"{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;

/// A data folder with a vault and both accounts ticked, and the secrets a pull reads the key from.
pub(super) struct Home {
    dir: tempfile::TempDir,
    pub(super) dirs: Dirs,
    secrets: FakeSecrets,
}

/// What one run gave back, what it said, and each time it asked for the index, whether it held
/// the lock.
pub(super) struct Ran {
    pub(super) result: anyhow::Result<()>,
    pub(super) said: String,
    pub(super) indexed: Vec<bool>,
}

impl Home {
    /// A home whose store holds the key, or none when `connected` is false.
    pub(super) fn new(connected: bool) -> Home {
        let (dir, dirs) = home();
        create_dir_private(&dir.path().join("vault")).unwrap();
        Config::edit(&dirs, |c| {
            c.feed.zernio.accounts = vec!["acc_ig".into(), "acc_yt".into()];
        })
        .unwrap();
        let secrets = FakeSecrets::default();
        if connected {
            *secrets.kept.borrow_mut() = Some(test_key());
        }
        Home { dir, dirs, secrets }
    }

    pub(super) fn pull(&self, t: &Fake) -> Ran {
        let indexed = RefCell::new(Vec::new());
        let mut out = Vec::new();
        let result = pull_and_save(
            &self.dirs,
            &Source {
                transport: t,
                api: API,
                pace: t,
                secrets: &self.secrets,
            },
            "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
            &TimeZone::UTC,
            None,
            &mut out,
            &mut |_, locked, _| {
                indexed.borrow_mut().push(locked);
                Ok(())
            },
        );
        Ran {
            result,
            said: String::from_utf8(out).unwrap(),
            indexed: indexed.into_inner(),
        }
    }

    pub(super) fn note(&self) -> PathBuf {
        self.dir.path().join("vault/feeds/zernio/2026-W51.md")
    }
}

/// Every post's numbers in: four rows with numbers.
fn full() -> Fake {
    fake().on("/analytics?postId=p2", 200, P1_NUMBERS)
}

#[test]
fn a_pull_says_what_it_read_and_what_it_wrote() {
    let ran = Home::new(true).pull(&fake());
    ran.result.unwrap();
    for line in [
        "Zernio, week 2026-W51: 3 posts this week, numbers for 3 rows.",
        "2 booked through Zernio, 1 published natively.",
        "feeds/zernio/2026-W51.md: written",
    ] {
        assert!(ran.said.contains(line), "{line:?} not in {}", ran.said);
    }
    assert_eq!(ran.indexed, [true], "{}", ran.said);
}

/// A folder the upgrade may refuse gets no note, as with every import, and Zernio is not asked.
#[test]
fn a_pull_on_a_folder_with_a_damaged_record_writes_no_note() {
    let home = Home::new(true);
    write_atomic(
        &home.dirs.data,
        std::path::Path::new(brain_index::files::HOURS),
        "not a database ".repeat(400).as_bytes(),
        Privacy::Private,
    )
    .unwrap();
    let zernio = fake();
    let ran = home.pull(&zernio);
    assert!(!home.note().exists(), "{}", ran.said);
    let why = ran.result.unwrap_err();
    assert!(why.chain().any(|c| c.is::<Updating>()), "{why:#}");
    assert!(
        ran.indexed.is_empty() && ran.said.is_empty(),
        "{}",
        ran.said
    );
    assert!(zernio.calls.borrow().is_empty());
}

/// Only a conversation is written in parts, so a dated note saved under a part's name here says
/// nothing of the week.
#[test]
fn a_dated_file_named_like_a_part_stops_no_pull() {
    let home = Home::new(true);
    let folder = home.note().parent().unwrap().to_path_buf();
    create_dir_private(folder.parent().unwrap()).unwrap();
    create_dir_private(&folder).unwrap();
    let dated = export_memory(Provider::ChatGpt, "a dated note", Some(1_767_398_400), "me");
    let text = dated.unwrap().text;
    let name = std::path::Path::new("2026-W51-2.md");
    write_atomic(&folder, name, text.as_bytes(), Privacy::Normal).unwrap();
    let ran = home.pull(&full());
    assert!(ran.said.contains("2026-W51.md: written"), "{}", ran.said);
    assert_eq!(std::fs::read_to_string(folder.join(name)).unwrap(), text);
}

#[test]
fn a_note_kept_as_it_was_is_not_indexed() {
    let home = Home::new(true);
    assert_eq!(home.pull(&full()).indexed.len(), 1);
    let ran = home.pull(&fake().on("/analytics?postId=p1", 429, QUOTA));
    assert!(
        ran.said
            .contains("kept as it was; this pull did not have all the numbers the note holds"),
        "{}",
        ran.said
    );
    assert!(
        ran.indexed.is_empty(),
        "a note kept as it was was indexed: {}",
        ran.said
    );
}

#[test]
fn a_note_kept_as_it_was_says_how_to_take_this_pull() {
    let home = Home::new(true);
    home.pull(&full()).result.unwrap();
    let cut = fake().on("/analytics?postId=p1", 429, QUOTA);
    let ran = home.pull(&cut);
    assert!(
        ran.said
            .contains("; to take this pull instead, delete the note and pull again"),
        "{}",
        ran.said
    );
    // Doing so takes it.
    remove(&home.note()).unwrap();
    let ran = home.pull(&cut);
    assert!(ran.said.contains("2026-W51.md: written"), "{}", ran.said);
    assert!(
        std::fs::read_to_string(home.note())
            .unwrap()
            .contains("try again after")
    );
}

#[test]
fn a_note_already_up_to_date_is_not_indexed() {
    let home = Home::new(true);
    assert_eq!(home.pull(&full()).indexed.len(), 1);
    let ran = home.pull(&full());
    assert!(
        ran.said.contains("2026-W51.md: already up to date"),
        "{}",
        ran.said
    );
    assert!(!ran.said.contains("written"), "{}", ran.said);
    assert!(ran.indexed.is_empty(), "{}", ran.said);
}

#[test]
fn a_note_the_person_changed_is_left_and_not_indexed() {
    let home = Home::new(true);
    home.pull(&full()).result.unwrap();
    let mut text = std::fs::read_to_string(home.note()).unwrap();
    text.push_str("\nMy own line.\n");
    write_atomic(
        home.note().parent().unwrap(),
        std::path::Path::new("2026-W51.md"),
        text.as_bytes(),
        Privacy::Normal,
    )
    .unwrap();
    let ran = home.pull(&full());
    assert!(
        ran.said.contains("2026-W51.md: left as you changed it"),
        "{}",
        ran.said
    );
    assert_eq!(std::fs::read_to_string(home.note()).unwrap(), text);
    assert!(ran.indexed.is_empty(), "{}", ran.said);
}

#[test]
fn a_note_written_in_is_theirs_however_little_a_pull_read() {
    let folder = |home: &Home| home.note().parent().unwrap().to_path_buf();
    let put = |home: &Home, text: &str| {
        let name = std::path::Path::new("2026-W51.md");
        write_atomic(&folder(home), name, text.as_bytes(), Privacy::Normal).unwrap();
    };
    // Fewer numbers than either file says it holds.
    let fewer = || full().on("/analytics?postId=p1", 500, "{}");
    let written_in = Home::new(true);
    written_in.pull(&full()).result.unwrap();
    let text = std::fs::read_to_string(written_in.note()).unwrap();
    put(&written_in, &format!("{text}\nMy own line.\n"));
    let own = Home::new(true);
    create_dir_private(folder(&own).parent().unwrap()).unwrap();
    create_dir_private(&folder(&own)).unwrap();
    put(&own, "---\ntitle: Mine\nnumbers_read: 99\n---\nMy week.\n");
    for home in [written_in, own] {
        let before = std::fs::read_to_string(home.note()).unwrap();
        let ran = home.pull(&fewer());
        assert!(
            ran.said.contains("2026-W51.md: left as you changed it"),
            "{}",
            ran.said
        );
        assert!(!ran.said.contains("delete the note"), "{}", ran.said);
        assert_eq!(std::fs::read_to_string(home.note()).unwrap(), before);
    }
    // One nobody wrote in is kept, with the way to take the pull and no word on their lines.
    let home = Home::new(true);
    home.pull(&full()).result.unwrap();
    let ran = home.pull(&fewer());
    assert!(
        ran.said.ends_with(
            "2026-W51.md: kept as it was; this pull did not have all the numbers the note holds; \
             to take this pull instead, delete the note and pull again\n"
        ),
        "{}",
        ran.said
    );
}

#[test]
fn a_file_brain_did_not_write_is_left_as_it_is() {
    // A file of the person's own at the note's path says nothing of numbers: it is theirs, not a
    // fuller note, whatever this pull read.
    let home = Home::new(true);
    let own = "My plans for the week.\n";
    let folder = home.note().parent().unwrap().to_path_buf();
    create_dir_private(folder.parent().unwrap()).unwrap();
    create_dir_private(&folder).unwrap();
    write_atomic(
        &folder,
        std::path::Path::new("2026-W51.md"),
        own.as_bytes(),
        Privacy::Normal,
    )
    .unwrap();
    let ran = home.pull(&fake());
    assert!(
        ran.said.contains("2026-W51.md: left as you changed it"),
        "{}",
        ran.said
    );
    assert!(!ran.said.contains("kept as it was"), "{}", ran.said);
    assert_eq!(std::fs::read_to_string(home.note()).unwrap(), own);
    assert!(ran.indexed.is_empty());
}

#[test]
fn a_note_that_looks_like_a_secret_is_not_written_or_indexed() {
    // No text of Zernio's comes this far: the person's own name, in the frontmatter, does.
    let home = Home::new(true);
    Config::edit(&home.dirs, |c| c.me = "secret: patience99".into()).unwrap();
    let ran = home.pull(&fake());
    assert!(
        ran.said
            .contains("2026-W51.md: not written, it looks like it holds a key or password"),
        "{}",
        ran.said
    );
    assert!(!home.note().exists());
    assert!(ran.indexed.is_empty(), "{}", ran.said);
}

#[test]
fn unticking_an_account_keeps_the_counted_note() {
    // The rows of an account no longer read are not in the pull: brain cannot tell that from
    // numbers lost, so the counted note stays, and the way to take the new pull is said.
    let home = Home::new(true);
    home.pull(&full()).result.unwrap();
    let before = std::fs::read_to_string(home.note()).unwrap();
    Config::edit(&home.dirs, |c| {
        c.feed.zernio.accounts = vec!["acc_ig".into()]
    })
    .unwrap();
    let ran = home.pull(&full());
    assert!(
        ran.said.contains(
            "2026-W51.md: kept as it was; this pull did not have all the numbers the note holds; to take \
             this pull instead, delete the note and pull again"
        ),
        "{}",
        ran.said
    );
    assert_eq!(std::fs::read_to_string(home.note()).unwrap(), before);
}

#[test]
fn a_note_kept_for_a_list_not_read_names_the_account_and_what_to_do() {
    let home = Home::new(true);
    home.pull(&fake()).result.unwrap();
    let before = std::fs::read_to_string(home.note()).unwrap();
    let ran = home.pull(&full().on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        401,
        "{}",
    ));
    for said in [
        "The native posts of instagram @garden.notes could not be read in this pull.",
        "Reconnect that account in Zernio, then pull again.",
        "2026-W51.md: kept as it was; this pull did not have all the numbers the note holds",
    ] {
        assert!(ran.said.contains(said), "{said:?} not in {}", ran.said);
    }
    assert!(ran.indexed.is_empty(), "{}", ran.said);
    assert_eq!(std::fs::read_to_string(home.note()).unwrap(), before);
}

#[test]
fn a_note_kept_for_an_accounts_login_on_the_numbers_says_so() {
    let home = Home::new(true);
    home.pull(&full()).result.unwrap();
    let before = std::fs::read_to_string(home.note()).unwrap();
    let login = r#"{"error":"Reconnect the account","code":"reconnect_required"}"#;
    let ran = home.pull(&full().on("/analytics?postId=p2", 401, login));
    let line = ran.said.lines().find(|l| {
        l.starts_with("The numbers of 1 post(s) of instagram @garden.notes could not be read")
    });
    let line = line.unwrap_or_else(|| panic!("{}", ran.said));
    assert!(
        line.ends_with("Reconnect that account in Zernio, then pull again."),
        "{line}"
    );
    assert!(ran.said.contains("kept as it was"), "{}", ran.said);
    assert_eq!(std::fs::read_to_string(home.note()).unwrap(), before);
}

#[test]
fn a_pull_with_no_key_says_connect_first() {
    let ran = Home::new(false).pull(&fake());
    let e = format!("{:#}", ran.result.unwrap_err());
    assert!(e.contains("not connected yet"), "{e}");
    assert!(ran.said.is_empty() && ran.indexed.is_empty());
}

#[test]
fn a_pull_zernio_stops_writes_nothing() {
    let native = "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100";
    let posts = "/posts?limit=100&page=1&includeHidden=true";
    let quota = "Zernio's quota is used up; try again after 2026-12-22T00:00:00Z.";
    let mut stops = vec![(fake().on_v2(native, 429, QUOTA), quota)];
    for path in ["/accounts", posts] {
        for (status, body, line) in [
            (429, QUOTA, quota),
            (202, "{}", "Zernio is still getting ready; try again soon."),
            (
                424,
                "{}",
                "Zernio answered that it could not; try again later.",
            ),
        ] {
            stops.push((fake().on(path, status, body), line));
        }
    }
    for (t, line) in stops {
        let home = Home::new(true);
        let ran = home.pull(&t);
        // The command gives an error's words on the error output, and a status that is not 0.
        let Err(e) = ran.result else {
            panic!("a pull that read nothing was a success: {}", ran.said);
        };
        assert_eq!(e.to_string(), line);
        assert_eq!(ran.said, "");
        assert!(ran.indexed.is_empty());
        assert!(!home.dir.path().join("vault/feeds").exists());
    }
}

#[test]
fn a_pull_with_no_accounts_ticked_never_opens_the_store() {
    let home = Home::new(true);
    Config::edit(&home.dirs, |c| c.feed.zernio.accounts = Vec::new()).unwrap();
    let ran = home.pull(&fake());
    let e = ran.result.unwrap_err().to_string();
    assert!(e.contains("Zernio is not connected yet"), "{e}");
    assert_eq!(home.secrets.loads.get(), 0);
}

/// What a pull says of its new note when it does not hold the writer lock.
fn said_unlocked(home: &Home) -> String {
    let vault = brain_note::Vault::open(&home.dir.path().join("vault")).unwrap();
    let mut out = Vec::new();
    index_pulled(&home.dirs, Timestamp::UNIX_EPOCH, &vault, false, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn a_pull_says_who_indexes_its_note_by_whether_a_daemon_runs() {
    let home = Home::new(true);
    let said = said_unlocked(&home);
    assert!(said.contains("with no daemon running"), "{said}");
    let daemon = home.dirs.data.join(brain_index::files::DAEMON_LOCK);
    let _running = Lock::acquire(&daemon).unwrap();
    let said = said_unlocked(&home);
    assert!(
        said.contains("brain's daemon will index what was written"),
        "{said}"
    );
    // One whose start fails has no pass to index it in yet.
    let failing = home.dirs.data.join(brain_index::files::START_RETRY_LOCK);
    let _failing = Lock::acquire(&failing).unwrap();
    let said = said_unlocked(&home);
    assert!(said.contains("has not started yet"), "{said}");
    assert!(!said.contains("brain's daemon will index"), "{said}");
    assert!(!said.contains("`brain index`"), "{said}");
}
