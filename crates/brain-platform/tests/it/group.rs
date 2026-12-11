//! Process groups started, waited on and stopped, and the file helpers an owner run's copy needs.

#[cfg(not(unix))]
#[test]
fn process_groups_are_unsupported_here() {
    use std::io::ErrorKind;
    use std::process::Command;
    let err = brain_platform::group::Group::start(Command::new("cmd")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    let err = brain_platform::group::detach(&mut Command::new("cmd")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
}

#[test]
fn tree_tells_a_folder_from_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(b.join("x")).unwrap();
    std::fs::write(a.join("x"), "").unwrap();
    let tree = brain_platform::fs::tree;
    assert_ne!(tree(&a).unwrap(), tree(&b).unwrap());
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io::{BufRead, BufReader, ErrorKind, Read};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use brain_platform::fs::{copy_tree, create_private, tree};
    use brain_platform::group::{Ended, Group, detach, resolve, start_time, stop_group};

    const GRACE: Duration = Duration::from_millis(300);

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    fn alive(pid: i32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    /// Whether `pid` is gone within a second.
    fn gone_soon(pid: i32) -> bool {
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            if !alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// The group, and the pid its script printed on its first line.
    fn started(script: &str) -> (Group, BufReader<std::io::PipeReader>, i32) {
        let mut g = Group::start(sh(script)).unwrap();
        let mut out = BufReader::new(g.output().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let pid = line.trim().parse().unwrap();
        (g, out, pid)
    }

    fn never() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn a_group_that_ignores_term_is_killed_after_the_grace() {
        let (mut g, _out, child) = started(r#"trap "" TERM; sleep 60 & echo $!; wait"#);
        let until = Instant::now() + Duration::from_millis(200);
        assert!(matches!(g.wait(until, &never()).unwrap(), Ended::TimedOut));
        let stopping = Instant::now();
        g.stop(GRACE).unwrap();
        assert!(
            stopping.elapsed() < Duration::from_secs(2),
            "nothing killed the group"
        );
        assert!(gone_soon(g.id()), "the leader is left");
        assert!(gone_soon(child), "the child is left");
    }

    #[test]
    fn stop_ends_a_child_left_by_a_leader_that_exited() {
        let (mut g, mut out, child) = started("sleep 60 & echo $!; exit 0");
        let until = Instant::now() + Duration::from_secs(10);
        assert!(matches!(
            g.wait(until, &never()).unwrap(),
            Ended::Exited(Some(0))
        ));
        g.stop(GRACE).unwrap();
        assert!(gone_soon(child), "the child is left");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(out.read_to_end(&mut Vec::new()).is_ok()));
        let ended = rx.recv_timeout(Duration::from_secs(1));
        assert_eq!(ended, Ok(true), "the output never reached its end");
    }

    #[test]
    fn stop_after_a_leader_exits_alone_returns_ok() {
        let mut g = Group::start(sh("exit 0")).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        assert!(matches!(
            g.wait(until, &never()).unwrap(),
            Ended::Exited(Some(0))
        ));
        g.stop(GRACE).unwrap();
    }

    #[test]
    fn stop_reaps_a_leader_that_exited_unwaited() {
        let (mut g, _out, _) = started("echo $$; exit 0");
        std::thread::sleep(Duration::from_millis(200));
        g.stop(GRACE).unwrap();
        assert!(gone_soon(g.id()), "the leader is left unreaped");
    }

    #[test]
    fn a_group_ending_on_term_gets_its_grace() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("said");
        let script = format!(
            "trap 'echo bye > \"{}\"; exit 0' TERM; echo $$; while :; do sleep 0.05; done",
            file.display()
        );
        let (mut g, _out, _) = started(&script);
        let started = Instant::now();
        g.stop(Duration::from_secs(5)).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "stop waited out the grace"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "bye\n");
    }

    #[test]
    fn on_term_sets_the_flag() {
        use signal_hook::consts::{SIGINT, SIGTERM};
        for signal in [SIGTERM, SIGINT] {
            let flag = Arc::new(AtomicBool::new(false));
            brain_platform::group::on_term(flag.clone()).unwrap();
            signal_hook::low_level::raise(signal).unwrap();
            assert!(flag.load(Ordering::SeqCst), "signal {signal} set no flag");
        }
    }

    #[test]
    fn a_stop_flag_stops_the_group() {
        let mut g = Group::start(sh("sleep 60")).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let set = flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            set.store(true, Ordering::SeqCst);
        });
        let until = Instant::now() + Duration::from_secs(10);
        assert!(matches!(g.wait(until, &flag).unwrap(), Ended::Stopped));
        g.stop(GRACE).unwrap();
        assert!(gone_soon(g.id()));
    }

    /// The lines of `file` once it holds `n`.
    fn lines_once(file: &Path, n: usize) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let lines: Vec<String> = fs::read_to_string(file)
                .unwrap_or_default()
                .lines()
                .map(|l| l.trim().to_string())
                .collect();
            if lines.len() >= n {
                return lines;
            }
            assert!(Instant::now() < end, "{file:?} never held {n} lines");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_detached_child_leads_its_own_group() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ids");
        let script = format!(
            "ps -o pgid= -p $$ > '{0}'; echo $$ >> '{0}'",
            file.display()
        );
        detach(&mut sh(&script)).unwrap();
        let lines = lines_once(&file, 2);
        assert_eq!(lines[0], lines[1]);
    }

    #[test]
    fn stop_group_stops_a_group_by_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("id");
        detach(&mut sh(&format!(
            "echo $$ > '{}'; exec sleep 60",
            file.display()
        )))
        .unwrap();
        let pid: i32 = lines_once(&file, 1)[0].parse().unwrap();
        let first = start_time(pid).unwrap();
        assert!(first.is_some());
        assert_eq!(start_time(pid).unwrap(), first);
        // A locale that names days in French on this computer, set by a run, changes nothing.
        unsafe { std::env::set_var("LC_ALL", "fr_FR.UTF-8") };
        assert_eq!(start_time(pid).unwrap(), first);
        // Nor does a laptop's time zone moving between two runs.
        unsafe { std::env::set_var("TZ", "Pacific/Auckland") };
        let here = start_time(pid).unwrap();
        unsafe { std::env::set_var("TZ", "America/New_York") };
        assert_eq!(start_time(pid).unwrap(), here);
        stop_group(pid, GRACE).unwrap();
        assert!(gone_soon(pid));
        assert_eq!(start_time(pid).unwrap(), None);
    }

    #[test]
    fn stop_group_takes_a_group_whose_leader_is_unreaped() {
        use std::os::unix::process::CommandExt;
        let mut child = sh("exit 0").process_group(0).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        stop_group(child.id() as i32, GRACE).unwrap();
        child.wait().unwrap();
    }

    /// Only ids that signal nothing when unguarded: 0 names no group and -5 one system process
    /// this user may not signal. An id of 1, every process the user owns, is held by the same
    /// comparison and never run here.
    #[test]
    fn stop_group_refuses_a_group_id_below_two() {
        for pgid in [0, -5] {
            let err = stop_group(pgid, Duration::ZERO).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{pgid}");
        }
    }

    #[test]
    fn tree_reads_a_missing_folder_and_never_follows_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        assert_eq!(tree(&a).unwrap(), None);
        fs::create_dir(&b).unwrap();
        fs::write(b.join("x"), "x").unwrap();
        let held = tree(&b).unwrap();
        symlink(&b, &a).unwrap();
        assert_ne!(tree(&a).unwrap(), held);
        fs::remove_file(&a).unwrap();
        fs::create_dir(&a).unwrap();
        fs::write(a.join("x"), "x").unwrap();
        assert_eq!(tree(&a).unwrap(), held);
        fs::set_permissions(a.join("x"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_ne!(tree(&a).unwrap(), held);
    }

    #[test]
    fn copy_tree_of_a_file_or_a_dangling_link_makes_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("to");
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(copy_tree(&file, &to).is_err());
        assert!(!to.exists());
        let dangling = dir.path().join("dangling");
        symlink(dir.path().join("nowhere"), &dangling).unwrap();
        copy_tree(&dangling, &to).unwrap();
        assert!(!to.exists());
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn set_mode(p: &Path, m: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
    }

    /// A folder holding a 0755 `pre-commit` and a 0644 `notes`.
    fn hooks(at: &Path) -> PathBuf {
        let dir = at.join("hooks");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();
        set_mode(&dir.join("pre-commit"), 0o755);
        fs::write(dir.join("notes"), "words\n").unwrap();
        set_mode(&dir.join("notes"), 0o644);
        dir
    }

    #[test]
    fn tree_sees_bytes_modes_and_names() {
        let dir = tempfile::tempdir().unwrap();
        let a = hooks(dir.path());
        let b = dir.path().join("b");
        copy_tree(&a, &b).unwrap();
        assert_eq!(tree(&a).unwrap(), tree(&b).unwrap());
        fs::write(b.join("notes"), "wordz\n").unwrap();
        assert_ne!(tree(&a).unwrap(), tree(&b).unwrap());
        copy_tree(&a, &b).unwrap();
        set_mode(&b.join("pre-commit"), 0o644);
        assert_ne!(tree(&a).unwrap(), tree(&b).unwrap());
        copy_tree(&a, &b).unwrap();
        fs::write(b.join("extra"), "").unwrap();
        assert_ne!(tree(&a).unwrap(), tree(&b).unwrap());
        copy_tree(&a, &b).unwrap();
        fs::remove_file(b.join("notes")).unwrap();
        fs::create_dir(b.join("notes")).unwrap();
        assert_ne!(tree(&a).unwrap(), tree(&b).unwrap());
    }

    #[test]
    fn copy_tree_keeps_each_files_mode() {
        let dir = tempfile::tempdir().unwrap();
        let from = hooks(dir.path());
        let script = dir.path().join("push-check");
        fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        set_mode(&script, 0o755);
        symlink(&script, from.join("pre-push")).unwrap();
        symlink(dir.path().join("nowhere"), from.join("dangling")).unwrap();
        symlink(dir.path(), from.join("folder")).unwrap();
        let to = dir.path().join("copy");
        copy_tree(&from, &to).unwrap();
        fs::write(to.join("pre-commit"), "changed").unwrap();
        set_mode(&to.join("pre-commit"), 0o600);
        fs::write(to.join("extra"), "").unwrap();
        copy_tree(&from, &to).unwrap();
        assert_eq!(
            fs::read_to_string(to.join("pre-commit")).unwrap(),
            "#!/bin/sh\nexit 0\n"
        );
        assert_eq!(mode(&to.join("pre-commit")), 0o755);
        assert_eq!(mode(&to.join("notes")), 0o644);
        assert!(!to.join("extra").exists());
        let pushed = to.join("pre-push");
        assert!(fs::symlink_metadata(&pushed).unwrap().file_type().is_file());
        assert_eq!(fs::read_to_string(&pushed).unwrap(), "#!/bin/sh\nexit 1\n");
        assert_eq!(mode(&pushed), 0o755);
        assert!(fs::symlink_metadata(to.join("dangling")).is_err());
        assert!(fs::symlink_metadata(to.join("folder")).is_err());
        copy_tree(&dir.path().join("missing"), &to).unwrap();
        assert!(!to.exists());
    }

    #[test]
    fn create_private_truncates_and_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("run.log");
        fs::write(&at, "old words").unwrap();
        set_mode(&at, 0o644);
        std::io::Write::write_all(&mut create_private(&at).unwrap(), b"new").unwrap();
        assert_eq!(fs::read_to_string(&at).unwrap(), "new");
        assert_eq!(mode(&at), 0o600);
        let fresh = dir.path().join("fresh.log");
        create_private(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o600);
    }

    #[test]
    fn resolve_finds_the_first_executable_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let zero = dir.path().join("zero");
        fs::create_dir_all(zero.join("agent")).unwrap();
        fs::write(one.join("agent"), "not run").unwrap();
        set_mode(&one.join("agent"), 0o644);
        let real = dir.path().join("real-agent");
        fs::write(&real, "#!/bin/sh\n").unwrap();
        set_mode(&real, 0o755);
        symlink(&real, two.join("agent")).unwrap();
        let path = std::env::join_paths([&zero, &one, &two]).unwrap();
        let canonical = real.canonicalize().unwrap();
        assert_eq!(resolve("agent", &path).unwrap(), canonical);
        // The same folder named relative to the working folder is never searched.
        let cwd = std::env::current_dir().unwrap();
        let up = "../".repeat(cwd.components().count() - 1);
        let relative = PathBuf::from(up).join(two.strip_prefix("/").unwrap());
        assert!(relative.join("agent").exists());
        let relative = std::env::join_paths([&relative]).unwrap();
        assert_eq!(
            resolve("agent", &relative).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            resolve("missing", &path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        let link = two.join("agent");
        assert_eq!(resolve(link.to_str().unwrap(), &path).unwrap(), canonical);
        let plain = one.join("agent");
        assert_eq!(
            resolve(plain.to_str().unwrap(), &path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            resolve("/nope/x", &path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        // Others may run it; this user may not.
        let theirs = dir.path().join("theirs");
        fs::write(&theirs, "#!/bin/sh\n").unwrap();
        set_mode(&theirs, 0o655);
        assert_eq!(
            resolve(theirs.to_str().unwrap(), &path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            resolve("./agent", &path).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            resolve("bin/agent", &path).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_quick_child_beside_a_slow_one_ends_at_its_own_end() {
        use brain_platform::process::spawn_alone;
        use std::process::Stdio;
        let done = Arc::new(AtomicBool::new(false));
        let quick_done = done.clone();
        // Sixteen slow children start on another thread all the while, each replaced as it ends,
        // each holding whatever it inherits.
        let slow = std::thread::spawn(move || {
            let mut pool = Vec::new();
            while !quick_done.load(Ordering::SeqCst) {
                pool.retain_mut(|c: &mut std::process::Child| c.try_wait().unwrap().is_none());
                if pool.len() < 16 {
                    let mut c = Command::new("sleep");
                    c.arg("1").stdout(Stdio::piped());
                    pool.push(spawn_alone(&mut c).unwrap());
                }
            }
            for mut child in pool {
                let _ = child.kill();
                let _ = child.wait();
            }
        });
        for _ in 0..200 {
            let mut c = Command::new("true");
            c.stdout(Stdio::piped());
            let mut child = spawn_alone(&mut c).unwrap();
            let started = Instant::now();
            let mut out = Vec::new();
            child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
            child.wait().unwrap();
            assert!(
                started.elapsed() < Duration::from_millis(500),
                "a pipe was held open"
            );
        }
        done.store(true, Ordering::SeqCst);
        slow.join().unwrap();
    }
}
