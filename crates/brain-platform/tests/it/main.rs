mod browser;
mod fs_frozen;
mod ipc;
#[cfg(target_os = "linux")]
mod screen_linux;
#[cfg(target_os = "macos")]
mod screen_mac;
mod screen_probe;
#[cfg(target_os = "linux")]
mod screen_wayland;
#[cfg(target_os = "linux")]
mod screen_x11;
mod secret;
#[cfg(target_os = "linux")]
mod secret_linux;
#[cfg(target_os = "macos")]
mod secret_macos;
#[cfg(windows)]
mod secret_windows;
mod user_only;
mod web;

use std::cell::RefCell;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use brain_platform::clock::{Clock, FixedClock};
use brain_platform::dirs::{Dirs, parse_brain_home};
use brain_platform::fs::{
    DirId, Lock, Privacy, archive, copy_private, create_dir_private, create_new, dir_id,
    ensure_private_file, file_id, file_stamp, read_in, remove, rename_within, replace_file,
    replace_unchanged, stable_ids, tighten_private_file, write_atomic,
};

/// macOS marks a new pipe close-on-exec only after making it, and `cargo test` runs this binary's
/// tests on threads of one process, so a child another test starts can keep the read end open.
/// The pipe is made in a process that runs nothing else.
#[cfg(unix)]
#[test]
fn a_closed_pipe_reader_is_gone() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["closed_pipe_child", "--exact", "--ignored"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("1 passed"), "the child ran no test: {said}");
}

/// Run by `a_closed_pipe_reader_is_gone`.
#[cfg(unix)]
#[test]
#[ignore = "run by a_closed_pipe_reader_is_gone"]
fn closed_pipe_child() {
    let (reader, writer) = std::io::pipe().unwrap();
    assert!(!brain_platform::process::reader_gone(&writer));
    drop(reader);
    assert!(brain_platform::process::reader_gone(&writer));
}

#[test]
fn create_new_never_replaces_a_file() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("inbox/note.md");
    create_new(root.path(), rel, b"first", Privacy::Normal).unwrap();
    let err = create_new(root.path(), rel, b"second", Privacy::Normal).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(root.path().join(rel)).unwrap(), b"first");
    let leftovers = fs::read_dir(root.path().join("inbox")).unwrap().count();
    assert_eq!(leftovers, 1, "no temp file is left behind");
    let elsewhere = tempfile::tempdir().unwrap();
    link_dir(elsewhere.path(), &root.path().join("linked"));
    assert!(create_new(root.path(), Path::new("linked/n.md"), b"x", Privacy::Normal).is_err());
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}
use brain_platform::service::plist;

#[test]
fn a_replace_refuses_a_file_changed_since_it_was_read() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    fs::write(root.path().join(rel), "edited\n").unwrap();
    let err = replace_unchanged(
        root.path(),
        rel,
        |now| now == Some(b"read\n".as_slice()),
        b"new\n",
        Privacy::Normal,
    )
    .unwrap_err();
    assert!(err.to_string().contains("changed since"), "{err}");
    assert_eq!(
        fs::read_to_string(root.path().join(rel)).unwrap(),
        "edited\n"
    );

    replace_unchanged(
        root.path(),
        rel,
        |now| now == Some(b"edited\n".as_slice()),
        b"new\n",
        Privacy::Normal,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), "new\n");

    let fresh = Path::new("fresh.md");
    replace_unchanged(
        root.path(),
        fresh,
        |now| now.is_none(),
        b"first\n",
        Privacy::Normal,
    )
    .unwrap();
    assert!(
        replace_unchanged(
            root.path(),
            fresh,
            |now| now.is_none(),
            b"second\n",
            Privacy::Normal
        )
        .is_err()
    );
    assert_eq!(
        fs::read_to_string(root.path().join(fresh)).unwrap(),
        "first\n"
    );
}

/// The flush is the slow part of a write, so a save made during it must still be seen.
#[test]
fn a_replace_compares_again_once_the_new_bytes_are_written() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    fs::write(root.path().join(rel), "read\n").unwrap();
    let held = || {
        let mut held: Vec<String> = fs::read_dir(root.path())
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        held.sort();
        held
    };
    let during = RefCell::new(Vec::new());
    // Accepts until the new bytes are beside the file.
    let refuse = |_: Option<&[u8]>| {
        during.replace(held());
        during.borrow().len() < 2
    };
    replace_unchanged(root.path(), rel, refuse, b"new\n", Privacy::Normal).unwrap_err();
    assert_eq!(*during.borrow(), ["new\n", "read\n"]);
    assert_eq!(held(), ["read\n"], "a refused write leaves nothing behind");
}

#[test]
fn a_refused_replace_does_not_bring_back_a_moved_folder() {
    let root = tempfile::tempdir().unwrap();
    // Read from `clients`, which was renamed before the write.
    let was = |now: Option<&[u8]>| now == Some(b"read\n".as_slice());
    let rel = Path::new("clients/n.md");
    replace_unchanged(root.path(), rel, was, b"new\n", Privacy::Normal).unwrap_err();
    assert!(!root.path().join("clients").exists());
}

#[test]
fn ensure_private_file_creates_once_and_tightens() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("data/index.db");
    ensure_private_file(root.path(), rel).unwrap();
    let path = root.path().join(rel);
    assert_eq!(fs::read(&path).unwrap(), b"");

    fs::write(&path, b"kept").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    ensure_private_file(root.path(), rel).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        b"kept",
        "an existing file is never replaced"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let outside = tempfile::tempdir().unwrap();
    link_dir(outside.path(), &root.path().join("linked"));
    let err = ensure_private_file(root.path(), Path::new("linked/x.db")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn racing_creators_share_one_file() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("index.db");
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| ensure_private_file(root.path(), rel).unwrap());
        }
    });
    let names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec!["index.db"]);
}

