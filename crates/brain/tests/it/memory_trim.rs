//! `brain memory trim`: nothing moves without a yes; with one, a followed project's long memory
//! index comes under what Claude Code loads, with a copy first, and all of it can be put back.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use super::Home;

const PROJECT: &str = "-some-project";

/// A followed projects folder with one project whose index lists `n` feedback memories.
struct Claude {
    projects: tempfile::TempDir,
    index: String,
}

impl Claude {
    fn new(n: usize) -> Claude {
        let projects = tempfile::tempdir().unwrap();
        let dir = projects.path().join(PROJECT).join("memory");
        fs::create_dir_all(&dir).unwrap();
        let mut index = String::new();
        for i in 0..n {
            let name = format!("feedback_{i:03}");
            let memory = format!(
                "---\nname: {name}\nmetadata:\n  type: feedback\n  modified: 2026-{:02}-{:02}T10:00:00Z\n---\nrule {i}\n",
                1 + i / 28,
                1 + i % 28
            );
            fs::write(dir.join(format!("{name}.md")), memory).unwrap();
            index.push_str(&format!("- [{name}]({name}.md): rule {i}\n"));
        }
        fs::write(dir.join("MEMORY.md"), &index).unwrap();
        Claude { projects, index }
    }

    fn dir(&self) -> PathBuf {
        self.projects.path().join(PROJECT).join("memory")
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir().join(name)).ok()
    }

    /// Adds `n` entries to the index that may not move.
    fn hold(&mut self, n: usize) {
        for i in 0..n {
            let name = format!("user_{i:03}");
            let memory = "---\nmetadata:\n  type: user\n---\nwho\n";
            fs::write(self.dir().join(format!("{name}.md")), memory).unwrap();
            self.index
                .push_str(&format!("- [{name}]({name}.md): who {i}\n"));
        }
        fs::write(self.dir().join("MEMORY.md"), &self.index).unwrap();
    }

    fn followed(&self) -> Home {
        let h = Home::new();
        h.init();
        h.run(&["memory", "follow", self.projects.path().to_str().unwrap()]);
        h
    }
}

fn counted(text: &str) -> BTreeMap<&str, usize> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        *out.entry(line).or_default() += 1;
    }
    out
}

fn copy(h: &Home, n: u32) -> Option<String> {
    let file = format!("data/memory-trim/{PROJECT}/MEMORY.md.{n:06}");
    fs::read_to_string(h.home.path().join(file)).ok()
}

#[test]
fn memory_run_moves_nothing_even_after_a_yes() {
    let claude = Claude::new(200);
    let h = claude.followed();
    h.run(&["memory", "trim", "on"]);
    let moved = claude.read("_brain_feedback.md").unwrap();
    // A session writes the long index back.
    fs::write(claude.dir().join("MEMORY.md"), &claude.index).unwrap();
    h.run(&["memory", "run"]);
    assert_eq!(claude.read("MEMORY.md").unwrap(), claude.index);
    assert_eq!(claude.read("_brain_feedback.md").unwrap(), moved);
}

#[test]
fn an_index_still_long_after_a_move_is_said() {
    let mut claude = Claude::new(10);
    claude.hold(205);
    let h = claude.followed();
    let said = h.run(&["memory", "trim", "on"]);
    assert!(said.contains("10 moved"), "{said}");
    let long = format!("{PROJECT}: the index is still long");
    assert!(said.contains(&long), "{said}");
}

#[test]
fn undo_leaves_a_file_that_lost_brains_first_line_and_says_so() {
    let claude = Claude::new(200);
    let h = claude.followed();
    h.run(&["memory", "trim", "on"]);
    let moved = claude.read("_brain_feedback.md").unwrap();
    let edited = moved.replacen('#', "# My", 1);
    fs::write(claude.dir().join("_brain_feedback.md"), &edited).unwrap();
    let said = h.run(&["memory", "trim", "undo"]);
    assert!(
        said.contains("left alone") && said.contains("_brain_feedback.md"),
        "{said}"
    );
    assert_eq!(claude.read("_brain_feedback.md").unwrap(), edited);
    let index = claude.read("MEMORY.md").unwrap();
    assert!(index.contains("(_brain_feedback.md)"), "{index}");
}

#[cfg(unix)]
#[test]
fn a_linked_memory_keeps_its_line() {
    let claude = Claude::new(200);
    // The oldest, so the first that would go.
    let memory = claude.dir().join("feedback_000.md");
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("feedback_000.md");
    fs::rename(&memory, &target).unwrap();
    std::os::unix::fs::symlink(&target, &memory).unwrap();
    let h = claude.followed();
    h.run(&["memory", "trim", "on"]);
    let index = claude.read("MEMORY.md").unwrap();
    assert!(index.contains("(feedback_000.md)"), "{index}");
    let moved = claude.read("_brain_feedback.md").unwrap();
    assert!(moved.contains("(feedback_001.md)"), "{moved}");
}

#[cfg(not(target_os = "macos"))]
mod windowless {
    use std::time::Duration;

    use super::*;
    use crate::daemon::Daemon;

