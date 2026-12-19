//! Two writers of one note: both only added at the end, or both changed different lines of the
//! same base. Anything else is a conflict copy. By line, over the base `sync.db` holds.

/// `first` is the version the log took first. Two additions that each start a new line follow
/// `base` in that order; otherwise a line based three way merge, `None` when it conflicts.
pub fn merge(base: &str, first: &str, second: &str) -> Option<String> {
    let _ = (base, first, second);
    todo!("Task 15")
}
