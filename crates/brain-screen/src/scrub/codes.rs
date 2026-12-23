//! A one time code: four to eight digits, or two groups of three, that a code word announces.

use std::ops::Range;

use super::{BLANK, CODE, Span, byte_runs, inline_space};

const CODE_WORDS: &[&str] = &["code", "otp", "passcode", "pin", "2fa", "mfa", "password"];

fn code_word(w: &str) -> bool {
    CODE_WORDS.iter().any(|k| w.eq_ignore_ascii_case(k))
}

fn mentions_code<'a>(words: impl Iterator<Item = &'a str>) -> bool {
    words.filter(|w| !w.is_empty()).take(6).any(code_word)
}

/// Whether one of the six words before a code is a code word. A run glued to a blanked address,
/// its head as `admin:pw@jdbc:`, spends none of the six, though a code word in it still counts.
fn announced(before: &str) -> bool {
    let mut left = 6;
    for chunk in before.rsplit(char::is_whitespace) {
        let mut words = chunk
            .rsplit(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty());
        if chunk.contains(BLANK) {
            if words.any(code_word) {
                return true;
            }
            continue;
        }
        for w in words {
            if left == 0 {
                return false;
            }
            left -= 1;
            if code_word(w) {
                return true;
            }
        }
    }
    false
}

fn standalone(b: &[u8], run: &Range<usize>) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let decimal = |sep: Option<&u8>, digit: Option<&u8>| {
        matches!(sep, Some(b'.' | b',')) && digit.is_some_and(u8::is_ascii_digit)
    };
    let before = run.start.checked_sub(1).map(|i| b[i]);
    let after = b.get(run.end).copied();
    !before.is_some_and(word)
        && !after.is_some_and(word)
        && !decimal(
            before.as_ref(),
            run.start.checked_sub(2).and_then(|i| b.get(i)),
        )
        && !decimal(after.as_ref(), b.get(run.end + 1))
}

pub(super) fn codes(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let runs = byte_runs(b, |c| c.is_ascii_digit());
    // `482 913` and `482-913` are one code in two groups. So `Code review: 120-150 lines`
    // loses its range: an accepted cost, as a narrower reading would print a code.
    let joined = |a: &Range<usize>, n: &Range<usize>| {
        let mut gap = s[a.end..n.start].chars();
        a.len() == 3
            && n.len() == 3
            && gap.next().is_some_and(|c| c == '-' || inline_space(c))
            && gap.next().is_none()
    };
    // A chain of groups is read for a code word from its first group.
    let mut chain = 0;
    let mut k = 0;
    while k < runs.len() {
        let mut run = runs[k].clone();
        if k == 0 || !joined(&runs[k - 1], &run) {
            chain = run.start;
        }
        k += 1;
        let grouped = runs.get(k).filter(|n| joined(&run, n));
        // Every start is tried, so a number before a code cannot take its first group and leave
        // the rest: the spans overlap and the merge hides them all.
        if let Some(next) = grouped {
            run = run.start..next.end;
        }
        if !(grouped.is_some() || (4..=8).contains(&run.len())) || !standalone(b, &run) {
            continue;
        }
        let line_start = s[..run.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = s[run.end..].find('\n').map_or(s.len(), |i| run.end + i);
        let after =
            s[run.end..line_end].trim_start_matches(|c: char| inline_space(c) || c == BLANK);
        let announced = announced(&s[line_start..chain]);
        let followed = after.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("is"))
            && after[2..].chars().next().is_some_and(inline_space)
            && mentions_code(after.split(|c: char| !c.is_alphanumeric()));
        if announced || followed {
            spans.push((run, CODE));
        }
    }
}
