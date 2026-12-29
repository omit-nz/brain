//! A `names_lists` file, matched as 0.13.0 matched it as well as by the rule of this crate, so a
//! post that release refused is still refused. `matcher`, `pattern_of` and `seen` are its code.

use regex::{Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization;

use crate::find::Edge;
use crate::fold::{Folded, UNSEEN, variants};
use crate::list::{Names, Unusable};
use crate::sources::not_a_stand_in;
use crate::{SEPARATOR, SEPARATORS};

/// What may stand against either end of a name: nothing that carries a word on.
const EDGE: &str = r"[^\p{L}\p{N}\p{M}]";
/// Room for a compiled list of some thousands of names.
const PATTERN_BYTES: usize = 1 << 28;
/// Why a list that cannot be read, or gives no name, cannot be used.
pub const UNREAD: &str = "is missing, empty or unreadable";

/// The parts of one post, read once for every list.
pub struct Said {
    seen: Vec<String>,
    folded: Vec<Folded>,
}

impl Said {
    /// Each part is read on its own, so no name runs from one into the next.
    pub fn new(parts: &[&str]) -> Result<Said, &'static str> {
        let mut folded = Vec::new();
        for part in parts {
            folded.extend(variants(part.as_bytes())?);
        }
        let seen = parts.iter().flat_map(|part| seen(part)).collect();
        Ok(Said { seen, folded })
    }

    /// Whether any part holds a name of `names` as whole words.
    pub fn holds(&self, names: &Names) -> bool {
        names.any_reads(&self.folded, Edge::Word)
    }
}

/// One `names_lists` file, at whole words.
pub struct Listed {
    old: Regex,
    /// None for a list whose every line the newer rule skips, such as `#` lines alone.
    new: Option<Names>,
}

impl Listed {
    pub fn from_list(text: &str) -> Result<Listed, &'static str> {
        not_a_stand_in(text)?;
        let old = matcher(text)?;
        let new = match Names::from_list(text) {
            Ok(names) => Some(names),
            Err(Unusable::NoEntry) => None,
            Err(Unusable::Nul) => return Err(UNREAD),
        };
        Ok(Listed { old, new })
    }

    pub fn is_in(&self, said: &Said) -> bool {
        said.seen.iter().any(|s| self.old.is_match(s))
            || self.new.as_ref().is_some_and(|names| said.holds(names))
    }
}

/// `text` as a reader sees it, without what does not show, in both normal forms: the composed
/// one, and the one that also turns look-alike letters into plain ones. Neither is enough alone,
/// since a sign such as a trade mark turns into letters that run on from the name.
fn seen(text: &str) -> [String; 2] {
    let shown = UNSEEN.replace_all(text, "");
    [shown.nfc().collect(), shown.nfkc().collect()]
}

/// One name as a pattern, its parts joined by any separators or by nothing. A name of two single
/// letters needs one between them, or "I.T." would be the word "it". None for a line of
/// separators alone.
fn pattern_of(line: &str) -> Option<String> {
    let parts: Vec<&str> = SEPARATORS.split(line).filter(|p| !p.is_empty()).collect();
    let initials = parts.len() == 2 && parts.iter().all(|p| p.chars().count() == 1);
    let join = format!("{SEPARATOR}{}", if initials { "+" } else { "*" });
    let parts: Vec<String> = parts.iter().map(|p| regex::escape(p)).collect();
    (!parts.is_empty()).then(|| parts.join(&join))
}

