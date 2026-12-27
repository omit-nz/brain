//! Two writers of one note: both only added at the end, or both changed different lines of the
//! same base. Anything else is a conflict copy. By line, over the base `sync.db` holds, so a merge
//! needs no history from the relay and no change to the wire.

/// `first` is the version the log took first. Two additions that each start a new line follow
/// `base` in that order, with a newline put between them where they would join; otherwise a line
/// based three way merge, `None` when it conflicts. The same three texts give the same answer on
/// every computer.
pub fn merge(base: &str, first: &str, second: &str) -> Option<String> {
    if first == second || second == base {
        return Some(first.to_string());
    }
    if first == base {
        return Some(second.to_string());
    }
    if let (Some(a), Some(b)) = (first.strip_prefix(base), second.strip_prefix(base)) {
        // One already holds what the other added after it: a retried merge, never a line twice.
        if holds(b, a) {
            return Some(second.to_string());
        }
        if holds(a, b) {
            return Some(first.to_string());
        }
        if starts_a_line(base, a) && starts_a_line(base, b) {
            return Some(appended(base, a, b));
        }
    }
    diffy::merge(base, first, second).ok()
}

/// Whether `more` begins with all of `less` as whole lines: `- x10` does not hold `- x1`.
fn holds(more: &str, less: &str) -> bool {
    more.strip_prefix(less).is_some_and(|rest| {
        less.ends_with('\n') || rest.starts_with('\n') || rest.starts_with("\r\n")
    })
}

/// Whether `added`, put after `base`, begins a line of its own.
fn starts_a_line(base: &str, added: &str) -> bool {
    base.is_empty() || base.ends_with('\n') || added.starts_with('\n') || added.starts_with("\r\n")
}

/// `base`, then `a`, then `b`. Where `base` has no final newline each addition carries the one
/// that ends it, and only the first keeps it.
fn appended(base: &str, a: &str, b: &str) -> String {
    let ended = base.is_empty() || base.ends_with('\n');
    let b = if ended {
        b
    } else {
        b.strip_prefix("\r\n")
            .or_else(|| b.strip_prefix('\n'))
            .unwrap_or(b)
    };
    let mut out = String::with_capacity(base.len() + a.len() + b.len() + 1);
    out.push_str(base);
    out.push_str(a);
    if !a.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(b);
    out
}
