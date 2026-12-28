#[cfg(unix)]
use brain_whatsapp::claim;
use brain_whatsapp::logging::line;
use brain_whatsapp::{end_session, lock};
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
