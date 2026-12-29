use std::sync::LazyLock;

use regex::{Captures, Regex};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// What shows nothing or reorders what does, by Unicode's own property and the three
/// interlinear annotation marks it leaves out: the inside of a regex class.
pub const UNSEEN_CLASS: &str = r"\p{Default_Ignorable_Code_Point}\x{fff9}-\x{fffb}";

pub static UNSEEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("[{UNSEEN_CLASS}]")).expect("a fixed pattern"));

/// The letters whose accents a reader types or leaves out. In other scripts a mark is part of the
/// word.
static ACCENTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Latin}\p{Greek}\p{Cyrillic}]").expect("a fixed pattern"));

/// The most bytes of one text that are read. A room post is held to 2 MiB.
pub const MOST_BYTES: usize = 8 << 20;

/// What a longer text is refused with.
pub const TOO_LONG: &str =
    "the text is over 8 MiB, so no name is looked for in it: send it in smaller parts";

/// One byte written as an escape: hex, octal or percent.
const BYTE: &str = r"\\x([0-9a-fA-F]{2})|\\([0-3][0-7]{2})|%([0-9a-fA-F]{2})";

static BYTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(BYTE).expect("a fixed pattern"));

static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        &[
            // A surrogate pair, then one `\u` alone.
            r"\\u([dD][89abAB][0-9a-fA-F]{2})\\u([dD][c-fC-F][0-9a-fA-F]{2})",
            r"\\u([0-9a-fA-F]{4})",
            r"\\u\{([0-9a-fA-F]+)\}",
            r"\\U([0-9a-fA-F]{8})",
            r"&#([0-9]+);",
            r"&#[xX]([0-9a-fA-F]+);",
            r"&(shy|zwnj|zwj|nbsp|amp|apos);",
            r"\\([nrt/])",
            &format!("((?:{BYTE})+)"),
            // Three octal digits over 377 write no byte, and stay as written.
            r"\\[4-7][0-7]{2}",
            // An octal escape of one or two digits, after those of three, which start the same.
            r"\\(?<short>[0-7]{1,2})",
        ]
        .join("|"),
    )
    .expect("a fixed pattern")
});

#[derive(PartialEq)]
pub(crate) struct Folded {
    pub chars: Vec<char>,
    pub lines: Vec<u32>,
}

impl Folded {
    fn push(&mut self, c: char, line: u32) {
        self.chars.push(c);
        self.lines.push(line);
    }
}

/// `text` with look-alikes made plain, bar a sign that would become letters, digits or marks, such
/// as a trade mark: those would run on from a name beside it.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let from = out.len();
        decompose_compatible(c, |part| out.push(part));
        // A mark counts as a letter does: a word holds it, so it would run on from a name too.
        let joins = |part: char| part.is_alphanumeric() || is_combining_mark(part);
        if !c.is_alphanumeric() && out[from..].chars().any(joins) {
            out.truncate(from);
            out.push(c);
        }
    }
    out
}

/// `text` made plain, without what does not show and without accents, in lower case.
fn fold(text: &str) -> String {
    fold_as(text, plain, false)
}

/// `text` in `form`, without what does not show, in lower case, with its accents kept or not.
fn fold_as(text: &str, form: fn(&str) -> String, keep_accents: bool) -> String {
    let shown = UNSEEN.replace_all(text, "");
    // A mark on no letter, such as one after a space or a digit, is dropped too.
    let mut drops = true;
    let lower: String = form(&shown)
        .chars()
        .filter(|&c| {
            if is_combining_mark(c) {
                return keep_accents || !drops;
            }
            drops = !c.is_alphabetic() || ACCENTED.is_match(c.encode_utf8(&mut [0; 4]));
            true
        })
        .nfc()
        .flat_map(char::to_lowercase)
        .map(|c| if c == '\u{3c2}' { '\u{3c3}' } else { c })
        .collect();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        // With accents kept, a letter is only the same as itself in another case or form.
        match plain_letter(c).filter(|_| !keep_accents) {
            Some(plain) => out.push_str(plain),
            None => out.push(c),
        }
    }
    out
}

