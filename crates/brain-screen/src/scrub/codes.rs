//! A one time code: four to eight digits, or two groups of three, that a code word announces.

use std::ops::Range;

use super::{BLANK, CODE, Span, digit_runs};

const CODE_WORDS: &[&str] = &["code", "otp", "passcode", "pin", "2fa", "mfa", "password"];

/// What may join the two groups of a code: a space, a no break or thin space, or a `-`.
const GROUP_GAP: &[char] = &[' ', '-', '\u{a0}', '\u{2009}', '\u{202f}'];

fn mentions_code<'a>(words: impl Iterator<Item = &'a str>) -> bool {
    words
        .filter(|w| !w.is_empty())
        .take(6)
        .any(|w| CODE_WORDS.iter().any(|k| w.eq_ignore_ascii_case(k)))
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
    let not_word = |c: char| !c.is_alphanumeric();
    let runs = digit_runs(b);
    let mut k = 0;
    while k < runs.len() {
        let mut run = runs[k].clone();
        k += 1;
        // `482 913` and `482-913` are one code in two groups. So `Code review: 120-150 lines`
        // loses its range: an accepted cost, as a narrower reading would print a code.
        let grouped = runs.get(k).filter(|n| {
            let mut gap = s[run.end..n.start].chars();
            run.len() == 3
                && n.len() == 3
                && gap.next().is_some_and(|c| GROUP_GAP.contains(&c))
                && gap.next().is_none()
        });
        if let Some(next) = grouped {
            run = run.start..next.end;
            k += 1;
        }
        if !(grouped.is_some() || (4..=8).contains(&run.len())) || !standalone(b, &run) {
            continue;
        }
        let line_start = s[..run.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = s[run.end..].find('\n').map_or(s.len(), |i| run.end + i);
        let after =
            s[run.end..line_end].trim_start_matches(|c: char| c.is_whitespace() || c == BLANK);
        let announced = mentions_code(s[line_start..run.start].rsplit(not_word));
        let followed = after
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("is "))
            && mentions_code(after.split(not_word));
        if announced || followed {
            spans.push((run, CODE));
        }
    }
}
