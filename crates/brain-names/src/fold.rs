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

/// One byte as a percent escape. A macro, so `BYTE` can be built from it.
macro_rules! percent {
    () => {
        "%([0-9a-fA-F]{2})"
    };
}

/// One byte written as an escape: hex, octal or percent.
const BYTE: &str = concat!(r"\\x([0-9a-fA-F]{2})|\\([0-3][0-7]{2})|", percent!());

static BYTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(BYTE).expect("a fixed pattern"));

static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        &[
            // A surrogate pair, then one `\u` alone.
            r"\\u([dD][89abAB][0-9a-fA-F]{2})\\u([dD][c-fC-F][0-9a-fA-F]{2})",
            r"\\u([0-9a-fA-F]{4})",
            r"\\u\{([0-9a-fA-F]{1,6})\}",
            r"\\U([0-9a-fA-F]{8})",
            r"&#([0-9]+);",
            r"&#[xX]([0-9a-fA-F]+);",
            r"&(shy|zwnj|zwj|nbsp|amp|apos);",
            r"\\([nrt/])",
            &format!("((?:{BYTE})+)"),
            // An octal escape of one or two digits as `printf` writes it, after those of three,
            // which start the same: a NUL or a control sign.
            r"\\(?<short>0[0-7]?)",
        ]
        .join("|"),
    )
    .expect("a fixed pattern")
});

/// A run of percent escapes, as a web address writes its bytes.
static PERCENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(concat!("(?:", percent!(), ")+")).expect("a fixed pattern"));

/// `ESCAPE`, with two backslashes read as the one they write. It reads `\\u006f` as text, so it is a
/// reading beside the other, not in its place.
static PAIRED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\\\\|{}", ESCAPE.as_str())).expect("a fixed pattern"));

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

/// Composed, compatibility, and compatibility with its signs kept. None is enough alone.
const FORMS: [fn(&str) -> String; 3] = [|t| t.nfd().collect(), |t| t.nfkd().collect(), plain];

/// `text` in one of `FORMS`, without what does not show and without accents, in lower case.
fn fold(text: &str, form: fn(&str) -> String) -> String {
    fold_as(text, form, false)
}