/// Every name of one list as one pattern. A name matches as a whole word in any case.
fn matcher(list: &str) -> Result<Regex, &'static str> {
    let mut names: Vec<String> = list
        .lines()
        .flat_map(seen)
        .filter_map(|line| pattern_of(&line))
        .collect();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err(UNREAD);
    }
    RegexBuilder::new(&format!(
        r"(?i)(?:\A|{EDGE})(?:{})(?:\z|{EDGE})",
        names.join("|")
    ))
    .size_limit(PATTERN_BYTES)
    .build()
    .map_err(|_| "holds more names than brain can match")
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Fixture {
        names: Vec<String>,
        #[serde(rename = "match")]
        hit: Vec<String>,
        miss: Vec<String>,
    }

    fn listed(list: &str) -> Listed {
        Listed::from_list(list).expect("a usable list")
    }

    fn hits(list: &str, text: &str) -> bool {
        listed(list).is_in(&Said::new(&[text]).expect("a short post"))
    }

    fn unusable(list: &str) -> Option<&'static str> {
        Listed::from_list(list).err()
    }

    #[test]
    fn the_matcher_gives_the_fixtures_answers() {
        let f: Fixture =
            serde_json::from_str(include_str!("../tests/fixtures/client-names.json")).unwrap();
        let list = f.names.join("\r\n");
        for text in &f.hit {
            assert!(hits(&list, text), "should match {text:?}");
        }
        for text in &f.miss {
            assert!(!hits(&list, text), "should not match {text:?}");
        }
    }

    #[test]
    fn the_matcher_reads_past_what_the_eye_does() {
        let list = "acme widgets\n---\n";
        for text in [
            "ac\u{200b}me widgets",
            "acme\u{2011}widgets",
            "acme\u{2013}widgets",
            "acme\u{2212}widgets",
            "acme\u{1}widgets",
            "acme\nwidgets",
        ] {
            assert!(hits(list, text), "should match {text:?}");
        }
        for text in [
            "acme.widgets",
            "acme/widgets",
            "\u{ff21}\u{ff43}\u{ff4d}\u{ff45} widgets",
        ] {
            assert!(hits(list, text), "should match {text:?}");
        }
        assert!(hits("acme widgets", "acme+widgets"));
        // A sign that turns into letters in one normal form does not carry the name's word on.
        for text in [
            "Zorblat\u{2122} order",
            "Zorblat\u{2120}",
            "\u{b4}Zorblat\u{b4}",
            "\u{a8}zorblat",
        ] {
            assert!(hits("Zorblat", text), "should match {text:?}");
        }
        // Single letters are one name only with something between them, or "I.T." is "it".
        assert!(hits("I.T.", "ask I.T today"));
        assert!(!hits("I.T.", "leave it there"));
        assert!(hits("J.S. Holdings", "for JS Holdings"));
        assert!(hits("I.B.M.", "IBM rang"));
        assert!(hits("Acme Co.", "for acme co today"));
        assert!(hits("O'Brien", "O\u{2019}Brien rang"));
        assert!(hits("O'Brien", "obrien.md"));
        // A vowel sign belongs to its word, so the name is not whole inside a longer one.
        assert!(!hits(
            "\u{0930}\u{093e}\u{092e}",
            "\u{0930}\u{093e}\u{092e}\u{0940}"
        ));
        // A line of punctuation alone is no name.
        assert!(!hits(list, "a rule\n---\nand more"));
        assert!(unusable("---\n \n").is_some());
    }

    #[test]
    fn a_long_list_is_still_matched() {
        let list: String = (0..3000)
            .map(|n| format!("alpha{n} beta{n} gamma{n} delta{n}\n"))
            .collect();
        assert!(hits(&list, "alpha2999 beta2999 gamma2999 delta2999"));
    }

    #[test]
    fn a_names_list_refuses_what_the_last_release_refused() {
        // A comment to the newer rule, a name to 0.13.0, alone or beside another.
        assert!(hits("#Zorb", "see #zorb"));
        assert!(hits("#Zorb\nQuillon", "see #zorb"));
        // A sign to the newer rule, the letters it spells to 0.13.0.
        assert!(hits("No 5", "\u{2116} 5"));
        assert!(hits("\u{2116} 5", "No 5"));
        // The sign is no bullet, or the list would refuse every lone 5.
        assert!(!hits("\u{2116} 5", "a 5"));
        // 0.13.0 split the sign off and refused the bare letter.
        assert!(hits("A+", "a job"));
        for sign in ["\u{2013}", "\u{2014}", "\u{2212}", "\u{2019}"] {
            assert_eq!(
                unusable(sign),
                Some("is missing, empty or unreadable"),
                "{sign:?}"
            );
        }
    }

    #[test]
    fn a_post_too_long_to_read_is_an_error() {
        let long = "a".repeat(crate::MOST_BYTES + 1);
        assert_eq!(Said::new(&["a job", &long]).err(), Some(crate::TOO_LONG));
    }

    #[test]
    fn a_list_holding_a_nul_is_unreadable() {
        assert_eq!(unusable("Zorb\0"), Some("is missing, empty or unreadable"));
    }

    #[test]
    fn a_stored_form_is_no_names_list() {
        assert!(unusable("$ANSIBLE_VAULT;1.1;AES256\n00\n").is_some());
        assert!(unusable("\u{feff}$ANSIBLE_VAULT;1.1;AES256\n00\n").is_some());
    }

    /// The newer rule has no limit, and its answer does not clear the older one's error.
    #[test]
    fn a_list_0_13_0_could_not_compile_is_still_an_error() {
        let long = "ab ".repeat(200_000);
        assert!(Names::from_list(&long).is_ok());
        assert_eq!(
            unusable(&long),
            Some("holds more names than brain can match")
        );
    }

    #[test]
    fn a_post_is_read_part_by_part() {
        let list = listed("Zorb Sons");
        let said = |parts: &[&str]| Said::new(parts).expect("a short post");
        assert!(list.is_in(&said(&["a job", "zorb\\u0020sons"])));
        // No name runs from one part into the next.
        assert!(!list.is_in(&said(&["zorb", "sons"])));
    }
}