#[test]
fn from_home_holds_every_dir() {
    let home = tempfile::tempdir().unwrap();
    let d = Dirs::from_home(home.path());
    for p in [&d.config, &d.data, &d.models, &d.bin] {
        assert!(
            p.starts_with(home.path()),
            "{} is outside BRAIN_HOME",
            p.display()
        );
    }
    assert_eq!(d.models, d.data.join("models"));
    assert_eq!(d.bin, d.data.join("bin"));
}

#[test]
fn a_relative_brain_home_is_refused() {
    assert!(parse_brain_home("relative/home").is_err());
    let abs = tempfile::tempdir().unwrap();
    assert_eq!(
        parse_brain_home(abs.path().to_str().unwrap()).unwrap(),
        abs.path()
    );
}

#[test]
fn write_atomic_leaves_no_temp_file_on_success() {
    let root = tempfile::tempdir().unwrap();
    write_atomic(root.path(), Path::new("a/b.md"), b"hello", Privacy::Normal).unwrap();
    assert_eq!(fs::read(root.path().join("a/b.md")).unwrap(), b"hello");
    let names: Vec<_> = fs::read_dir(root.path().join("a"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec!["b.md"]);
}

#[test]
fn a_private_file_is_owner_only() {
    let root = tempfile::tempdir().unwrap();
    write_atomic(root.path(), Path::new("secret.db"), b"x", Privacy::Private).unwrap();
    let path = root.path().join("secret.db");
    assert_eq!(fs::read(&path).unwrap(), b"x");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn a_normal_file_follows_the_umask() {
    let root = tempfile::tempdir().unwrap();
    write_atomic(root.path(), Path::new("note.md"), b"x", Privacy::Normal).unwrap();
    fs::write(root.path().join("plain.md"), b"x").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |n: &str| {
            fs::metadata(root.path().join(n))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("note.md"), mode("plain.md"));
    }
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .unwrap()
            .success();
        assert!(ok, "mklink /J failed");
    }
}

#[test]
fn a_read_through_a_link_is_refused_and_reads_nothing_outside() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("x.md"), b"outside").unwrap();
    link_dir(outside.path(), &root.path().join("linked"));
    let err = read_in(root.path(), Path::new("linked/x.md")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path().join("x.md"), root.path().join("l.md")).unwrap();
        let err = read_in(root.path(), Path::new("l.md")).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }
    write_atomic(root.path(), Path::new("in.md"), b"inside", Privacy::Normal).unwrap();
    assert_eq!(
        read_in(root.path(), Path::new("in.md")).unwrap().unwrap(),
        b"inside"
    );
    assert_eq!(read_in(root.path(), Path::new("none.md")).unwrap(), None);
}

#[test]
fn a_write_through_a_linked_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    link_dir(outside.path(), &root.path().join("linked"));
    let err =
        write_atomic(root.path(), Path::new("linked/x.md"), b"x", Privacy::Normal).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    assert!(!outside.path().join("x.md").exists());
}

#[test]
fn a_path_that_leaves_its_root_or_names_no_file_is_never_asked_whether_it_is_a_link() {
    let root = tempfile::tempdir().unwrap();
    for rel in ["../x", "a/../x", "a/..", "/x", ""] {
        let asked = brain_platform::fs::is_link_in(root.path(), Path::new(rel));
        assert_eq!(asked.unwrap_err().kind(), ErrorKind::InvalidInput, "{rel}");
    }
    assert!(!brain_platform::fs::is_link_in(root.path(), Path::new("a/x")).unwrap());
}

#[test]
fn a_write_to_a_linked_final_component_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    link_dir(outside.path(), &root.path().join("linked.md"));
    let err = write_atomic(root.path(), Path::new("linked.md"), b"x", Privacy::Normal).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn paths_that_leave_the_root_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let inner = root.path().join("vault");
    fs::create_dir(&inner).unwrap();
    write_atomic(&inner, Path::new("a.md"), b"a", Privacy::Normal).unwrap();
    let escapes = [Path::new("../x.md"), Path::new("a/../../x.md"), root.path()];
    for rel in escapes {
        let w = write_atomic(&inner, rel, b"x", Privacy::Normal).unwrap_err();
        assert_eq!(w.kind(), ErrorKind::InvalidInput, "write {}", rel.display());
        let r = rename_within(&inner, Path::new("a.md"), rel).unwrap_err();
        assert_eq!(
            r.kind(),
            ErrorKind::InvalidInput,
            "rename to {}",
            rel.display()
        );
    }
    assert!(!root.path().join("x.md").exists());
    assert_eq!(fs::read(inner.join("a.md")).unwrap(), b"a");
}

#[test]
fn rename_within_refuses_a_link_on_either_side() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    link_dir(outside.path(), &root.path().join("linked"));
    write_atomic(root.path(), Path::new("a.md"), b"a", Privacy::Normal).unwrap();
    let to = rename_within(root.path(), Path::new("a.md"), Path::new("linked/a.md")).unwrap_err();
    assert_eq!(to.kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert!(root.path().join("a.md").exists());

    fs::write(outside.path().join("x.md"), b"theirs").unwrap();
    let from = rename_within(root.path(), Path::new("linked/x.md"), Path::new("x.md")).unwrap_err();
    assert_eq!(from.kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read(outside.path().join("x.md")).unwrap(), b"theirs");
    assert!(!root.path().join("x.md").exists());
}