/// A lower case letter that has no accent to drop, as a reader without its key types it: stroke
/// letters, ligatures and sharp s. brain's people names are matched by this table too.
pub fn plain_letter(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{f8}' => "o",
        '\u{142}' => "l",
        '\u{111}' | '\u{f0}' => "d",
        '\u{e6}' => "ae",
        '\u{153}' => "oe",
        '\u{fe}' => "th",
        '\u{127}' => "h",
        '\u{167}' => "t",
        '\u{131}' => "i",
        '\u{df}' => "ss",
        _ => return None,
    })
}

/// Valid UTF-8 as it is, and every other byte as Latin-1.
fn decode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|&b| char::from(b)));
    }
    text
}

/// What one match of `ESCAPE` stands for, or the match itself when it stands for nothing.
fn written_out(found: &Captures) -> String {
    let number = |group: usize, radix| {
        let digits = found.get(group)?;
        u32::from_str_radix(digits.as_str(), radix).ok()
    };
    if let (Some(high), Some(low)) = (number(1, 16), number(2, 16)) {
        let pair = [high as u16, low as u16];
        return char::decode_utf16(pair).filter_map(Result::ok).collect();
    }
    if let Some(sign) = found.get(8).or_else(|| found.get(9)) {
        return match sign.as_str() {
            "shy" => "\u{ad}",
            "zwnj" => "\u{200c}",
            "zwj" => "\u{200d}",
            "nbsp" => "\u{a0}",
            "amp" => "&",
            "apos" => "'",
            "n" => "\n",
            "r" => "\r",
            "t" => "\t",
            _ => "/",
        }
        .to_string();
    }
    if let Some(digits) = found.name("short") {
        let code = u8::from_str_radix(digits.as_str(), 8).unwrap_or_default();
        return char::from(code).to_string();
    }
    if let Some(run) = found.get(10) {
        return decode(&bytes(run.as_str()));
    }
    let code = number(3, 16)
        .or_else(|| number(4, 16))
        .or_else(|| number(5, 16))
        .or_else(|| number(6, 10))
        .or_else(|| number(7, 16));
    code.and_then(char::from_u32)
        .map_or_else(|| found[0].to_string(), String::from)
}

/// The bytes a run of byte escapes writes.
fn bytes(run: &str) -> Vec<u8> {
    BYTES
        .captures_iter(run)
        .filter_map(|byte| {
            let (digits, radix) = match (byte.get(1).or_else(|| byte.get(3)), byte.get(2)) {
                (Some(hex), _) => (hex, 16),
                (None, octal) => (octal?, 8),
            };
            u8::from_str_radix(digits.as_str(), radix).ok()
        })
        .collect()
}

/// A list entry folded as a text is, with no escape written out.
pub(crate) fn fold_str(entry: &str) -> String {
    fold(entry)
}

/// The compatibility form of `entry` folded, with every accent kept.
pub(crate) fn fold_compatible_keeping_accents(entry: &str) -> String {
    fold_as(entry, |text| text.nfkd().collect(), true)
}

/// `entry` made plain as a text is, with every accent kept: a sign that would become letters
/// stays a sign.
pub(crate) fn fold_keeping_accents(entry: &str) -> String {
    fold_as(entry, plain, true)
}

/// The lines of `bytes`, decoded.
fn lines_of(bytes: &[u8]) -> Vec<String> {
    bytes.split(|&b| b == b'\n').map(decode).collect()
}

fn without_nul(mut lines: Vec<String>) -> Vec<String> {
    for line in &mut lines {
        if line.contains('\0') {
            *line = line.replace('\0', "");
        }
    }
    lines
}

/// The lines with a byte order mark that was written as escapes, decoded as Latin-1, made a space.
fn without_marks(mut lines: Vec<String>) -> Vec<String> {
    for line in &mut lines {
        for mark in ["\u{ff}\u{fe}", "\u{fe}\u{ff}"] {
            if line.contains(mark) {
                *line = line.replace(mark, " ");
            }
        }
    }
    lines
}

