//! What is remembered of the names seen. Every name here is made up.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use brain_names::{
    Gone, Record, SEEN_FILE, SOURCES_FILE, Source, Waiting, Wanted, accept, compare, hold,
    holds_all, load, release, remember,
};
use tempfile::TempDir;

struct Home {
    dir: TempDir,
    records: RefCell<Vec<Record>>,
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
            records: RefCell::default(),
        };
        fs::create_dir_all(home.config()).unwrap();
        fs::create_dir_all(home.data()).unwrap();
        home
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config")
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn list(&self, name: &str, text: &str) -> PathBuf {
        let at = self.dir.path().join(name);
        fs::write(&at, text).unwrap();
        at
    }

    fn toml(&self, text: &str) {
        fs::write(self.config().join(SOURCES_FILE), text).unwrap();
    }

    /// One `files` source for each list.
    fn sources_are(&self, lists: &[&Path]) {
        let text: String = lists
            .iter()
            .map(|l| format!("[[source]]\nfiles = '{}'\n", l.display()))
            .collect();
        self.toml(&text);
    }

    fn load_with(&self, lists: &[PathBuf]) -> Vec<Source> {
        let config = self.config();
        load(&Wanted {
            config: Some(&config),
            lists,
            rev: None,
            records: &|| Ok(self.records.borrow().clone()),
        })
        .unwrap()
    }

    fn load(&self) -> Vec<Source> {
        self.load_with(&[])
    }

    fn remember(&self) {
        remember(&self.data(), &self.load());
    }

    fn waiting(&self) -> Waiting {
        compare(&self.data(), &self.load()).unwrap()
    }

    fn gone(&self) -> Gone {
        match self.waiting() {
            Waiting::Gone(gone) => gone,
            other => panic!("{other:?}"),
        }
    }

    fn nothing_waits(&self) {
        let waiting = self.waiting();
        assert!(matches!(waiting, Waiting::Nothing), "{waiting:?}");
    }
}

#[test]
fn a_value_that_left_is_gone_and_a_new_one_is_not() {
    let h = Home::new();
    let list = h.list("a", "# a comment\nZorblat Widgets\n  Quill Vantor \n----\n");
    h.sources_are(&[&list]);
    h.nothing_waits();
    h.remember();
    h.nothing_waits();
    h.list("a", "Quill Vantor\nYsolde Fennimore\n");
    let gone = h.gone();
    assert_eq!((gone.count, gone.sources), (1, BTreeSet::from([1])));
}

#[test]
fn a_move_a_reorder_and_a_second_holder_ask_nothing() {
    let h = Home::new();
    let a = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    let b = h.list("b", "Ysolde Fennimore\nQuill Vantor\n");
    h.sources_are(&[&a, &b]);
    h.remember();
    h.sources_are(&[&b, &a]);
    h.nothing_waits();
    h.list("a", "Quill Vantor\n");
    h.list("b", "Ysolde Fennimore\nZorblat Widgets\n");
    h.nothing_waits();
}

#[test]
fn a_rewrite_in_another_case_is_gone() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "ZORBLAT WIDGETS\n");
    assert_eq!(h.gone().count, 1);
}

#[test]
fn except_the_legal_word_and_free_mail_ask_nothing() {
    let h = Home::new();
    h.records.borrow_mut().push(Record {
        name: "Zorblat Widgets Ltd".into(),
        domains: vec!["zorblat.example".into()],
        contacts: vec!["mo@vantor.example".into(), "021 555 0100".into()],
        projects: vec!["Bluefin".into()],
    });
    h.toml("[[source]]\nrecords = true\n");
    h.remember();
    h.toml("except = [\"Bluefin\"]\n[[source]]\nrecords = true\n");
    h.nothing_waits();
    // An ignored contact was never a value.
    h.records.borrow_mut()[0].contacts.pop();
    h.nothing_waits();
    h.records.borrow_mut()[0].projects.clear();
    assert_eq!(h.gone().count, 1);
}

