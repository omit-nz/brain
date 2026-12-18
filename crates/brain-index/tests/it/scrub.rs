//! What a removal tells the person of a kept file, and what leaving that notice may cost it.

use brain_index::scrub::{self, ScrubError, ScrubOutcome};
use rusqlite::Connection;

const WARNING: &str = "a kept file may still hold it";

fn with_a_warning() -> ScrubOutcome {
    ScrubOutcome {
        warnings: vec![WARNING.to_string()],
        ..ScrubOutcome::default()
    }
}

/// Every pass purges with nothing to tell, and a purge runs before `brain.made`, where no record
/// opens.
#[test]
fn a_purge_with_nothing_to_tell_needs_no_record() {
    let data = tempfile::tempdir().unwrap();
    let done = scrub::tell_in(data.path(), Ok(ScrubOutcome::default()));
    assert_eq!(done.unwrap(), ScrubOutcome::default());
}

/// The file a removal could not scrub is still named when the record cannot be opened or written
/// either.
#[test]
fn a_notice_that_cannot_be_left_never_takes_the_place_of_the_removals_failure() {
    let failed = || {
        Err(ScrubError {
            error: anyhow::anyhow!("scrubbing stray.db"),
            warnings: with_a_warning().warnings,
        }
        .into())
    };
    let data = tempfile::tempdir().unwrap();
    let no_record = scrub::tell_in(data.path(), failed());
    let no_table = scrub::tell(failed(), &Connection::open_in_memory().unwrap(), "main");

    for done in [no_record, no_table] {
        assert_eq!(scrub::warnings(&done), [WARNING]);
        assert_eq!(done.unwrap_err().to_string(), "scrubbing stray.db");
    }
}

/// A removal that did all it could is not done while the person cannot be told of the rest.
#[test]
fn a_removal_whose_notice_cannot_be_left_fails() {
    let data = tempfile::tempdir().unwrap();
    assert!(scrub::tell_in(data.path(), Ok(with_a_warning())).is_err());
    let no_table = Connection::open_in_memory().unwrap();
    assert!(scrub::tell(Ok(with_a_warning()), &no_table, "main").is_err());
}