#[test]
fn a_failed_rename_leaves_no_new_folders() {
    let root = tempfile::tempdir().unwrap();
    let err = rename_within(
        root.path(),
        Path::new("missing.md"),
        Path::new("new/deep/x.md"),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(!root.path().join("new").exists());
}

#[test]
fn a_private_dir_is_owner_only_and_refuses_a_link() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("a/b");
    create_dir_private(&dir).unwrap();
    assert!(dir.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&dir, &root.path().join("a")] {
            let mode = fs::metadata(p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{} is {mode:o}", p.display());
        }
    }
    let outside = tempfile::tempdir().unwrap();
    let linked = root.path().join("linked");
    link_dir(outside.path(), &linked);
    let err = create_dir_private(&linked).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
}

#[cfg(unix)]
#[test]
fn rewriting_a_note_keeps_the_mode_its_owner_set() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("note.md");
    write_atomic(root.path(), Path::new("note.md"), b"one", Privacy::Normal).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    write_atomic(root.path(), Path::new("note.md"), b"two", Privacy::Normal).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"two");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

/// The index and models are large and local, so on Windows they live under Local, never in a
/// roaming profile that syncs at sign-in.
#[cfg(windows)]
#[test]
fn data_is_local_not_roaming() {
    if std::env::var_os("BRAIN_HOME").is_some() {
        return;
    }
    let d = Dirs::resolve().unwrap();
    let data = d.data.to_string_lossy().to_lowercase();
    assert!(!data.contains("roaming"), "{data}");
}

#[test]
fn rename_within_refuses_an_existing_target() {
    let root = tempfile::tempdir().unwrap();
    write_atomic(root.path(), Path::new("a.md"), b"a", Privacy::Normal).unwrap();
    write_atomic(root.path(), Path::new("b.md"), b"b", Privacy::Normal).unwrap();
    let err = rename_within(root.path(), Path::new("a.md"), Path::new("b.md")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(root.path().join("b.md")).unwrap(), b"b");
    rename_within(root.path(), Path::new("a.md"), Path::new("new/a.md")).unwrap();
    assert_eq!(fs::read(root.path().join("new/a.md")).unwrap(), b"a");
    assert!(!root.path().join("a.md").exists());
}

#[test]
fn archive_moves_and_never_overwrites() {
    let root = tempfile::tempdir().unwrap();
    let arch = Path::new("_archive");
    write_atomic(root.path(), Path::new("in/x.md"), b"one", Privacy::Normal).unwrap();
    let first = archive(root.path(), Path::new("in/x.md"), arch).unwrap();
    write_atomic(root.path(), Path::new("in/x.md"), b"two", Privacy::Normal).unwrap();
    let second = archive(root.path(), Path::new("in/x.md"), arch).unwrap();
    assert_eq!(first, Path::new("_archive/in/x.md"));
    assert_eq!(second, Path::new("_archive/in/x-1.md"));
    assert_eq!(fs::read(root.path().join(&first)).unwrap(), b"one");
    assert_eq!(fs::read(root.path().join(&second)).unwrap(), b"two");
    assert!(!root.path().join("in/x.md").exists());
}

#[test]
fn fixed_clock_is_fixed() {
    let t: jiff::Timestamp = "2026-11-25T00:00:00Z".parse().unwrap();
    let c = FixedClock(t);
    assert_eq!(c.now(), t);
    assert_eq!(c.now(), c.now());
    assert_eq!(c.today(), jiff::civil::date(2026, 11, 25));
}

/// Run by `Holder`: takes the lock named by `BRAIN_TEST_LOCK`, says so, and holds it until killed.
#[test]
#[ignore]
fn lock_holder_child() {
    let path = std::env::var_os("BRAIN_TEST_LOCK").unwrap();
    let _held = Lock::acquire(Path::new(&path)).unwrap();
    println!("held");
    std::io::Write::flush(&mut std::io::stdout()).unwrap();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// Another process holding the lock, until dropped or killed.
struct Holder(std::process::Child);

impl Holder {
    fn start(lock: &Path) -> Holder {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["lock_holder_child", "--exact", "--ignored", "--nocapture"])
            .env("BRAIN_TEST_LOCK", lock)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while line.trim() != "held" {
            line.clear();
            assert_ne!(
                std::io::BufRead::read_line(&mut out, &mut line).unwrap(),
                0,
                "the holder exited before taking the lock"
            );
        }
        Holder(child)
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_lock_is_exclusive_across_processes() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("writer.lock");
    assert!(!Lock::is_held(&lock));
    let _holder = Holder::start(&lock);
    assert!(Lock::is_held(&lock));
    assert!(Lock::try_acquire(&lock).unwrap().is_none());
}

/// An uninstall deletes the lock's file while an update waits for it. Windows deletes no such file.
#[cfg(unix)]
#[test]
fn a_lock_file_deleted_during_the_wait_is_not_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("update.lock");
    let held = Lock::acquire(&lock).unwrap();
    let mut waited = false;
    let taken = Lock::acquire_saying(&lock, || {
        waited = true;
        fs::remove_file(&lock).unwrap();
        drop(held);
    });
    assert!(taken.is_ok() && waited);
    assert!(!lock.exists());
}