#[test]
fn a_list_of_one_call_and_a_ref_are_not_remembered() {
    let h = Home::new();
    let a = h.list("a", "Zorblat Widgets\n");
    let extra = h.list("extra", "Quill Vantor\n");
    h.sources_are(&[&a]);
    remember(&h.data(), &h.load_with(&[extra]));
    h.nothing_waits();

    let repo = h.dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let commit = |text: &str| {
        fs::write(repo.join("names.txt"), text).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "c"]);
    };
    git(&["init", "-q", "-b", "main"]);
    commit("Ysolde Fennimore\n");
    git(&["branch", "other"]);
    git(&["checkout", "-q", "other"]);
    commit("Ysolde Fennimore\nOrrin Tallow\n");
    h.toml(&format!(
        "[[source]]\ngit = '{}'\nref = \"main\"\nfiles = \"names.txt\"\n",
        repo.display()
    ));
    let config = h.config();
    let other = git(&["rev-parse", "other"]);
    let at_other = load(&Wanted {
        config: Some(&config),
        lists: &[],
        rev: Some(other.trim()),
        records: &|| Err("x"),
    })
    .unwrap();
    fs::remove_file(h.data().join(SEEN_FILE)).unwrap();
    remember(&h.data(), &at_other);
    h.nothing_waits();
}

#[test]
fn a_damaged_file_is_said_and_accept_starts_again() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    for damaged in ["", "names-seen 1\n", "names-seen 1\nkey ab\n", "other\n"] {
        fs::write(h.data().join(SEEN_FILE), damaged).unwrap();
        let waiting = h.waiting();
        assert!(matches!(waiting, Waiting::Damaged(_)), "{damaged:?}");
        assert!(hold(&h.data(), &waiting).unwrap(), "{damaged:?}");
        assert!(!hold(&h.data(), &waiting).unwrap(), "{damaged:?}");
        release(&h.data()).unwrap();
        assert!(hold(&h.data(), &waiting).unwrap(), "{damaged:?}");
        // Remembering leaves it for the person.
        h.remember();
        assert!(matches!(h.waiting(), Waiting::Damaged(_)), "{damaged:?}");
        accept(&h.data(), &waiting, &h.load()).unwrap();
        h.nothing_waits();
        h.list("a", "Quill Vantor\n");
        assert_eq!(h.gone().count, 1, "{damaged:?}");
        h.list("a", "Zorblat Widgets\n");
    }
}

#[test]
fn a_file_cut_short_is_damaged() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    let whole = fs::read_to_string(h.data().join(SEEN_FILE)).unwrap();
    let lines: Vec<&str> = whole.split_inclusive('\n').collect();
    // One fingerprint gone, and every line after the key gone.
    let one_less: String = [&lines[..2], &lines[3..]].concat().concat();
    for cut in [one_less, lines[..2].concat()] {
        fs::write(h.data().join(SEEN_FILE), &cut).unwrap();
        let waiting = h.waiting();
        assert!(matches!(waiting, Waiting::Damaged(_)), "{cut:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_at_the_memory_is_an_error() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    h.remember();
    let memory = h.data().join(SEEN_FILE);
    let elsewhere = h.dir.path().join("elsewhere");
    fs::rename(&memory, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &memory).unwrap();
    assert!(compare(&h.data(), &h.load()).is_err(), "it leads to a file");
    fs::remove_file(elsewhere).unwrap();
    assert!(compare(&h.data(), &h.load()).is_err(), "it leads nowhere");
}

#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    fs::create_dir(h.data().join(SEEN_FILE)).unwrap();
    assert!(compare(&h.data(), &h.load()).is_err());
}

#[test]
fn a_source_that_cannot_be_used_is_never_compared() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    h.remember();
    fs::remove_file(list).unwrap();
    assert!(compare(&h.data(), &h.load()).is_err());
}

#[test]
fn held_is_the_same_set_alone() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\nYsolde Fennimore\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\nYsolde Fennimore\n");
    assert!(hold(&h.data(), &h.waiting()).unwrap());
    assert!(!hold(&h.data(), &h.waiting()).unwrap());
    // Remembering a new value keeps the refusal.
    h.list("a", "Quill Vantor\nYsolde Fennimore\nOrrin Tallow\n");
    h.remember();
    assert!(!hold(&h.data(), &h.waiting()).unwrap());
    h.list("a", "Ysolde Fennimore\nOrrin Tallow\n");
    assert!(hold(&h.data(), &h.waiting()).unwrap());
    release(&h.data()).unwrap();
    assert!(hold(&h.data(), &h.waiting()).unwrap());
}

#[test]
fn accept_removes_only_what_it_counted() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\nYsolde Fennimore\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\nYsolde Fennimore\n");
    let counted = h.waiting();
    h.list("a", "Ysolde Fennimore\n");
    accept(&h.data(), &counted, &h.load()).unwrap();
    assert_eq!(h.gone().count, 1);
}

#[test]
fn accept_remembers_the_names_there_are_now() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    // A rename, with no check between it and the yes.
    h.list("a", "Ysolde Fennimore\nQuill Vantor\n");
    let counted = h.waiting();
    accept(&h.data(), &counted, &h.load()).unwrap();
    h.list("a", "Quill Vantor\n");
    assert_eq!(h.gone().count, 1);
}