/// The lines with their escapes written out once, and without NUL bytes or a byte order mark,
/// which is how UTF-16 is read: its mark's two bytes would run on into the first word.
fn decoded(text: &[u8]) -> Vec<String> {
    let unmarked = text
        .strip_prefix(b"\xff\xfe")
        .or_else(|| text.strip_prefix(b"\xfe\xff"))
        .unwrap_or(text);
    let unescaped = without_nul(lines_of(unmarked))
        .iter()
        .map(|line| ESCAPE.replace_all(line, written_out).into_owned())
        .collect();
    without_marks(without_nul(unescaped))
}

/// Each character keeps the number of the line it was written on, so an escaped line break adds
/// none.
fn folded(lines: &[String]) -> Folded {
    let mut folded = Folded {
        chars: Vec::new(),
        lines: Vec::new(),
    };
    for (number, line) in (1..).zip(lines) {
        if number > 1 {
            folded.push('\n', number - 1);
        }
        for c in fold(line).chars() {
            folded.push(c, number);
        }
    }
    folded
}

/// The two ways `text` is read, or the one where they are the same: as written, and decoded. A
/// text over `MOST_BYTES` is not read.
pub(crate) fn variants(text: &[u8]) -> Result<Vec<Folded>, &'static str> {
    if text.len() > MOST_BYTES {
        return Err(TOO_LONG);
    }
    Ok(readings(text))
}