#[test]
fn a_killed_holder_frees_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("writer.lock");
    let mut holder = Holder::start(&lock);
    holder.0.kill().unwrap();
    holder.0.wait().unwrap();
    // Windows releases a dead process's lock "depending upon available system resources".
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let taken = loop {
        if let Some(l) = Lock::try_acquire(&lock).unwrap() {
            break l;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "still held 10 s after its holder died"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    drop(taken);
    assert!(!Lock::is_held(&lock));
}

/// brain probes a lock when a tool call or command runs, never by polling it. Four probers pausing
/// 1 ms make about 2,500 probes a second, far above that; probing with no pause can starve a writer
/// past `try_acquire`'s deadline on a fast disk, which is no load brain makes.
#[test]
fn a_probe_never_takes_the_lock_from_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("writer.lock");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probers: Vec<_> = (0..4)
        .map(|_| {
            let (lock, stop) = (lock.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    Lock::is_held(&lock);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            })
        })
        .collect();
    let refused = (0..5000)
        .filter(|_| Lock::try_acquire(&lock).unwrap().is_none())
        .count();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for p in probers {
        p.join().unwrap();
    }
    assert_eq!(refused, 0, "a probe was read as a writer");
}

/// The element after `<key>{key}</key>` in a top-level dict, as its raw XML up to the next key
/// or the dict's end.
fn plist_value<'a>(plist: &'a str, key: &str) -> &'a str {
    let open = format!("<key>{key}</key>");
    let at = plist
        .find(&open)
        .unwrap_or_else(|| panic!("no {key}:\n{plist}"))
        + open.len();
    let rest = &plist[at..];
    let end = ["<key>", "\n</dict>"]
        .iter()
        .filter_map(|m| rest.find(m))
        .min()
        .unwrap_or(rest.len());
    rest[..end].trim()
}

/// `id -P` prints the account's line of the user database, its home folder ninth.
#[cfg(target_os = "macos")]
#[test]
fn the_accounts_home_is_the_user_databases() {
    let out = std::process::Command::new("id").arg("-P").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let line = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        brain_platform::service::account_home().as_deref(),
        line.split(':').nth(8).map(Path::new)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_home_that_is_not_the_accounts_boots_nothing_out() {
    let home = tempfile::tempdir().unwrap();
    let account = tempfile::tempdir().unwrap();
    let agent = brain_platform::service::Launchctl {
        program: home.path().join("no-launchctl"),
        home: home.path().into(),
        account_home: Some(account.path().into()),
        brain_home: None,
    };
    let e = agent.boot_out().unwrap_err().to_string();
    assert!(e.contains("this account's home folder is"), "{e}");
}

/// The account's own home folder and no login item, which macOS would let change the daemon.
#[cfg(not(target_os = "macos"))]
#[test]
fn whose_the_daemon_is_cannot_be_asked_outside_macos() {
    let home = tempfile::tempdir().unwrap();
    let agent = brain_platform::service::Launchctl {
        program: home.path().join("no-launchctl"),
        home: home.path().into(),
        account_home: Some(home.path().into()),
        brain_home: None,
    };
    let refused = [
        agent.check_owner(),
        agent.start(""),
        agent.stop(),
        agent.boot_out(),
    ];
    for refused in refused {
        let e = refused.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Unsupported, "{e}");
    }
}

/// `raise_priority` by a brain run under `brain_home`, over the login item of one run under
/// `theirs` that an earlier release wrote: what it said, and whether the item was rewritten.
fn raised(account_home: Option<&Path>, brain_home: Option<&str>, theirs: Option<&str>) -> bool {
    let home = tempfile::tempdir().unwrap();
    let agents = home.path().join("Library/LaunchAgents");
    fs::create_dir_all(&agents).unwrap();
    let item = agents.join("nz.omit.brain.plist");
    let now = plist(
        Path::new("/x/brain"),
        Path::new("/x/log"),
        theirs.map(Path::new),
    );
    let before = now.replace("<string>Standard</string>", "<string>Background</string>");
    assert_ne!(before, now);
    fs::write(&item, &before).unwrap();
    let agent = brain_platform::service::Launchctl {
        program: "/nonexistent".into(),
        home: home.path().into(),
        account_home: Some(account_home.unwrap_or(home.path()).into()),
        brain_home: brain_home.map(Into::into),
    };
    let raised = agent.raise_priority().unwrap();
    let after = if raised { &now } else { &before };
    assert_eq!(&fs::read_to_string(&item).unwrap(), after);
    raised
}

#[test]
fn a_brains_own_login_item_is_taken_out_of_the_background() {
    assert!(raised(None, None, None));
    assert!(raised(None, Some("/scratch"), Some("/scratch")));
}

/// A scratch brain never rewrites the login item of the person's own, nor of another scratch one.
#[test]
fn another_brains_login_item_keeps_its_priority() {
    assert!(!raised(None, Some("/scratch"), None));
    assert!(!raised(None, Some("/scratch"), Some("/other")));
}

/// As `start`, `stop` and a restart leave the daemon alone there.
#[test]
fn a_login_item_outside_the_accounts_home_keeps_its_priority() {
    assert!(!raised(Some(Path::new("/elsewhere")), None, None));
}

