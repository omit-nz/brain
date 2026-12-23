//! `brain memory trim`: nothing moves without a yes; with one, a followed project's long memory
//! index comes under what Claude Code loads, with a copy first, and all of it can be put back.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use brain_index::sessions::project_name;

use super::Home;

const PROJECT: &str = "-some-project";

/// A followed projects folder with one project whose index lists `n` feedback memories.
struct Claude {
    projects: tempfile::TempDir,
    index: String,
}

impl Claude {
    fn new(n: usize) -> Claude {
        Claude::named(n, PROJECT)
    }

    fn named(n: usize, project: &str) -> Claude {
        let projects = tempfile::tempdir().unwrap();
        let dir = projects.path().join(project).join("memory");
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
        h.person(&["memory", "follow", self.projects.path().to_str().unwrap()]);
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
    h.person(&["memory", "trim", "on"]);
    let moved = claude.read("_brain_feedback.md").unwrap();
    // A session writes the long index back.
    fs::write(claude.dir().join("MEMORY.md"), &claude.index).unwrap();
    h.person(&["memory", "run"]);
    assert_eq!(claude.read("MEMORY.md").unwrap(), claude.index);
    assert_eq!(claude.read("_brain_feedback.md").unwrap(), moved);
}

#[test]
fn an_index_still_long_after_a_move_is_said() {
    let mut claude = Claude::new(10);
    claude.hold(205);
    let h = claude.followed();
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains("10 moved"), "{said}");
    let long = format!("{PROJECT}: the index is still long");
    assert!(said.contains(&long), "{said}");
}

#[test]
fn undo_leaves_a_file_that_lost_brains_first_line_and_says_so() {
    let claude = Claude::new(200);
    let h = claude.followed();
    h.person(&["memory", "trim", "on"]);
    let moved = claude.read("_brain_feedback.md").unwrap();
    let edited = moved.replacen('#', "# My", 1);
    fs::write(claude.dir().join("_brain_feedback.md"), &edited).unwrap();
    let said = h.person(&["memory", "trim", "undo"]);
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
    h.person(&["memory", "trim", "on"]);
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
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains("moved"), "{said}");
    let index = claude.read("MEMORY.md").unwrap();
    assert_eq!(index.lines().count(), 135);
    assert!(index.contains("(_brain_feedback.md)"));
    let moved = claude.read("_brain_feedback.md").unwrap();
    assert!(moved.contains("(feedback_000.md)"));
    assert_eq!(copy(&h, 1).unwrap(), claude.index);

    let said = h.person(&["memory", "trim", "undo"]);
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
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains("left alone"), "{said}");
    assert!(!said.contains(&key), "{said}");
    assert_eq!(claude.read("MEMORY.md").unwrap(), index);
    assert!(!h.home.path().join("data/memory-trim").exists());
}

#[test]
fn a_left_out_project_is_never_trimmed() {
    let work = tempfile::tempdir().unwrap();
    let project = project_name(&work.path().canonicalize().unwrap());
    let claude = Claude::named(200, &project);
    let h = claude.followed();
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    h.person(&["memory", "trim", "on"]);
    let index = claude
        .projects
        .path()
        .join(&project)
        .join("memory/MEMORY.md");
    assert_eq!(fs::read_to_string(index).unwrap(), claude.index);
    assert!(
        !h.home
            .path()
            .join("data/memory-trim")
            .join(&project)
            .exists()
    );
}

#[test]
fn an_unreadable_skip_list_trims_nothing() {
    let claude = Claude::new(200);
    let h = claude.followed();
    fs::write(
        h.home.path().join("data/brain.db"),
        "not a database".repeat(300),
    )
    .unwrap();
    let out = h.brain().args(["memory", "trim", "on"]).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(claude.read("MEMORY.md").unwrap(), claude.index);
    assert!(!h.home.path().join("data/memory-trim").exists());
}