/// `variants` of a text made from one already found short enough, which may run longer.
pub(crate) fn readings(text: &[u8]) -> Vec<Folded> {
    let mut out = vec![folded(&lines_of(text))];
    let second = folded(&decoded(text));
    if second != out[0] {
        out.push(second);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(bytes: &[u8]) -> Vec<String> {
        variants(bytes)
            .expect("a short text")
            .iter()
            .map(|v| v.chars.iter().collect())
            .collect()
    }

    fn assert_variant(bytes: &[u8], want: &str) {
        let found = texts(bytes);
        assert!(
            found.iter().any(|t| t == want),
            "no {want:?} among {found:?}"
        );
    }

    #[test]
    fn letters_with_no_accent_to_drop_are_read_as_plain_letters() {
        assert_variant("S\u{f8}ren".as_bytes(), "soren");
        assert_variant("\u{141}orb".as_bytes(), "lorb");
        assert_variant("Stra\u{df}e".as_bytes(), "strasse");
        assert_variant("STRA\u{1e9e}E".as_bytes(), "strasse");
        assert_variant(
            "\u{c6}\u{152}\u{de}\u{110}\u{d0}\u{126}\u{166}\u{131}".as_bytes(),
            "aeoethddhti",
        );
    }

    #[test]
    fn accents_are_folded_for_latin_greek_and_cyrillic() {
        assert_variant("Zo\u{eb}".as_bytes(), "zoe");
        assert_variant("Zoe\u{308}".as_bytes(), "zoe");
        assert_variant("\u{439}".as_bytes(), "\u{438}");
        assert_variant("\u{3ac}".as_bytes(), "\u{3b1}");
        assert_variant("\u{930}\u{93e}".as_bytes(), "\u{930}\u{93e}");
        // A mark that stays is composed again with its base.
        assert_variant("\u{304b}\u{3099}".as_bytes(), "\u{304c}");
    }

    #[test]
    fn bytes_that_are_not_utf8_are_read_as_latin_1() {
        assert_variant(b"Zo\xebb \xc3\xa9", "zoeb e");
    }

    #[test]
    fn escapes_are_written_out_once() {
        for written in [
            r"Z\u006frblat",
            r"Z\u{6f}rblat",
            r"Z\U0000006Frblat",
            r"Z\x6frblat",
            r"Z\157rblat",
            "Z%6Frblat",
            "Z&#111;rblat",
            "Z&#x6f;rblat",
            "Z&#X6F;rblat",
            "Zor&shy;blat",
        ] {
            assert_variant(written.as_bytes(), "zorblat");
        }
        assert_variant(br"\\u006f", r"\o");
        assert!(!texts(br"\\u006f").contains(&"o".to_string()));
        // What only looks like one stays as written.
        for written in [r"\u00g1", r"\u{110000}", r"\400", "%2", "&#xfffffffff;"] {
            assert_eq!(texts(written.as_bytes()), [written]);
        }
    }

    #[test]
    fn the_other_escapes_are_written_out() {
        for (written, meant) in [
            ("zor&zwnj;blat", "zorblat"),
            ("zor&zwj;blat", "zorblat"),
            ("zorb&nbsp;sons", "zorb sons"),
            (r"zorb\rsons", "zorb\rsons"),
            (r"zorb\tsons", "zorb\tsons"),
            (r"zorb\nsons", "zorb\nsons"),
            ("zorb &amp; sons", "zorb & sons"),
            ("o&apos;zorb", "o'zorb"),
            (r"zorb\/sons", "zorb/sons"),
        ] {
            assert_variant(written.as_bytes(), meant);
        }
    }

    #[test]
    fn a_surrogate_pair_and_a_byte_run_join() {
        assert_variant(br"\ud835\udc33", "z");
        assert_variant(br"\xc3\xa9", "e");
        assert_variant(br"%C3\251", "e");
        // Half a pair is no character.
        assert_eq!(texts(br"\ud835 \udc33"), [r"\ud835 \udc33"]);
    }

    #[test]
    fn nul_bytes_are_also_removed() {
        assert_variant(b"z\0o\0r\0", "zor");
        // Also read with them, or one that parts two words joins them.
        assert_variant(b"a\0zor", "a\0zor");
        // As written, a byte order mark is two bytes like any other.
        assert_variant(b"\xff\xfez\0", "ythz\0");
        // UTF-16, its escapes written out too.
        assert_variant(b"&\0a\0m\0p\0;\0", "&");
    }

    #[test]
    fn a_written_line_break_does_not_move_line_numbers() {
        let lines = |text: &[u8], want: &str| {
            let found = variants(text).expect("a short text");
            let v = found
                .iter()
                .find(|v| v.chars.iter().collect::<String>() == want)
                .unwrap_or_else(|| panic!("no {want:?} among {:?}", texts(text)));
            v.lines.clone()
        };
        assert_eq!(lines(b"a\\nb\nc", "a\nb\nc"), [1, 1, 1, 1, 2]);
        assert_eq!(lines(b"a\\nb\nc", "a\\nb\nc"), [1, 1, 1, 1, 1, 2]);
    }

    #[test]
    fn what_does_not_show_is_dropped() {
        assert_variant("Zor\u{200b}bl\u{fffa}at".as_bytes(), "zorblat");
    }

    #[test]
    fn a_text_is_read_in_one_form_and_once_where_it_decodes_to_itself() {
        assert_eq!(texts(b"Zorblat"), ["zorblat"]);
        // A look-alike is made plain, and a sign that spells letters stays a sign.
        let both = "\u{ff3a}orb\u{2122}".as_bytes();
        assert_eq!(texts(both), ["zorb\u{2122}"]);
        assert_eq!(texts(br"Z\u006frblat"), [r"z\u006frblat", "zorblat"]);
    }

    /// Never more than two readings, whatever a text is written with.
    #[test]
    fn a_text_is_read_two_ways_at_most() {
        let text = b"\xff\xfea\0 \\\\t \\u0000 %00 %FF &#8482; \xef\xbd\x9a";
        assert_eq!(texts(text).len(), 2);
    }

    #[test]
    fn a_mark_on_no_letter_is_dropped() {
        assert_variant("a \u{301}zorb 1\u{301}".as_bytes(), "a zorb 1");
    }

    #[test]
    fn a_text_over_the_limit_is_not_read() {
        assert!(variants(&vec![b'a'; MOST_BYTES]).is_ok());
        assert_eq!(variants(&vec![b'a'; MOST_BYTES + 1]).err(), Some(TOO_LONG));
    }

    #[test]
    fn a_final_sigma_is_a_sigma() {
        assert_variant("\u{39f}\u{3a3}".as_bytes(), "\u{3bf}\u{3c3}");
        assert_variant("\u{3bf}\u{3c2}".as_bytes(), "\u{3bf}\u{3c3}");
    }
}