#[test]
fn the_plist_runs_the_daemon_and_restarts_it_on_a_crash() {
    let p = plist(
        Path::new("/Users/r/brain-current/brain"),
        Path::new("/Users/r/Library/Logs/brain/daemon.log"),
        None,
    );
    assert!(p.starts_with("<?xml"));
    assert_eq!(plist_value(&p, "Label"), "<string>nz.omit.brain</string>");
    assert_eq!(
        plist_value(&p, "ProgramArguments")
            .split_whitespace()
            .collect::<Vec<_>>(),
        [
            "<array>",
            "<string>/Users/r/brain-current/brain</string>",
            "<string>daemon</string>",
            "</array>"
        ]
    );
    assert_eq!(plist_value(&p, "RunAtLoad"), "<true/>");
    let flat = p.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("<key>KeepAlive</key> <dict> <key>SuccessfulExit</key> <false/> </dict>"),
        "{p}"
    );
    assert_eq!(plist_value(&p, "ProcessType"), "<string>Standard</string>");
    for key in ["StandardErrorPath", "StandardOutPath"] {
        assert_eq!(
            plist_value(&p, key),
            "<string>/Users/r/Library/Logs/brain/daemon.log</string>"
        );
    }
    assert!(!p.contains("EnvironmentVariables"));
    let with_home = plist(Path::new("/b"), Path::new("/l"), Some(Path::new("/h")));
    let flat = with_home.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(
            "<key>EnvironmentVariables</key> <dict> <key>BRAIN_HOME</key> <string>/h</string> </dict>"
        ),
        "{with_home}"
    );
    #[cfg(target_os = "macos")]
    for text in [&p, &with_home] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent.plist");
        fs::write(&file, text).unwrap();
        let lint = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            lint.status.success(),
            "{}",
            String::from_utf8_lossy(&lint.stdout)
        );
    }
}

#[test]
fn a_path_with_xml_characters_is_escaped() {
    let p = plist(
        Path::new("/Users/a&b/<x>/\"q\"/brain"),
        Path::new("/l"),
        Some(Path::new("/h&<")),
    );
    assert!(p.contains("<string>/Users/a&amp;b/&lt;x&gt;/&quot;q&quot;/brain</string>"));
    assert!(p.contains("<string>/h&amp;&lt;</string>"));
    assert!(!p.contains("a&b"));
}

#[test]
fn replace_file_puts_a_file_over_one_that_exists() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("built"), dir.path().join("live"));
    fs::write(&from, b"new").unwrap();
    fs::write(&to, b"old").unwrap();
    replace_file(&from, &to).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"new");
    assert!(!from.exists());
}

#[test]
fn remove_takes_a_file_away_and_a_missing_one_is_already_gone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x");
    fs::write(&path, b"x").unwrap();
    remove(&path).unwrap();
    assert!(!path.exists());
    remove(&path).unwrap();
}

/// A folder on the runner's main disk (APFS, ext4 or NTFS), which keeps file ids and birth times.
fn main_disk() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

#[test]
fn a_file_keeps_its_id_through_a_rename() {
    let dir = main_disk();
    let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
    fs::write(&a, b"a note").unwrap();
    let before = file_id(&a).unwrap().expect("the main disk keeps file ids");
    fs::rename(&a, &b).unwrap();
    assert_eq!(file_id(&b).unwrap(), Some(before));
}

/// NTFS gives a file renamed to a name freed in the last 15 seconds that name's old creation time
/// (tunneling), so two files swapped through a third name must keep their own ids.
#[test]
fn two_files_swapped_keep_their_ids() {
    let dir = main_disk();
    let [a, b, t] = ["a.md", "b.md", "t.md"].map(|n| dir.path().join(n));
    fs::write(&a, b"a").unwrap();
    // Created on different clock ticks, so the two creation times differ.
    std::thread::sleep(std::time::Duration::from_millis(50));
    fs::write(&b, b"b").unwrap();
    let (ia, ib) = (file_id(&a).unwrap(), file_id(&b).unwrap());
    fs::rename(&a, &t).unwrap();
    fs::rename(&b, &a).unwrap();
    fs::rename(&t, &b).unwrap();
    assert_eq!((file_id(&b).unwrap(), file_id(&a).unwrap()), (ia, ib));
}

#[test]
fn a_replaced_file_has_another_id() {
    let dir = main_disk();
    let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
    fs::write(&a, b"first").unwrap();
    let before = file_id(&a).unwrap().unwrap();
    fs::write(&b, b"second").unwrap();
    fs::rename(&b, &a).unwrap();
    assert_ne!(file_id(&a).unwrap().unwrap().file, before.file);
}

#[test]
fn a_link_is_not_followed() {
    let dir = main_disk();
    let (target, link) = (dir.path().join("t.md"), dir.path().join("l.md"));
    fs::write(&target, b"t").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
        println!("skipped: this runner may not make a symbolic link: {e}");
        return;
    }
    let (t, l) = (
        file_id(&target).unwrap().unwrap(),
        file_id(&link).unwrap().unwrap(),
    );
    assert_ne!(l.file, t.file);
}