#[test]
fn on_and_undo_name_a_left_out_project_and_leave_it() {
    let work = tempfile::tempdir().unwrap();
    let project = project_name(&work.path().canonicalize().unwrap());
    let claude = Claude::named(200, &project);
    let index = claude
        .projects
        .path()
        .join(&project)
        .join("memory/MEMORY.md");
    let h = claude.followed();
    h.person(&["memory", "trim", "on"]);
    let moved = fs::read_to_string(&index).unwrap();
    assert_ne!(moved, claude.index);
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    let line = format!("memory trim: left alone: {project}: left out: ");
    for args in [["memory", "trim", "undo"], ["memory", "trim", "on"]] {
        let said = h.person(&args);
        assert!(said.contains(&line), "{said}");
        assert_eq!(fs::read_to_string(&index).unwrap(), moved);
    }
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
    h.person(&["memory", "trim", "on"]);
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
        h.person(&["memory", "trim", "off"]);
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
    fn a_long_index_tagged_no_ai_asks_nothing() {
        let claude = Claude::new(200);
        fs::write(
            claude.dir().join("MEMORY.md"),
            format!("{}#no-ai\n", claude.index),
        )
        .unwrap();
        let h = claude.followed();
        let d = daemon(&h, 0);
        d.wait_for_passes(1);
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
        h.person(&["memory", "trim", "on"]);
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

/// An index tagged `no-ai` is a source like any other: brain moves none of its lines into a file
/// that does not say it, and puts back what it moved before the tag was written.
#[test]
fn an_index_tagged_no_ai_moves_no_line_into_an_untagged_file() {
    let claude = Claude::new(200);
    let tagged = format!("{}#no-ai\n", claude.index);
    fs::write(claude.dir().join("MEMORY.md"), &tagged).unwrap();
    let h = claude.followed();
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains("left alone"), "{said}");
    assert_eq!(claude.read("MEMORY.md").unwrap(), tagged);
    assert_eq!(claude.read("_brain_feedback.md"), None);

    let claude = Claude::new(200);
    let h = claude.followed();
    h.person(&["memory", "trim", "on"]);
    assert!(claude.read("_brain_feedback.md").is_some());
    let index = claude.read("MEMORY.md").unwrap();
    fs::write(claude.dir().join("MEMORY.md"), format!("{index}#no-ai\n")).unwrap();
    h.person(&["memory", "trim", "on"]);
    assert_eq!(claude.read("_brain_feedback.md"), None);
    let back = claude.read("MEMORY.md").unwrap();
    assert!(
        back.contains("(feedback_000.md)") && back.contains("#no-ai"),
        "{back}"
    );
}

/// A tagged index short enough to need no trim is not talked about: there is nothing to leave.
#[test]
fn a_short_index_tagged_no_ai_is_passed_over_without_a_word() {
    let claude = Claude::new(10);
    fs::write(
        claude.dir().join("MEMORY.md"),
        format!("{}#no-ai\n", claude.index),
    )
    .unwrap();
    let h = claude.followed();
    let said = h.person(&["memory", "trim", "on"]);
    assert!(!said.contains("no-ai"), "{said}");
}

/// An index tagged and written whole again since its lines moved has nothing to put back: brain
/// says it took its files away, not that it put back 0 lines.
#[test]
fn a_tagged_index_with_no_line_to_put_back_is_not_told_of_any() {
    let claude = Claude::new(200);
    let h = claude.followed();
    h.person(&["memory", "trim", "on"]);
    assert!(claude.read("_brain_feedback.md").is_some());
    let whole = format!("{}#no-ai\n", claude.index);
    fs::write(claude.dir().join("MEMORY.md"), whole).unwrap();
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains("no line to put back"), "{said}");
    assert!(!said.contains(" 0 lines"), "{said}");
    assert_eq!(claude.read("_brain_feedback.md"), None);
}

/// Lines put back into an index tagged since they moved are told as put back, by `undo` and by a
/// pass, not as an index left alone.
#[test]
fn undo_of_a_tagged_index_says_what_it_put_back() {
    let moved = |said: &str| -> usize {
        let line = said.lines().find(|l| l.contains(" moved, ")).unwrap();
        line.trim_start_matches("memory trim: ")
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let tag = |claude: &Claude| {
        let index = claude.read("MEMORY.md").unwrap();
        fs::write(claude.dir().join("MEMORY.md"), format!("{index}#no-ai\n")).unwrap();
    };

    let claude = Claude::new(200);
    let h = claude.followed();
    let n = moved(&h.person(&["memory", "trim", "on"]));
    assert!(n > 0);
    tag(&claude);
    let said = h.person(&["memory", "trim", "undo"]);
    assert!(said.contains(&format!("{n} lines put back")), "{said}");
    assert!(!said.contains("left alone"), "{said}");
    assert_eq!(claude.read("_brain_feedback.md"), None);

    let claude = Claude::new(200);
    let h = claude.followed();
    let n = moved(&h.person(&["memory", "trim", "on"]));
    tag(&claude);
    let said = h.person(&["memory", "trim", "on"]);
    assert!(said.contains(&format!("put back {n} lines")), "{said}");
    assert!(!said.contains("left alone"), "{said}");
}
