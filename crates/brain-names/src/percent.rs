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

/// The lines after each of up to `rounds` readings of their percent escapes.
fn rounds(lines: &[String], rounds: usize, stray: Stray) -> Vec<Vec<String>> {
    let write_out = |run: &Captures| read(&bytes(&run[0]), stray);
    let mut out = Vec::new();
    let mut from = lines.to_vec();
    for _ in 0..rounds {
        if !from.iter().any(|line| RUN.is_match(line)) {
            break;
        }
        for line in &mut from {
            *line = RUN.replace_all(line, write_out).into_owned();
        }
        // A NUL read here parts two words in one reading and is gone from the other.
        out.push(from.clone());
        out.push(without_marks(without_nul(from.clone())));
    }
    out
}

/// The readings of percent escapes beyond the first: an address inside an address is written with
/// up to three. `once` has its escapes written out once, `written` none.
pub(crate) fn deeper(once: &[String], written: &[String]) -> Vec<Vec<String>> {
    let mut out = rounds(once, 2, Stray::Latin1);
    for stray in [Stray::Gap, Stray::Written, Stray::HighGap] {
        out.extend(rounds(written, 3, stray));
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
}