fn fold_as(text: &str, form: fn(&str) -> String, keep_accents: bool) -> String {
    let shown = UNSEEN.replace_all(text, "");
    let mut drops = false;
    let lower: String = form(&shown)
        .chars()
        .filter(|&c| {
            if is_combining_mark(c) {
                return keep_accents || !drops;
            }
            drops = ACCENTED.is_match(c.encode_utf8(&mut [0; 4]));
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
    if &found[0] == r"\\" {
        return r"\".to_string();
    }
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

/// A list entry folded as a text is, in every form, with no escape written out.
pub(crate) fn fold_str(entry: &str) -> [String; 3] {
    FORMS.map(|form| fold(entry, form))
}

/// The compatibility form of `entry` folded, with every accent kept.
pub(crate) fn fold_compatible_keeping_accents(entry: &str) -> String {
    fold_as(entry, FORMS[1], true)
}

/// The lines of `bytes`, decoded.
fn lines_of(bytes: &[u8]) -> Vec<String> {
    bytes.split(|&b| b == b'\n').map(decode).collect()
}

/// The lines after each of up to `rounds` more readings of their percent escapes, an address inside
/// an address being written so. With `apart`, a byte that is not UTF-8 is a space, not the Latin-1
/// letter that would run on into the word beside it.
fn percent_rounds(lines: &[String], rounds: usize, apart: bool) -> Vec<Vec<String>> {
    let read = |run: &Captures| {
        let bytes = bytes(&run[0]);
        if apart {
            String::from_utf8_lossy(&bytes).replace('\u{fffd}', " ")
        } else {
            decode(&bytes)
        }
    };
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut from = lines.to_vec();
    for _ in 0..rounds {
        if !from.iter().any(|line| PERCENT.is_match(line)) {
            break;
        }
        for line in &mut from {
            *line = PERCENT.replace_all(line, read).into_owned();
        }
        // A NUL read here parts two words in one reading and is gone from the other.
        out.push(from.clone());
        out.push(without_nul(from.clone()));
    }
    out
}

/// The lines with their escapes written out once, as `escape` finds them.
fn unescaped(lines: &[String], escape: &Regex) -> Vec<String> {
    let write_out = |line: &String| escape.replace_all(line, written_out).into_owned();
    lines.iter().map(write_out).collect()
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

/// Every way `text` is read: as written and with its escapes written out once, percent escapes up
/// to three times, with and without NUL bytes, escaped ones too, in every form. Each character keeps the number of the line it was
/// written on, so an escaped line break adds none.
pub(crate) fn variants(text: &[u8]) -> Vec<Folded> {
    // The reading without NUL bytes is how UTF-16 is read, so its byte order mark goes too, or the
    // mark's two bytes are letters that run on into the first word.
    let unmarked = text
        .strip_prefix(b"\xff\xfe")
        .or_else(|| text.strip_prefix(b"\xfe\xff"))
        .unwrap_or(text);
    let written = lines_of(text);
    // With no NUL byte and no mark, the bare reading is the written one.
    let differs = unmarked.len() < text.len() || text.contains(&0);
    let bare = differs.then(|| without_nul(lines_of(unmarked)));
    let written_out = unescaped(&written, &ESCAPE);
    let bare_out = bare.as_deref().map(|lines| unescaped(lines, &ESCAPE));
    let of_nul = bare_out.clone().unwrap_or_else(|| written_out.clone());
    let barer_out = without_marks(without_nul(of_nul));
    let plainest = bare.as_ref().unwrap_or(&written);
    let paired = plainest
        .iter()
        .any(|line| line.contains(r"\\"))
        .then(|| without_marks(without_nul(unescaped(plainest, &PAIRED))));
    // `barer_out` has read the percent escapes once, and `plainest` not at all.
    let deeper = percent_rounds(&barer_out, 2, false);
    let apart = percent_rounds(plainest, 3, true);
    let mut distinct: Vec<Vec<String>> = Vec::new();
    let readings = [
        Some(written),
        Some(written_out),
        bare,
        bare_out,
        Some(barer_out),
        paired,
    ];
    for reading in readings.into_iter().flatten().chain(deeper).chain(apart) {
        // Most texts read the same every way, and folding is what costs.
        if !distinct.contains(&reading) {
            distinct.push(reading);
        }
    }
    let mut out: Vec<Folded> = Vec::new();
    for reading in &distinct {
        for form in FORMS {
            let mut folded = Folded {
                chars: Vec::new(),
                lines: Vec::new(),
            };
            for (number, line) in (1..).zip(reading) {
                if number > 1 {
                    folded.push('\n', number - 1);
                }
                for c in fold(line, form).chars() {
                    folded.push(c, number);
                }
            }
            if !out.contains(&folded) {
                out.push(folded);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(bytes: &[u8]) -> Vec<String> {
        variants(bytes)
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
            ("zorb&nbsp;sons", "zorb\u{a0}sons"),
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

    /// As a JSON encoder writes a Windows path: the second backslash starts no escape of its own.
    #[test]
    fn a_doubled_backslash_is_also_read_as_one() {
        let written = r"C:\\lists\\tr\u00e9blat";
        assert_variant(written.as_bytes(), "c:\\lists\\treblat");
        let wide: Vec<u8> = written.bytes().flat_map(|b| [b, 0]).collect();
        assert_variant(&wide, "c:\\lists\\treblat");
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
            let found = variants(text);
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
    fn every_form_is_given_and_equal_ones_once() {
        assert_eq!(texts(b"Zorblat"), ["zorblat"]);
        let sign = "Zorblat\u{2122}".as_bytes();
        assert_eq!(texts(sign), ["zorblat\u{2122}", "zorblattm"]);
        let both = "\u{ff3a}orb\u{2122}".as_bytes();
        assert_eq!(
            texts(both),
            ["\u{ff5a}orb\u{2122}", "zorbtm", "zorb\u{2122}"]
        );
    }

    #[test]
    fn a_final_sigma_is_a_sigma() {
        assert_variant("\u{39f}\u{3a3}".as_bytes(), "\u{3bf}\u{3c3}");
        assert_variant("\u{3bf}\u{3c2}".as_bytes(), "\u{3bf}\u{3c3}");
    }
}