/// The stamp of an installed binary moves when it is written in place, replaced, or its link is
/// pointed elsewhere, so a running server sees an update however the install made it.
#[test]
fn file_stamp_changes_across_in_place_write_atomic_replace_and_symlink_repoint() {
    let dir = main_disk();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("v1"), b"one").unwrap();
    let before = file_stamp(&at("v1")).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(at("v1"))
        .unwrap()
        .write_all(b" more")
        .unwrap();
    assert_ne!(file_stamp(&at("v1")).unwrap(), before);

    fs::write(at("v1"), b"aaa").unwrap();
    fs::write(at("v2"), b"bbb").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(at("v1"), at("link")).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_file(at("v1"), at("link")) {
        println!("skipped: this runner may not make a symbolic link: {e}");
        return;
    }
    let linked = file_stamp(&at("link")).unwrap();
    fs::rename(at("v2"), at("v1")).unwrap();
    assert_ne!(file_stamp(&at("link")).unwrap(), linked, "target replaced");
    assert_eq!(
        file_stamp(&at("link")).unwrap(),
        file_stamp(&at("v1")).unwrap(),
        "a link's stamp is its target's"
    );

    fs::write(at("v3"), b"ccc").unwrap();
    fs::remove_file(at("link")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(at("v3"), at("link")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(at("v3"), at("link")).unwrap();
    assert_eq!(
        file_stamp(&at("link")).unwrap(),
        file_stamp(&at("v3")).unwrap(),
        "link repointed"
    );

    assert!(file_stamp(&at("missing")).is_err());
    fs::remove_file(at("v3")).unwrap();
    assert!(file_stamp(&at("link")).is_err(), "a broken link");
}

#[test]
fn file_systems_without_stable_ids_fall_back_to_bytes() {
    for name in [
        "msdos", "exfat", "FAT32", "FAT", "smbfs", "cifs", "nfs", "webdav", "ExFAT", "SMBFS",
    ] {
        assert!(!stable_ids(name), "{name}");
    }
    for name in ["apfs", "ext4", "NTFS", "ReFS"] {
        assert!(stable_ids(name), "{name}");
    }
}

mod dialog;

#[test]
fn dir_id_text_round_trips() {
    for id in [
        DirId::Mac {
            fsid: [0x0100_000e, 26],
            inode: 7,
            birth_ns: 1_700_000_000_000_000_001,
        },
        DirId::Windows {
            volume: u64::MAX,
            file: u128::MAX,
        },
        DirId::Linux {
            volume: 0xfd01,
            inode: 2,
            birth_ns: -5,
        },
    ] {
        assert_eq!(id.to_string().parse::<DirId>().unwrap(), id, "{id}");
    }
    let dir = tempfile::tempdir().unwrap();
    let held = dir_id(dir.path())
        .unwrap()
        .expect("the main disk keeps folder ids");
    assert_eq!(held.to_string().parse::<DirId>().unwrap(), held);
    for bad in ["", "m:1:2:3", "w:1:2", "x:1:2:3", "l:1:2:3:4"] {
        assert!(bad.parse::<DirId>().is_err(), "{bad}");
    }
}

#[test]
fn a_negative_fsid_word_round_trips() {
    let id = DirId::Mac {
        fsid: [-1, 26],
        inode: 7,
        birth_ns: 3,
    };
    assert_eq!(id.to_string(), "m:ffffffff:1a:7:3");
    assert_eq!(id.to_string().parse::<DirId>().unwrap(), id);
}

#[test]
fn a_folders_identity_survives_a_rename() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    let before = dir_id(&a).unwrap().expect("the main disk keeps folder ids");
    std::fs::rename(&a, &b).unwrap();
    assert_eq!(dir_id(&b).unwrap(), Some(before));
    std::fs::create_dir(&a).unwrap();
    assert_ne!(dir_id(&a).unwrap(), Some(before));
    std::fs::write(dir.path().join("f"), "x").unwrap();
    assert_eq!(dir_id(&dir.path().join("f")).unwrap(), None);
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_is_found_after_it_moved_while_nothing_held_it() {
    let dir = tempfile::tempdir().unwrap();
    let (a, into) = (dir.path().join("a"), dir.path().join("into"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&into).unwrap();
    let id: DirId = dir_id(&a)
        .unwrap()
        .expect("the main disk keeps folder ids")
        .to_string()
        .parse()
        .unwrap();
    let moved = into.join("b");
    std::fs::rename(&a, &moved).unwrap();
    let found = id.resolve().expect("found where it went");
    assert_eq!(found, moved.canonicalize().unwrap());
    assert_eq!(dir_id(&found).unwrap().unwrap(), id);
    std::fs::remove_dir(&moved).unwrap();
    assert_eq!(id.resolve(), None);
}

#[cfg(target_os = "macos")]
#[test]
fn a_directory_that_took_the_inode_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir_id(dir.path())
        .unwrap()
        .expect("the main disk keeps folder ids");
    let DirId::Mac {
        fsid,
        inode,
        birth_ns,
    } = held
    else {
        panic!("{held}")
    };
    assert!(held.resolve().is_some());
    let other = DirId::Mac {
        fsid,
        inode,
        birth_ns: birth_ns + 1,
    };
    assert_eq!(other.resolve(), None);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn resolve_is_none_off_macos() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir_id(dir.path())
        .unwrap()
        .expect("the main disk keeps folder ids");
    assert_eq!(held.resolve(), None);
}

#[test]
fn a_file_system_without_stable_ids_has_no_dir_id() {
    for name in ["exfat", "smbfs", "nfs"] {
        assert!(!stable_ids(name), "{name}");
    }
}

#[test]
fn a_write_under_a_folder_that_is_gone_makes_nothing() {
    use brain_platform::fs::{Privacy, create_new, ensure_private_file, write_atomic};
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    for rel in [".brain", "working-memory/p/a.md"] {
        let rel = std::path::Path::new(rel);
        assert!(write_atomic(&gone, rel, b"words\n", Privacy::Normal).is_err());
        assert!(create_new(&gone, rel, b"words\n", Privacy::Normal).is_err());
        assert!(ensure_private_file(&gone, rel).is_err());
        assert!(!gone.exists(), "{}", rel.display());
    }
    // Folders under a root that is there are made as ever.
    let rel = std::path::Path::new("a/b/c.md");
    write_atomic(dir.path(), rel, b"words\n", Privacy::Normal).unwrap();
    assert!(dir.path().join(rel).is_file());
}

/// Opens `path` as a holder Windows lets nothing replace: reading and writing shared, deleting not.
#[cfg(windows)]
fn hold(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let (read_shared, write_shared) = (1, 2);
    fs::File::options()
        .read(true)
        .write(true)
        .share_mode(read_shared | write_shared)
        .open(path)
        .unwrap()
}

/// A reader holding the old file, as the slip tick does with a seen set, or a program that lets
/// nobody delete it, delays a replace on Windows and never fails it.
#[cfg(windows)]
#[test]
fn write_atomic_waits_for_a_reader_to_let_go() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("seen");
    let path = root.path().join(rel);
    for open in [|p: &Path| fs::File::open(p).unwrap(), hold] {
        write_atomic(root.path(), rel, b"old", Privacy::Private).unwrap();
        let held = open(&path);
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            drop(held);
        });
        write_atomic(root.path(), rel, b"new", Privacy::Private).unwrap();
        reader.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}

