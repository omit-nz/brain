//! brain's own record of the notes: made, or upgraded from an older release, by a writer.

use std::fs;
use std::path::Path;

use brain_index::files;
use rusqlite::Connection;

use crate::Home;
use crate::daemon::{Daemon, until};

const ID: &str = "0195f2e0-0000-7000-8000-0000000000c1";

/// A home as a release before the store left it: notes, and an `index.db` that holds their ids.
fn old_home() -> Home {
    let h = Home::new();
    h.init();
    h.put("plan.md", &format!("---\nid: {ID}\n---\nthe quince plan\n"));
    let data = h.home.path().join("data");
    for name in [files::STORE, files::MADE, files::INDEX] {
        fs::remove_file(data.join(name)).unwrap();
    }
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../brain-index/tests/fixtures/index-0.6.0");
    let c = Connection::open(data.join(files::OLD_INDEX)).unwrap();
    for sql in ["0001_notes.sql", "0002_dates.sql"] {
        c.execute_batch(&fs::read_to_string(fixtures.join(sql)).unwrap())
            .unwrap();
    }
    c.execute(
        "INSERT INTO notes(note_uuid, path, hash, size, mtime_ns, title, tags, kind, place,
                           disclosure)
         VALUES (?1, 'plan.md', x'00', 0, 0, 'plan', '', 'knowledge', 'kept', 'shared')",
        [ID],
    )
    .unwrap();
    h
}

fn record_ids(h: &Home) -> Vec<String> {
    let c = Connection::open(h.home.path().join("data").join(files::STORE)).unwrap();
    let mut st = c.prepare("SELECT id FROM notes").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn the_daemon_upgrades_before_its_first_pass() {
    let h = old_home();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    let data = h.home.path().join("data");
    until(
        "the old index removed",
        || !data.join(files::OLD_INDEX).exists(),
        || d.stderr(),
    );
    assert!(data.join(files::STORE).is_file());
    assert!(
        d.stderr().contains("brain upgraded its record"),
        "{}",
        d.stderr()
    );
    assert_eq!(record_ids(&h), [ID]);
}

/// Each command that takes `writer.lock` upgrades an old home before it writes the index.
#[test]
fn every_writer_upgrades_an_old_home() {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("a.md"), "egret nests\n").unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory/one.md");
    fs::create_dir_all(memory.parent().unwrap()).unwrap();
    fs::write(
        &memory,
        "---\nname: one\ndescription: egret\ntype: project\n---\n",
    )
    .unwrap();
    type Args<'a> = &'a dyn Fn(&Home) -> Vec<String>;
    let writers: [Args; 5] = [
        &|_| vec!["index".into()],
        &|h| {
            let vault = h.vault.path().to_string_lossy().into_owned();
            vec![
                "init".into(),
                "--me".into(),
                "robin".into(),
                "--vault".into(),
                vault,
            ]
        },
        &|_| {
            let projects = projects.path().to_string_lossy().into_owned();
            vec!["memory".into(), "follow".into(), projects]
        },
        &|_| {
            let from = source.path().to_string_lossy().into_owned();
            ["import", "learning-loop", "--from", &from, "--no-ll-config"]
                .map(String::from)
                .to_vec()
        },
        &|_| {
            [
                "import",
                "clear-review-dates",
                "--imported-on",
                "2026-01-01",
                "--apply",
            ]
            .map(String::from)
            .to_vec()
        },
    ];
    for args in writers {
        let h = old_home();
        let args = args(&h);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        h.run(&args);
        assert!(record_ids(&h).contains(&ID.to_string()), "{args:?}");
        assert!(
            !h.home.path().join("data").join(files::OLD_INDEX).exists(),
            "{args:?}"
        );
    }
}

#[test]
fn a_setup_over_an_old_index_upgrades_it() {
    let h = old_home();
    let out = h
        .command()
        .env("GIT_CONFIG_GLOBAL", {
            let path = h.user.path().join(".gitconfig");
            fs::write(&path, "[user]\nname = Test Person\n").unwrap();
            path
        })
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["setup", "--auto"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(record_ids(&h), [ID], "no id lost to an empty store");
}
