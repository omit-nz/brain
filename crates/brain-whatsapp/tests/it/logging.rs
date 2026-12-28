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