#[cfg(windows)]
#[test]
fn a_save_made_while_a_replace_waits_stands() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("note.md");
    let path = root.path().join(rel);
    write_atomic(root.path(), rel, b"old", Privacy::Normal).unwrap();
    let mut held = hold(&path);
    let person = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        held.set_len(0).unwrap();
        held.write_all(b"the person's save").unwrap();
    });
    let unchanged = |now: Option<&[u8]>| now == Some(b"old".as_slice());
    let done = replace_unchanged(root.path(), rel, unchanged, b"new", Privacy::Normal);
    person.join().unwrap();
    let err = done.unwrap_err().to_string();
    assert!(err.contains("changed since it was read"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), b"the person's save");
}

#[test]
fn copy_private_makes_an_owner_only_copy_and_writes_over_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    fs::write(&from, "held").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&from, fs::Permissions::from_mode(0o644)).unwrap();
    }
    copy_private(&from, &to).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "held");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&to).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    fs::write(&from, "other").unwrap();
    let e = copy_private(&from, &to).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&to).unwrap(), "held");
}

#[cfg(unix)]
#[test]
fn copy_private_follows_no_link() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    fs::write(dir.path().join("another"), "another's").unwrap();
    std::os::unix::fs::symlink("another", &from).unwrap();
    copy_private(&from, &to).unwrap_err();
    assert!(!to.exists());
}

/// A process's own memory is a regular file whose first page cannot be read.
#[cfg(target_os = "linux")]
#[test]
fn copy_private_leaves_nothing_of_a_copy_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("to");
    copy_private(Path::new("/proc/self/mem"), &to).unwrap_err();
    assert!(!to.exists());
}

#[test]
fn tighten_private_file_makes_nothing_and_tightens_what_is_there() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("index.db");
    assert!(!tighten_private_file(&path).unwrap());
    assert!(!path.exists());
    fs::write(&path, b"kept").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert!(tighten_private_file(&path).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"kept");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let folder = root.path().join("folder.db");
    fs::create_dir(&folder).unwrap();
    let e = tighten_private_file(&folder).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o700, 0o700, "the folder lost its owner's way in");
    }
}

