//! The helper's log, on stderr, which brain appends to `whatsapp.log`. The library logs what it
//! handles, JIDs and message details among it, so its records keep their level and target only.
//! The helper's own lines are literals the source scan checks.

use log::{LevelFilter, Log, Metadata, Record};
use std::io::Write;

struct Stderr;

static LOGGER: Stderr = Stderr;

impl Log for Stderr {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        // brain may have closed the pipe, and a log line is not worth a panic.
        let _ = writeln!(std::io::stderr(), "{}", line(record));
    }

    fn flush(&self) {}
}

/// One record as the helper writes it: `<level> <target>`, and the message only when the
/// helper wrote it.
pub fn line(record: &Record) -> String {
    let (level, target) = (record.level(), record.target());
    if target == "brain_whatsapp" || target.starts_with("brain_whatsapp::") {
        format!("{level} {target} {}", record.args())
    } else {
        format!("{level} {target}")
    }
}

/// Installs the logger, at info and above.
pub fn init() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}