    #[test]
    fn where_no_window_opens_the_daemon_tries_none_and_says_nothing() {
        let claude = Claude::new(200);
        let h = claude.followed();
        let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
        d.wait_for_passes(1);
        // Several looks, for what must not happen in them.
        std::thread::sleep(Duration::from_secs(2));
        assert!(!d.stderr().contains("memory trim"), "{}", d.stderr());
        assert!(!h.home.path().join("data/memory-trim.json").exists());
    }
}

#[test]
fn on_trims_with_a_copy_first_and_undo_puts_every_line_back() {
    let claude = Claude::new(200);
    let h = claude.followed();
    let said = h.run(&["memory", "trim", "on"]);
    assert!(said.contains("moved"), "{said}");
    let index = claude.read("MEMORY.md").unwrap();
    assert_eq!(index.lines().count(), 135);
    assert!(index.contains("(_brain_feedback.md)"));
    let moved = claude.read("_brain_feedback.md").unwrap();
    assert!(moved.contains("(feedback_000.md)"));
    assert_eq!(copy(&h, 1).unwrap(), claude.index);

    let said = h.run(&["memory", "trim", "undo"]);
    assert!(said.contains("put back"), "{said}");
    assert_eq!(
        counted(&claude.read("MEMORY.md").unwrap()),
        counted(&claude.index)
    );
    assert_eq!(claude.read("_brain_feedback.md"), None);
    assert_eq!(copy(&h, 2).unwrap(), index);
}

#[test]
fn an_index_that_holds_a_key_is_left_alone_and_never_copied() {
    let claude = Claude::new(200);
    let key = format!("ghp_{}", "a1B2".repeat(9));
    let index = format!("{}token: {key}\n", claude.index);
    fs::write(claude.dir().join("MEMORY.md"), &index).unwrap();
    let h = claude.followed();
    let said = h.run(&["memory", "trim", "on"]);
    assert!(said.contains("left alone"), "{said}");
    assert!(!said.contains(&key), "{said}");
    assert_eq!(claude.read("MEMORY.md").unwrap(), index);
    assert!(!h.home.path().join("data/memory-trim").exists());
}

#[cfg(unix)]
#[test]
fn a_linked_memory_folder_is_not_touched() {
    let claude = Claude::new(200);
    let h = claude.followed();
    let link = claude.projects.path().join("-linked");
    fs::create_dir_all(&link).unwrap();
    let other = Claude::new(200);
    std::os::unix::fs::symlink(other.dir(), link.join("memory")).unwrap();
    h.run(&["memory", "trim", "on"]);
    assert_eq!(other.read("MEMORY.md").unwrap(), other.index);
}

#[cfg(unix)]
mod window {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use super::*;
    use crate::daemon::{Daemon, until};

