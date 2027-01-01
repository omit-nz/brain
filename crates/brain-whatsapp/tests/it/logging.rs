use brain_whatsapp::logging::line;
#[cfg(unix)]
use brain_whatsapp::store_path;
use brain_whatsapp::{claim, end_session, lock};
use log::{Level, Record};

#[test]
fn a_library_record_keeps_only_level_and_target() {
    let jid = "64215550101@s.whatsapp.net";
    let lib = line(
        &Record::builder()
            .level(Level::Warn)
            .target("whatsapp_rust::send")
            .args(format_args!("send to {jid} failed"))
            .build(),
    );
    assert_eq!(lib, "WARN whatsapp_rust::send");
    let own = line(
        &Record::builder()
            .level(Level::Info)
            .target("brain_whatsapp::run")
            .args(format_args!("a download could not be written"))
            .build(),
    );
    assert_eq!(
        own,
        "INFO brain_whatsapp::run a download could not be written"
    );
}

#[test]
fn another_crate_with_the_same_prefix_is_not_the_helper() {
    let other = line(
        &Record::builder()
            .level(Level::Info)
            .target("brain_whatsapp_wire::spool")
            .args(format_args!("a payload"))
            .build(),
    );
    assert_eq!(other, "INFO brain_whatsapp_wire::spool");
}

#[test]
fn one_helper_holds_the_data_dir() {
    let d = tempfile::tempdir().unwrap();
    let held = lock(d.path()).unwrap();
    assert!(held.is_some());
    assert!(
        lock(d.path()).unwrap().is_none(),
        "a second helper finds it held"
    );
    drop(held);
    assert!(
        lock(d.path()).unwrap().is_some(),
        "and takes it once let go"
    );
}

/// The library makes `whatsapp.db` itself, so only the process's mask keeps it owner only. The
/// mask is the whole process's and a runner may start with a tight one, so the claim is made in a
/// run of this test under a loose one.
#[cfg(unix)]
#[test]
fn what_is_written_after_a_claim_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    if let Some(data) = std::env::var_os("CLAIM_IN") {
        let data = std::path::PathBuf::from(data);
        assert!(claim(&data).unwrap().is_some());
        std::fs::write(data.join("whatsapp.db"), "x").unwrap();
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("whatsapp");
    let run = std::process::Command::new("sh")
        .args(["-c", "umask 022 && exec \"$0\" --exact \"$1\""])
        .arg(std::env::current_exe().unwrap())
        .arg("logging::what_is_written_after_a_claim_is_owner_only")
        .env("CLAIM_IN", &data)
        .output()
        .unwrap();
    assert!(run.status.success());
    let mode = |p| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        (mode(data.clone()), mode(data.join("whatsapp.db"))),
        (0o700, 0o600)
    );
}

#[test]
fn ending_the_session_deletes_its_store() {
    let d = tempfile::tempdir().unwrap();
    for name in [
        "whatsapp.db",
        "whatsapp.db-wal",
        "whatsapp.db-shm",
        "whatsapp.db-journal",
        "whatsapp.spool",
    ] {
        std::fs::write(d.path().join(name), "x").unwrap();
    }
    end_session(d.path()).unwrap();
    let left: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        ["whatsapp.spool"],
        "the spool keeps what brain has not stored"
    );
    end_session(d.path()).unwrap();
}

/// brain may close the helper's stderr. A log line that can't be written is dropped.
#[test]
fn a_closed_stderr_does_not_stop_the_helper() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_brain-whatsapp"))
        .stderr(writer)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(64), "the usage exit, not a panic");
}

#[cfg(unix)]
#[test]
fn a_store_left_loose_is_tightened_before_it_is_opened() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let names = [
        "whatsapp.db",
        "whatsapp.db-wal",
        "whatsapp.db-shm",
        "whatsapp.db-journal",
    ];
    for name in names {
        let p = d.path().join(name);
        std::fs::write(&p, "x").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(
        store_path(d.path()).unwrap(),
        d.path().join("whatsapp.db").to_str().unwrap()
    );
    for name in names {
        let mode = std::fs::metadata(d.path().join(name))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_linked_store_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let elsewhere = d.path().join("elsewhere");
    std::fs::write(&elsewhere, "x").unwrap();
    std::os::unix::fs::symlink(&elsewhere, d.path().join("whatsapp.db")).unwrap();
    assert!(store_path(d.path()).is_err());
}

/// The library takes its path as text, so a folder that isn't UTF-8 would open another file than
/// the one the end of a session deletes.
#[cfg(unix)]
#[test]
fn a_folder_that_is_not_text_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/nowhere/\xff"));
    let err = store_path(dir).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn a_claim_removes_the_copy_a_killed_write_left() {
    let data = tempfile::tempdir().unwrap();
    let copy = data.path().join(".brain-killed");
    brain_platform::fs::write_atomic(
        data.path(),
        std::path::Path::new(".brain-killed"),
        b"words",
        brain_platform::fs::Privacy::Private,
    )
    .unwrap();

    let reader = lock(data.path()).unwrap();
    assert!(claim(data.path()).unwrap().is_none());
    assert!(
        copy.exists(),
        "the reader holding the lock may be writing it"
    );
    drop(reader);

    let held = claim(data.path()).unwrap();

    assert!(held.is_some());
    assert!(!copy.exists());
}