#[test]
fn a_set_said_yes_to_is_asked_about_when_it_goes_again() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    for _ in 0..2 {
        h.list("a", "Zorblat Widgets\nQuill Vantor\n");
        h.remember();
        h.list("a", "Quill Vantor\n");
        let waiting = h.waiting();
        assert!(hold(&h.data(), &waiting).unwrap());
        accept(&h.data(), &waiting, &h.load()).unwrap();
        h.nothing_waits();
    }
}

#[test]
fn a_yes_keeps_a_name_that_is_back() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\n");
    let counted = h.waiting();
    h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    accept(&h.data(), &counted, &h.load()).unwrap();
    h.list("a", "Quill Vantor\n");
    assert_eq!(h.gone().count, 1);
}

#[test]
fn a_no_is_dropped_once_every_name_is_back() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    for _ in 0..2 {
        h.list("a", "Quill Vantor\n");
        assert!(hold(&h.data(), &h.waiting()).unwrap());
        h.list("a", "Zorblat Widgets\nQuill Vantor\n");
        h.remember();
    }
    // A damaged file, refused, then put back as it was.
    let memory = h.data().join(SEEN_FILE);
    let whole = fs::read(&memory).unwrap();
    for _ in 0..2 {
        fs::write(&memory, "").unwrap();
        assert!(hold(&h.data(), &h.waiting()).unwrap());
        fs::write(&memory, &whole).unwrap();
        h.remember();
    }
}

#[test]
fn holds_all_is_every_value() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    let all = || holds_all(&h.data(), &h.load()).unwrap();
    assert!(!all(), "nothing remembered yet");
    h.remember();
    assert!(all());
    h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    assert!(!all(), "one of two");
}

#[test]
fn a_second_writer_keeps_both_sets_and_one_key() {
    let h = Home::new();
    let a = h.list("a", "Zorblat Widgets\n");
    let b = h.list("b", "Quill Vantor\n");
    h.sources_are(&[&a]);
    h.remember();
    let key = |h: &Home| {
        let text = fs::read_to_string(h.data().join(SEEN_FILE)).unwrap();
        text.lines().nth(1).unwrap().to_string()
    };
    let first = key(&h);
    h.sources_are(&[&a, &b]);
    h.remember();
    assert_eq!(key(&h), first);
    for left in [&a, &b] {
        h.sources_are(&[left]);
        assert_eq!(h.gone().count, 1);
    }
}

#[test]
fn the_memory_is_owner_only() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    h.remember();
    let held = fs::metadata(h.data().join(SEEN_FILE)).unwrap();
    assert!(held.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(held.permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn no_file_the_guard_writes_holds_a_name() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\n");
    assert!(hold(&h.data(), &h.waiting()).unwrap());
    for file in fs::read_dir(h.data()).unwrap() {
        let path = file.unwrap().path();
        let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).to_lowercase();
        for name in ["zorblat", "widgets", "quill", "vantor"] {
            assert!(!text.contains(name), "{}", path.display());
        }
    }
}

/// The whole name is excepted and each of its lines is too: it gave an entry, so it was seen.
#[test]
fn a_value_excepted_line_by_line_is_still_seen() {
    let h = Home::new();
    h.records.borrow_mut().push(Record {
        name: "Zorblat Widgets".into(),
        projects: vec!["Bluefin\nTern".into()],
        ..Record::default()
    });
    h.toml("[[source]]\nrecords = true\n");
    h.remember();
    h.toml("except = [\"Bluefin\", \"Tern\"]\n[[source]]\nrecords = true\n");
    h.nothing_waits();
}

/// A contact is free text, and only its addresses and its name are what was listed.
#[test]
fn a_contact_that_changes_around_its_names_asks_nothing() {
    let h = Home::new();
    let contacts = |written: &str| {
        *h.records.borrow_mut() = vec![Record {
            name: "Zorblat Widgets".into(),
            contacts: vec![written.into()],
            ..Record::default()
        }];
    };
    h.toml("[[source]]\nrecords = true\n");
    contacts("quill@vantor.example mo@ysolde.example");
    h.remember();
    contacts("mo@ysolde.example, 021 555 0100, quill@vantor.example");
    h.nothing_waits();
    contacts("quill@other.example mo@ysolde.example");
    assert_eq!(h.gone().count, 1);
    contacts("Quill Vantor <quill@vantor.example>");
    fs::remove_file(h.data().join(SEEN_FILE)).unwrap();
    h.remember();
    contacts("Quill Vantor <quill@vantor.example> 021 555 0100");
    // The name is read only from the one form, so it is gone and the address is not.
    assert_eq!(h.gone().count, 1);
    contacts("Quill Vantor <quill@vantor.example>");
    h.nothing_waits();
    contacts("Quill Vantor <quill@other.example>");
    assert_eq!(h.gone().count, 1);
}

