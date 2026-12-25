//! Percent escapes, as a web address writes its bytes.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::fold::{bytes, decode, without_marks, without_nul};

/// One byte as a percent escape. A macro, so the pattern of every byte escape is built from it.
macro_rules! percent {
    () => {
        "%([0-9a-fA-F]{2})"
    };
}
pub(crate) use percent;

/// A run of percent escapes.
static RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(concat!("(?:", percent!(), ")+")).expect("a fixed pattern"));

/// What a byte that is part of no UTF-8 character is read as. An address leaves it open, so each
/// is tried.
#[derive(Clone, Copy)]
enum Stray {
    /// The Latin-1 character, as in the rest of a text.
    Latin1,
    /// A space, between the parts of a name.
    Gap,
    /// As written, such as the start of a name right behind a percent sign.
    Written,
    /// As `Latin1`, but `FE` and `FF`, which Latin-1 text hardly holds, as spaces.
    HighGap,
}

fn read(run: &[u8], stray: Stray) -> String {
    let mut out = String::new();
    for chunk in run.utf8_chunks() {
        out.push_str(chunk.valid());
        for &byte in chunk.invalid() {
            match stray {
                Stray::Gap => out.push(' '),
                Stray::Written => out.push_str(&format!("%{byte:02X}")),
                Stray::HighGap if byte >= 0xfe => out.push(' '),
                Stray::Latin1 | Stray::HighGap => out.push_str(&decode(&[byte])),
            }
        }
    }
    out
}

fn keep(out: &mut Vec<Vec<String>>, lines: Vec<String>) {
    if !out.contains(&lines) {
        out.push(lines);
    }
}

/// Keeps the lines after each of up to `left` readings of their percent escapes.
fn rounds(lines: &[String], left: usize, stray: Stray, out: &mut Vec<Vec<String>>) {
    if left == 0 || !lines.iter().any(|line| RUN.is_match(line)) {
        return;
    }
    let write_out = |run: &Captures| read(&bytes(&run[0]), stray);
    let read: Vec<String> = lines
        .iter()
        .map(|line| RUN.replace_all(line, write_out).into_owned())
        .collect();
    // A NUL read here parts two words in one reading and is gone from the other, where it may
    // stand inside the next escape.
    let stripped = without_marks(without_nul(read.clone()));
    if stripped != read {
        rounds(&stripped, left - 1, stray, out);
    }
    rounds(&read, left - 1, stray, out);
    keep(out, read);
    keep(out, stripped);
}

/// The readings of percent escapes up to three times, an address inside an address being written
/// so. `untouched` are readings with their other escapes written out or not, and no percent one.
pub(crate) fn deeper(untouched: impl IntoIterator<Item = Vec<String>>) -> Vec<Vec<String>> {
    let mut bases = Vec::new();
    for base in untouched {
        keep(&mut bases, without_marks(without_nul(base.clone())));
        keep(&mut bases, base);
    }
    let mut out = Vec::new();
    for base in &bases {
        for stray in [Stray::Latin1, Stray::Gap, Stray::Written, Stray::HighGap] {
            rounds(base, 3, stray, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::find::Edge;
    use crate::find::tests::assert_in;

    #[test]
    fn a_name_in_a_web_address_is_matched() {
        let list = "Zorblat Widgets\nQ.V.\nCr\u{e8}me Brillo\nDeca Voss\nGro\u{df} Tine";
        for edge in [Edge::Word, Edge::Inside] {
            assert_in(
                list,
                edge,
                &[
                    "https:example.com?q=1&query=Zorblat%20Widgets",
                    "q=zorblat+widgets",
                    "q=zorblat%2Dwidgets",
                    "q=zorblat%5fwidgets",
                    "to=%2Fa%3Fq%3Dzorblat%2520widgets",
                    "q=zorblat%252520widgets",
                    "body=zorblat%0D%0Awidgets",
                    "q=%7Aorblat%20widget%73",
                    "q=CR%C3%88ME%20brillo",
                    "q=zorblat%FF%20widgets",
                    "q=zorblat%2525FF%252520widgets",
                    "q=Q%20V",
                    "100%Deca Voss",
                    "q=5%25Deca%20Voss",
                    "q=cr%E8me%20brillo",
                    "q=cr%2525E8me%2520brillo",
                    "q=zorb%00lat%20widgets",
                    "q=zorb%2500lat%2520widgets",
                    "q=a%2500zorblat%2520widgets",
                    "q=a%252500zorblat%252520widgets",
                    "100%Deca%20Voss",
                    "q=5%25Deca%2520Voss",
                    "q=cr%E8me%FF%20brillo",
                    "q=Q%2500V",
                    "q=zorblat%CE%20widgets",
                    "q=gro%C3%9F%FF%20tine",
                    r"a\u0000Zorblat%2520Widgets",
                    r"to=zorblat\u00252520widgets",
                ],
                &[
                    "q=zorblat%20and%20widgets",
                    "q=zorblat%61widgets",
                    "q=zorblat%25252520widgets",
                    "50% of 0%25 %zz %",
                ],
            );
        }
    }

    fn assert_hits(list: &str, hit: &[&str]) {
        for edge in [Edge::Word, Edge::Inside] {
            assert_in(list, edge, hit, &[]);
        }
    }

    #[test]
    fn a_stray_percent_byte_beside_another_escape_hides_no_name() {
        assert_hits(
            "Zorblat Widgets",
            &[
                r"to=zorblat\u0025FF%20widgets",
                "to=zorblat&#37;FF%20widgets",
                r"a\u0000Zorblat%25FF%2520Widgets",
                r"Z\u006frblat%FF%20Widgets",
                "q=zorblat%FF&amp;widgets",
            ],
        );
        assert_hits("Cr\u{e8}me Brillo", &["cr%E8me%FF&nbsp;brillo"]);
        assert_hits("Deca Voss", &[r"to=5\u0025Deca%20Voss"]);
    }

    #[test]
    fn a_nul_byte_parts_words_in_a_deeper_reading() {
        assert_hits(
            "Zorblat Widgets",
            &[
                "a\0Zorblat%2520Widgets",
                "a\0Zorblat%FF%20Widgets",
                "Zorblat%2520Widgets\0x",
            ],
        );
    }

    #[test]
    fn an_escaped_nul_inside_a_percent_escape_hides_no_name() {
        assert_hits(
            "Zorblat Widgets",
            &[
                "zorblat%25%0020widgets",
                "z%25%006frblat%20widgets",
                r"zorblat%25\u000020widgets",
                r"zorblat%2\u0000520widgets",
            ],
        );
    }

    #[test]
    fn a_doubled_backslash_is_read_beside_a_deeper_percent_escape() {
        assert_hits("Tr\u{e9}blat Widgets", &[r"C:\\tr\u00e9blat%2520widgets"]);
    }
}