#[cfg(unix)]
#[test]
fn tighten_private_file_refuses_a_link_at_the_file_or_its_folder() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("x.db"), b"").unwrap();
    fs::set_permissions(real.join("x.db"), fs::Permissions::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(real.join("x.db"), root.path().join("x.db")).unwrap();
    std::os::unix::fs::symlink(&real, root.path().join("link")).unwrap();
    for path in [
        root.path().join("x.db"),
        root.path().join("link").join("x.db"),
    ] {
        let e = tighten_private_file(&path).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
    }
    let mode = fs::metadata(real.join("x.db"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o644);
}

/// A gate set for one thread holds that thread's run and no other: tests that share a process
/// each gate their own run.
#[test]
fn a_gate_set_for_a_thread_holds_no_other_thread() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    fs::write(&gate, b"").unwrap();
    let waiting = gate.with_extension("waiting");
    let gated = std::thread::spawn({
        let gate = gate.clone();
        move || {
            let _gated = brain_platform::fs::gate_this_thread("BRAIN_TEST_THREAD_GATE", &gate);
            brain_platform::fs::wait_at_gate("BRAIN_TEST_THREAD_GATE");
        }
    });
    while !waiting.exists() {
        assert!(!gated.is_finished(), "the run never reached its gate");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Another thread's run at the same name goes straight on, and leaves the gate as it was.
    std::thread::spawn(|| brain_platform::fs::wait_at_gate("BRAIN_TEST_THREAD_GATE"))
        .join()
        .unwrap();
    assert!(waiting.exists() && !gated.is_finished());
    fs::remove_file(&waiting).unwrap();
    gated.join().unwrap();
}

/// A thread's gate is gone once its guard is dropped, on return or on a panic, so a thread that
/// is used again is not held by the last test's gate.
#[test]
fn a_thread_gate_is_gone_once_its_guard_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    let waiting = gate.with_extension("waiting");
    let var = "BRAIN_TEST_DROPPED_GATE";
    fs::write(&gate, b"").unwrap();
    let used_again = std::thread::spawn({
        let gate = gate.clone();
        move || {
            drop(brain_platform::fs::gate_this_thread(var, &gate));
            brain_platform::fs::wait_at_gate(var);
            let unwound = std::panic::catch_unwind(|| {
                let _gated = brain_platform::fs::gate_this_thread(var, &gate);
                panic!("a test failed at its gate");
            });
            assert!(unwound.is_err());
            brain_platform::fs::wait_at_gate(var);
        }
    });
    // A run held at a gate says so by its `.waiting` file: let it go and note it, so a gate that
    // outlived its guard fails the test and never hangs it.
    let mut held = false;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !used_again.is_finished() && std::time::Instant::now() < until {
        if waiting.exists() {
            held = true;
            let _ = fs::remove_file(&waiting);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    used_again.join().unwrap();
    assert!(!held, "a gate outlived its guard");
}

/// A guard truncates its own thread's gates, so it must never be dropped on another thread.
#[test]
fn a_thread_gate_guard_cannot_cross_threads() {
    trait Fallback {
        const IS_SEND: bool = false;
    }
    impl<T> Fallback for T {}
    struct Probe<T>(std::marker::PhantomData<T>);
    #[allow(dead_code)]
    impl<T: Send> Probe<T> {
        const IS_SEND: bool = true;
    }
    macro_rules! is_send {
        ($t:ty) => {
            <Probe<$t>>::IS_SEND
        };
    }
    let (plain, guard) = (is_send!(u8), is_send!(brain_platform::fs::ThreadGate));
    assert!(plain, "the probe sees a Send type");
    assert!(!guard);
}

/// What cutting a mapped file called `name` at `at` bytes answers, through the call brain gives
/// SQLite for it, and what it leaves of the file's 16 bytes.
#[cfg(windows)]
fn cut_while_mapped(name: &str, at: u64) -> (i32, Option<i32>, Vec<u8>) {
    use std::io::Seek;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;

    let (called, call) = brain_platform::shared_memory::system_calls()[0];
    assert_eq!(called, c"SetEndOfFile");
    // SAFETY: the pointer stands in for `SetEndOfFile`, whose shape this is.
    let call: unsafe extern "system" fn(HANDLE) -> i32 = unsafe { std::mem::transmute(call) };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    fs::write(&path, [7u8; 16]).unwrap();
    let mut file = fs::File::options()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    // SAFETY: the bytes are never read or written through the mapping.
    let mapped = unsafe { memmap2::MmapMut::map_mut(&file) }.unwrap();
    file.seek(std::io::SeekFrom::Start(at)).unwrap();
    // SAFETY: `file` is open.
    let answer = unsafe { call(file.as_raw_handle()) };
    let error = std::io::Error::last_os_error().raw_os_error();
    drop(mapped);
    (answer, error, fs::read(&path).unwrap())
}

#[cfg(windows)]
#[test]
fn a_mapped_shared_memory_file_has_its_header_zeroed() {
    let (answer, _, left) = cut_while_mapped("brain.db-shm", 0);
    assert_eq!(answer, 1);
    assert_eq!(left, [[0u8; 8], [7u8; 8]].concat());
}

/// Windows names are the same file in any case, and the name it gives back is the one on disk.
#[cfg(windows)]
#[test]
fn a_mapped_shared_memory_file_is_known_in_any_case() {
    let (answer, _, left) = cut_while_mapped("BRAIN.DB-SHM", 0);
    assert_eq!(answer, 1);
    assert_eq!(left, [[0u8; 8], [7u8; 8]].concat());
}

/// Zeroes over a file that is not built again would be a loss, so the refusal stands.
#[cfg(windows)]
#[test]
fn any_other_mapped_file_is_refused_as_windows_does() {
    use windows_sys::Win32::Foundation::ERROR_USER_MAPPED_FILE;

    let (answer, error, left) = cut_while_mapped("brain.db", 0);
    assert_eq!((answer, error), (0, Some(ERROR_USER_MAPPED_FILE as i32)));
    assert_eq!(left, [7u8; 16]);
}

/// A cut further on keeps what is before it, so it is not the start of a new shared memory.
#[cfg(windows)]
#[test]
fn a_mapped_shared_memory_file_cut_past_its_start_is_refused() {
    use windows_sys::Win32::Foundation::ERROR_USER_MAPPED_FILE;

    let (answer, error, left) = cut_while_mapped("brain.db-shm", 8);
    assert_eq!((answer, error), (0, Some(ERROR_USER_MAPPED_FILE as i32)));
    assert_eq!(left, [7u8; 16]);
}

#[test]
fn a_pipe_and_a_link_are_refused_at_once() {
    use brain_platform::input::read_regular;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "zorblat").unwrap();
    assert_eq!(read_regular(&file).unwrap(), b"zorblat");
    assert!(read_regular(dir.path()).is_err());
    #[cfg(unix)]
    {
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let pipe = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        for refused in [&link, &pipe] {
            assert!(read_regular(refused).is_err(), "{refused:?}");
        }
    }
    // A link takes a right the runner may not hold, and Windows has no pipe among its files.
    #[cfg(windows)]
    assert!(read_regular(Path::new("NUL")).is_err());
}

/// `take-over` reads a finished thread as the daemon having ended.
#[cfg(unix)]
#[test]
fn a_detached_programs_thread_finishes_only_once_it_has_ended() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("pid");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let go = dir.path().join("go");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&go)
            .status()
            .unwrap()
            .success()
    );
    // Stays, once it has named itself, until this test writes to `go`.
    let script = format!("echo $$ >'{}'; read x <'{}'", pipe.display(), go.display());
    let program = brain_platform::process::detach(
        Path::new("/bin/sh"),
        &["-c".as_ref(), script.as_ref()],
        &[],
    )
    .unwrap();
    let pid = std::fs::read_to_string(&pipe).unwrap();
    assert!(!program.is_finished());
    std::fs::write(&go, "\n").unwrap();
    program.join().unwrap();
    // Waited for, so no process of that id is left, not even one that has exited.
    let left = std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!left.success(), "process {pid} was not waited for");
}