#[test]
fn a_list_put_back_as_it_was_is_clean() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Zorblat Wigdets\nQuill Vantor\n");
    h.remember();
    assert_eq!(h.gone().count, 1);
    h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.nothing_waits();
}

#[test]
fn a_check_with_nothing_to_write_takes_no_lock() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    h.remember();
    let lock = h.data().join("names-seen.lock");
    fs::remove_file(&lock).unwrap();
    h.remember();
    assert!(!lock.exists());
}

#[test]
fn what_changed_under_a_question_is_not_held() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\n");
    let asked = h.waiting();
    fs::remove_file(h.data().join(SEEN_FILE)).unwrap();
    h.remember();
    assert!(!hold(&h.data(), &asked).unwrap(), "a new key");

    fs::write(h.data().join(SEEN_FILE), "other").unwrap();
    let asked = h.waiting();
    fs::write(h.data().join(SEEN_FILE), "another").unwrap();
    assert!(!hold(&h.data(), &asked).unwrap(), "other bytes");
}

#[test]
fn a_memory_of_nothing_is_not_made_and_a_left_no_is_removed() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    remember(&h.data(), &[]);
    assert!(!h.data().join(SEEN_FILE).exists());
    assert!(!hold(&h.data(), &Waiting::Nothing).unwrap());
    assert_eq!(fs::read_dir(h.data()).unwrap().count(), 0);

    h.sources_are(&[&list]);
    fs::write(h.data().join("names-seen.held"), "left").unwrap();
    h.remember();
    assert!(!h.data().join("names-seen.held").exists());
}

#[cfg(unix)]
#[test]
fn a_link_where_the_no_is_kept_keeps_nothing() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\n");
    h.sources_are(&[&list]);
    fs::write(h.data().join(SEEN_FILE), "other").unwrap();
    let asked = h.waiting();
    assert!(hold(&h.data(), &asked).unwrap());
    let elsewhere = h.dir.path().join("elsewhere");
    fs::rename(h.data().join("names-seen.held"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, h.data().join("names-seen.held")).unwrap();
    assert!(hold(&h.data(), &asked).is_err(), "the link was read");
}

#[test]
fn a_yes_learns_nothing_while_another_name_is_gone() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\n");
    let asked = h.waiting();
    h.list("a", "Quil Vantor\n");
    accept(&h.data(), &asked, &h.load()).unwrap();
    h.list("a", "Quill Vantor\n");
    h.nothing_waits();
}

#[test]
fn a_yes_to_an_older_memory_changes_nothing_in_a_new_one() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets\nQuill Vantor\n");
    h.sources_are(&[&list]);
    h.remember();
    h.list("a", "Quill Vantor\n");
    let asked = h.waiting();
    fs::remove_file(h.data().join(SEEN_FILE)).unwrap();
    h.remember();
    h.list("a", "Ysolde Fennimore\n");
    let new = h.waiting();
    assert!(hold(&h.data(), &new).unwrap());
    accept(&h.data(), &asked, &h.load()).unwrap();
    assert!(!hold(&h.data(), &new).unwrap(), "the no is still kept");
}

#[test]
fn a_value_that_gave_more_is_asked_about_when_only_its_text_stays() {
    let h = Home::new();
    let list = h.list("a", "Zorblat Widgets Ltd\nvera@zorblatworks.example\n");
    let records = "[[source]]\nrecords = true\n";
    let listed = format!("[[source]]\nfiles = '{}'\n", list.display());
    let client = Record {
        name: "Zorblat Widgets Ltd".into(),
        contacts: vec!["vera@zorblatworks.example".into()],
        ..Record::default()
    };
    h.toml(&listed);
    h.remember();
    h.records.borrow_mut().push(client);
    h.toml(records);
    h.nothing_waits();
    h.toml(&format!("{records}{listed}"));
    h.remember();
    h.records.borrow_mut()[0] = Record {
        name: "Quill Vantor".into(),
        ..Record::default()
    };
    // The name and the address each gave one entry more, and both texts are still listed.
    assert_eq!(h.gone().count, 2);
    h.toml(records);
    assert_eq!(h.gone().count, 2, "a value and its mark are one name");
}