    /// A stand-in for the window that notes each time it opens and answers `code`.
    fn stub(h: &Home, code: u8) -> String {
        let path = h.home.path().join("window");
        let shown = h.home.path().join("shown");
        let script = format!(
            "#!/bin/sh\necho \"$3\" >> '{}'\nexit {code}\n",
            shown.display()
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_string()
    }

    fn opened(h: &Home) -> usize {
        fs::read_to_string(h.home.path().join("shown")).map_or(0, |s| s.lines().count())
    }

    fn daemon(h: &Home, code: u8) -> Daemon {
        let stub = stub(h, code);
        Daemon::start_with(
            h,
            &[
                ("BRAIN_TEST_DIALOG", &stub),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
            ],
        )
    }

    /// Several looks of a daemon, for what must not happen in them.
    fn a_while() {
        std::thread::sleep(Duration::from_secs(2));
    }

    #[test]
    fn a_yes_in_the_window_trims() {
        let claude = Claude::new(200);
        let h = claude.followed();
        let d = daemon(&h, 0);
        until(
            "the index trimmed",
            || claude.read("MEMORY.md").unwrap().lines().count() <= 135,
            || d.stderr(),
        );
        assert_eq!(opened(&h), 1);
        assert_eq!(copy(&h, 1).unwrap(), claude.index);
    }

    #[test]
    fn a_source_window_and_the_trim_question_take_turns() {
        use crate::clients::window::{shown, stub};
        let claude = Claude::new(200);
        let h = claude.followed();
        crate::feeds::leave_source_request(&h);
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_DIALOG", &stub(&h, 1, 2)),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
            ],
        );
        until("both windows shown", || shown(&h).len() == 2, || d.stderr());
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn the_trim_question_waits_for_a_source_window() {
        use crate::clients::window::{held, shown};
        let claude = Claude::new(200);
        let h = claude.followed();
        // Held, the trimmer asks nothing until the source window is open.
        let trimming =
            brain_platform::fs::Lock::acquire(&h.home.path().join("data/memory-trim.lock"))
                .unwrap();
        crate::feeds::ticking(&h);
        crate::feeds::leave_source_request(&h);
        let (stub, release) = held(&h, 1);
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_DIALOG", &stub),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
                ("BRAIN_TEST_MINUTE_MS", "20"),
            ],
        );
        until("the source window", || shown(&h).len() == 1, || d.stderr());
        assert!(shown(&h)[0].starts_with("Let brain run the source"));
        drop(trimming);
        crate::feeds::turns(&d, 5);
        assert_eq!(shown(&h).len(), 1, "the trim question opened beside it");
        fs::write(&release, "").unwrap();
        until("the trim question", || shown(&h).len() == 2, || d.stderr());
        fs::write(&release, "").unwrap();
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    /// Left before the daemon starts, the share request is passed over for the trim question its
    /// first turn opens, after the look that found the request.
    #[test]
    fn a_share_request_found_before_the_trim_question_waits_for_it() {
        use crate::clients::window::{shown, stub};
        let claude = Claude::new(200);
        let h = claude.followed();
        crate::share::leave_whole(&h);
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_DIALOG", &stub(&h, 1, 2)),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
            ],
        );
        until("both windows shown", || shown(&h).len() == 2, || d.stderr());
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn a_share_window_waits_for_the_trim_question() {
        use crate::clients::window::{held, shown};
        let claude = Claude::new(200);
        let h = claude.followed();
        crate::feeds::ticking(&h);
        let (stub, release) = held(&h, 1);
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_DIALOG", &stub),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
                ("BRAIN_TEST_MINUTE_MS", "20"),
            ],
        );
        until("the trim question", || shown(&h).len() == 1, || d.stderr());
        crate::share::leave_whole(&h);
        crate::feeds::turns(&d, 5);
        assert_eq!(shown(&h).len(), 1, "the share window opened beside it");
        fs::write(&release, "").unwrap();
        until("the share window", || shown(&h).len() == 2, || d.stderr());
        fs::write(&release, "").unwrap();
        assert!(
            !h.home.path().join("overlap").exists(),
            "two windows were open at once"
        );
    }

    #[test]
    fn a_no_is_not_asked_again_by_the_next_daemon() {
        let claude = Claude::new(200);
        let h = claude.followed();
        let first = daemon(&h, 1);
        until("the window", || opened(&h) == 1, || first.stderr());
        a_while();
        drop(first);
        let _second = daemon(&h, 0);
        a_while();
        assert_eq!(opened(&h), 1);
        assert_eq!(claude.read("MEMORY.md").unwrap(), claude.index);
    }

    #[test]
    fn a_window_that_fails_waits_for_the_next_daemon() {
        let claude = Claude::new(200);
        let h = claude.followed();
        let first = daemon(&h, 2);
        until(
            "the failure said",
            || first.stderr().contains("did not open"),
            || first.stderr(),
        );
        a_while();
        assert_eq!(opened(&h), 1);
        drop(first);
        let second = daemon(&h, 2);
        until("the window again", || opened(&h) == 2, || second.stderr());
    }

    #[test]
    fn a_typed_off_is_never_asked() {
        let claude = Claude::new(200);
        let h = claude.followed();
        h.run(&["memory", "trim", "off"]);
        let _d = daemon(&h, 0);
        a_while();
        assert_eq!(opened(&h), 0);
        assert_eq!(claude.read("MEMORY.md").unwrap(), claude.index);
    }

    #[test]
    fn a_short_index_asks_nothing() {
        let claude = Claude::new(100);
        let h = claude.followed();
        let _d = daemon(&h, 0);
        a_while();
        assert_eq!(opened(&h), 0);
    }

    #[test]
    fn a_long_index_a_yes_would_not_change_asks_nothing() {
        let mut claude = Claude::new(10);
        claude.hold(160);
        let h = claude.followed();
        let d = daemon(&h, 0);
        d.wait_for_passes(1);
        a_while();
        assert_eq!(opened(&h), 0);
    }

    #[test]
    fn a_pass_that_would_only_tidy_brains_file_asks_nothing() {
        let claude = Claude::new(10);
        let stale = "# Feedback lines brain moved out of MEMORY.md (brain made this file)\n\
            - [gone](gone.md): was here\n";
        fs::write(claude.dir().join("_brain_feedback.md"), stale).unwrap();
        let h = claude.followed();
        let d = daemon(&h, 0);
        d.wait_for_passes(1);
        a_while();
        assert_eq!(opened(&h), 0);
        assert_eq!(claude.read("_brain_feedback.md").unwrap(), stale);
    }

    #[test]
    fn an_answer_that_cannot_be_read_moves_nothing() {
        let claude = Claude::new(200);
        let h = claude.followed();
        h.run(&["memory", "trim", "on"]);
        let trimmed = claude.read("MEMORY.md").unwrap();
        let long = format!("{trimmed}{}", claude.index);
        fs::write(claude.dir().join("MEMORY.md"), &long).unwrap();
        fs::write(h.home.path().join("data/memory-trim.json"), "not json").unwrap();
        let d = daemon(&h, 0);
        until(
            "the refusal said",
            || d.stderr().contains("memory-trim.json"),
            || d.stderr(),
        );
        assert_eq!(claude.read("MEMORY.md").unwrap(), long);
        assert_eq!(opened(&h), 0);
    }
}
