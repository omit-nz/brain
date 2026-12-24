use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::SEPARATORS;
use crate::fold::{Folded, variants};
use crate::list::Names;

/// What carries a word on.
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{M}]").expect("a fixed pattern"));

fn is_word(c: char) -> bool {
    WORD.is_match(c.encode_utf8(&mut [0; 4]))
}

/// What a gap between two parts holds so far.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Gap {
    /// Nothing, or joining signs on one line.
    Open,
    /// A line break just passed: a diff's `+` and `-` signs may come next.
    Break,
    /// The start of a line: white space and the signs that start a quoted line alone.
    LineStart,
    /// A line break and joining signs alone.
    Wrapped,
    /// Some other sign, so it stays on one line.
    Signs,
}

impl Gap {
    /// The gap with `c` added, or None where `c` cannot be in it.
    fn over(self, c: char) -> Option<Gap> {
        if is_word(c) {
            return None;
        }
        let breaks = matches!(c, '\n' | '\r');
        let joins = SEPARATORS.is_match(c.encode_utf8(&mut [0; 4]));
        let quotes = c.is_whitespace() || matches!(c, '>' | '#' | '*' | '|');
        match self {
            Gap::Signs => (!breaks).then_some(Gap::Signs),
            _ if breaks => Some(Gap::Break),
            Gap::Break | Gap::LineStart if matches!(c, '+' | '-') => Some(Gap::Break),
            Gap::Break | Gap::LineStart if quotes => Some(Gap::LineStart),
            Gap::Break | Gap::LineStart | Gap::Wrapped => joins.then_some(Gap::Wrapped),
            Gap::Open if joins => Some(Gap::Open),
            Gap::Open => Some(Gap::Signs),
        }
    }
}

/// A node, the gap being walked if any, and the place in the text.
type State = (usize, Option<Gap>, usize);

/// The states walked from the starts of one line.
#[derive(Default)]
struct Walked {
    line: u32,
    states: HashSet<State>,
}

impl Walked {
    /// Whether no earlier start of `line` walked `state`. Starts come in the order of their lines,
    /// so a new line forgets the last one's states and no more than one line's are kept.
    fn is_new(&mut self, state: State, line: u32) -> bool {
        if line != self.line {
            self.line = line;
            // A new set, not a cleared one: clearing costs the room the longest line took.
            self.states = HashSet::new();
        }
        self.states.insert(state)
    }
}

/// Where a name may match: anywhere, also inside a longer word, or as whole words only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Inside,
    Word,
}

impl Names {
    /// The numbers of the lines of `text` on which a name starts, sorted, from 1.
    pub fn find(&self, text: &[u8], edge: Edge) -> Vec<u32> {
        let readings = variants(text);
        let lines: BTreeSet<u32> = readings
            .iter()
            .flat_map(|reading| self.lines_in(reading, edge))
            .collect();
        lines.into_iter().collect()
    }

    /// The line of each place in `reading` where a name starts, found as they are asked for.
    pub(crate) fn lines_in(&self, reading: &Folded, edge: Edge) -> impl Iterator<Item = u32> {
        let mut walked = Walked::default();
        // Passed over before anything is kept: most characters start no entry, and every list
        // walks the whole of a post.
        let first = &self.nodes[0].next;
        let starts = (0..reading.chars.len()).filter(|&at| first.contains_key(&reading.chars[at]));
        // A line is given once, and the rest of it is passed over.
        let mut given = None;
        starts.filter_map(move |start| {
            let bounded = edge == Edge::Inside || start == 0 || !is_word(reading.chars[start - 1]);
            let line = reading.lines[start];
            let found = given != Some(line)
                && bounded
                && self.starts_at(&reading.chars, start, edge, line, &mut walked);
            found.then(|| {
                given = Some(line);
                line
            })
        })
    }

    /// Whether an entry matches `chars` from `start`, on `line`. A state an earlier start of the
    /// same line walked is not walked again: it gave that line, or nothing. So a long run of signs
    /// is walked once, not once from every place in it.
    fn starts_at(
        &self,
        chars: &[char],
        start: usize,
        edge: Edge,
        line: u32,
        walked: &mut Walked,
    ) -> bool {
        let mut stack: Vec<State> = vec![(0, None, start)];
        while let Some(state) = stack.pop() {
            let (at, gap, place) = state;
            let node = &self.nodes[at];
            if node.gapped && !walked.is_new(state, line) {
                continue;
            }
            let c = chars.get(place).copied();
            if node.ends && (edge == Edge::Inside || !c.is_some_and(is_word)) {
                return true;
            }
            if let Some(&to) = c.and_then(|c| node.next.get(&c)) {
                stack.push((to, None, place + 1));
            }
            if let Some(to) = node.join {
                stack.push((to, Some(Gap::Open), place));
            }
            if let Some(to) = node.apart
                && let Some(begun) = c.and_then(|c| Gap::Open.over(c))
            {
                stack.push((to, Some(begun), place + 1));
            }
            if let Some(longer) = gap.zip(c).and_then(|(gap, c)| gap.over(c)) {
                stack.push((at, Some(longer), place + 1));
            }
        }
        false
    }

    pub fn is_in(&self, text: &[u8], edge: Edge) -> bool {
        self.is_in_any(&variants(text), edge)
    }

    /// Whether a name is in any of `readings`.
    pub(crate) fn is_in_any(&self, readings: &[Folded], edge: Edge) -> bool {
        readings
            .iter()
            .any(|reading| self.lines_in(reading, edge).next().is_some())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    pub(crate) fn names(list: &str) -> Names {
        Names::from_list(list).expect("a usable list")
    }

    #[track_caller]
    pub(crate) fn assert_in(list: &str, edge: Edge, hit: &[&str], miss: &[&str]) {
        let names = names(list);
        for text in hit {
            assert!(names.is_in(text.as_bytes(), edge), "should match {text:?}");
        }
        for text in miss {
            assert!(
                !names.is_in(text.as_bytes(), edge),
                "should not match {text:?}"
            );
        }
    }

    /// Far above what a walk here takes, so a loaded machine stays under it, and far under what one
    /// that grows with the square of its input takes.
    const SLOW: Duration = Duration::from_secs(60);

    #[track_caller]
    fn assert_quick(walks: impl FnOnce()) {
        let began = Instant::now();
        walks();
        assert!(began.elapsed() < SLOW, "{:?}", began.elapsed());
    }

    #[test]
    fn a_name_in_a_web_address_is_matched() {
        let list = "Zorblat Widgets\nQ.V.\nCr\u{e8}me Brillo\nDeca Voss";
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

    #[test]
    fn a_name_wrapped_in_quoted_lines_is_matched() {
        assert_in(
            "Zorblat Widgets",
            Edge::Word,
            &[
                "> the Zorblat\n> Widgets job",
                "# Zorblat\n# Widgets",
                "* Zorblat\r\n* Widgets",
                "| Zorblat\n| Widgets",
                ">> Zorblat\n>> Widgets",
                "> Zorblat\n> - Widgets",
                "+# the Zorblat\n+# Widgets job",
                "+> Zorblat\n+> Widgets",
                "-# Zorblat\n-# Widgets",
                "Zorblat\n-> Widgets",
                "++# Zorblat\n++# Widgets",
                "Zorblat\n--> Widgets",
                " +# Zorblat\n +# Widgets",
                "Zorblat\n -> Widgets",
                "> +# Zorblat\n> +# Widgets",
            ],
            &[
                "\"Zorblat\",\n\"Widgets\"",
                "Zorblat |\nWidgets",
                "Zorblat\n.> Widgets",
            ],
        );
    }

    #[test]
    fn parts_join_by_nothing_or_any_signs() {
        assert_in(
            "Acme Widgets",
            Edge::Word,
            &[
                "acmewidgets",
                "acme & | widgets",
                "acme_widgets",
                "ACME\"widgets",
            ],
            &["acme and widgets", "acme 2 widgets", "widgets acme"],
        );
    }

    #[test]
    fn a_name_wraps_over_lines_only_across_the_joining_signs() {
        let names = names("Acme Widgets");
        for text in [
            "acme -\nwidgets",
            "acme \n widgets",
            "acme\r\n-widgets",
            "acme\n\n.widgets",
        ] {
            assert_eq!(
                names.find(text.as_bytes(), Edge::Inside),
                [1],
                "should match {text:?}"
            );
        }
        for text in [
            "\"acme\",\n\"widgets\"",
            "acme,\nwidgets",
            "acme\n,widgets",
            "acme\r\"widgets",
            "acme\"\rwidgets",
        ] {
            assert!(
                names.find(text.as_bytes(), Edge::Inside).is_empty(),
                "should not match {text:?}"
            );
        }
    }

    #[test]
    fn inside_matches_in_a_longer_word_and_word_does_not() {
        assert_in("Zorb", Edge::Inside, &["azorbs", "a zorb."], &[]);
        assert_in(
            "Zorb",
            Edge::Word,
            &["a zorb.", "zorb"],
            &["azorbs", "azorb", "zorbs", "2zorb"],
        );
        // A vowel sign belongs to its word, so the name is not whole inside a longer one.
        assert_in(
            "\u{930}\u{93e}\u{92e}",
            Edge::Word,
            &["\u{930}\u{93e}\u{92e}"],
            &["\u{930}\u{93e}\u{92e}\u{940}"],
        );
        // Whatever the entry itself starts with.
        assert_in("(Zorb)", Edge::Word, &["(zorb)"], &["a(zorb)", "(zorb)a"]);
    }

    #[test]
    fn initials_need_a_gap_and_one_letter_with_signs_is_as_written() {
        assert_in(
            "I.T.",
            Edge::Word,
            &["I.T", "i t"],
            &["it", "leave it there"],
        );
        assert_in("A+", Edge::Word, &["A+", "grade a+."], &["a", "a plus"]);
        assert_in("J.S. Holdings", Edge::Word, &["JS Holdings"], &[]);
        // A digit is no letter, so these join like any other parts.
        assert_in("7 K", Edge::Word, &["7K"], &[]);
        assert_in("K 7", Edge::Word, &["K7"], &[]);
        assert_in("2 4", Edge::Word, &["24"], &[]);
    }

    #[test]
    fn a_part_that_is_a_sign_joins_like_any_other() {
        assert_in(
            "Zorb & Sons",
            Edge::Word,
            &["zorb & sons", "\"zorb\" & \"sons\"", "zorb&sons"],
            &["zorb and sons"],
        );
        assert_in("(x) Ltd", Edge::Word, &["(x) ltd"], &["x ltd"]);
        let run = format!("a{}", "&".repeat(100_000));
        assert_quick(|| {
            assert_in("Zorb & Sons", Edge::Inside, &[], &[&run]);
            assert_in("& &&", Edge::Inside, &[], &[&run]);
        });
    }

    /// Every sign of the run starts the name, and each walks the same gap.
    #[test]
    fn a_run_walked_from_every_place_in_it_is_walked_once() {
        let names = names("& Sons");
        let run = "&".repeat(8_000);
        let began = Instant::now();
        assert!(!names.is_in(run.as_bytes(), Edge::Inside));
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
    }

    #[test]
    fn a_plain_listed_name_hits_accented_text() {
        assert_in("Zorb", Edge::Word, &["Z\u{f6}rb"], &[]);
        assert_in("Z\u{f6}rb", Edge::Word, &["zorb"], &[]);
    }

    #[test]
    fn a_line_of_signs_matches_as_written() {
        assert_in("&&", Edge::Inside, &["x && y"], &["x & y"]);
        assert_in("& &&", Edge::Inside, &["x & && y"], &["x &&& y"]);
    }

    #[test]
    fn lines_are_where_a_match_starts() {
        let found = |list: &str, text: &str| names(list).find(text.as_bytes(), Edge::Word);
        assert_eq!(found("Zorb", "one\nZorb\n\nZorb"), [2, 4]);
        // Read both as written and unescaped, and reported once.
        assert_eq!(found("Zorb Sons", "zorb\nsons \\t"), [1]);
        assert_eq!(found("Zorb Sons", "\\x5aorb\n\\x73ons"), [1]);
        // Only the unescaped reading holds it, from where the written one gave up.
        assert_eq!(found("Zorb Sons", "Zorb \\x73ons"), [1]);
        // A written line break adds no line.
        assert_eq!(found("Zorb", "a\\nZorb\nZorb"), [1, 2]);
        // Two starts on two lines that end in the same place are two lines.
        assert_eq!(found("& & Sons", "&\n& & sons"), [1, 2]);
    }

    #[test]
    fn only_the_states_of_one_line_are_kept() {
        let mut walked = Walked::default();
        for place in 0..1000 {
            assert!(walked.is_new((1, None, place), 1));
        }
        assert!(!walked.is_new((1, None, 0), 1));
        assert!(walked.is_new((1, None, 0), 2));
        assert_eq!(walked.states.len(), 1);
        // The room a long line took goes with it.
        assert!(walked.states.capacity() < 1000);
    }

    #[test]
    fn a_sign_that_holds_a_mark_hides_no_look_alike() {
        assert_in("Zorb", Edge::Word, &["\u{b4}\u{ff3a}orb"], &[]);
        assert_in(
            "Acme Widgets",
            Edge::Inside,
            &["Acme \u{b4} \u{ff37}idgets"],
            &[],
        );
    }

    #[test]
    fn an_escaped_nul_is_removed_too() {
        let written = [
            r"Zor\x00blat",
            r"Zor\u0000blat",
            r"Zor\000blat",
            "Zor%00blat",
            "Zor&#0;blat",
        ];
        assert_in("Zorblat", Edge::Word, &written, &[]);
        assert_in("Zorblat", Edge::Word, &[r"Zor\0blat"], &[]);
        // Also read with it, or one that parts two words joins them, in UTF-16 too.
        assert_in("Zorb", Edge::Word, &[r"a\x00zorb", r"a\0zorb"], &[]);
        let wide: Vec<u8> = r"a\x00zorb".bytes().flat_map(|b| [b, 0]).collect();
        assert!(names("Zorb").is_in(&wide, Edge::Word));
    }

    #[test]
    fn a_short_octal_escape_is_read_whole() {
        let written = [r"Zor\00blat", r"Zor\0blat"];
        assert_in("Zorblat", Edge::Word, &written, &[]);
        // A control sign parts two words, as the same byte written raw does.
        assert_in("Zorb Holdings", Edge::Word, &[r"Zorb\07Holdings"], &[]);
        assert_in("Zorb7", Edge::Word, &[], &[r"Zorb\07"]);
    }

    #[test]
    fn a_byte_order_mark_written_as_escapes_runs_on_into_no_word() {
        let written = r"b'\xff\xfeZ\x00o\x00r\x00b\x00'";
        assert_in("Zorb", Edge::Word, &[written], &[]);
        let other_order = r"b'\xfe\xff\x00Z\x00o\x00r\x00b'";
        assert_in("Zorb", Edge::Word, &[other_order], &[]);
    }

    #[test]
    fn a_line_with_several_matches_is_given_once() {
        let names = names("Zorb");
        let reading = &variants(b"zorb zorb\nzorb")[0];
        let lines: Vec<u32> = names.lines_in(reading, Edge::Word).collect();
        assert_eq!(lines, [1, 2]);
    }

    /// No other start reaches a place before the first gap, so a long run of letters keeps
    /// nothing.
    #[test]
    fn nothing_is_kept_before_a_name_crosses_a_gap() {
        let names = names("aaaa beta");
        let chars = vec!['a'; 100];
        let mut walked = Walked::default();
        assert!(!names.starts_at(&chars[..3], 0, Edge::Inside, 1, &mut walked));
        assert!(walked.states.is_empty());
        assert!(!names.starts_at(&chars, 0, Edge::Inside, 1, &mut walked));
        assert!(!walked.states.is_empty());
    }

    /// A guard has a list for each client, and each walks every reading of a post.
    #[test]
    fn a_post_near_the_cap_is_quick_against_many_lists() {
        let lists: Vec<Names> = (0..20)
            .map(|n| names(&format!("Zorb{n}\nAcme Widgets {n}")))
            .collect();
        let chars = vec!['-'; 2 << 20];
        let lines = vec![1; chars.len()];
        let post = Folded { chars, lines };
        let began = Instant::now();
        for list in &lists {
            assert_eq!(list.lines_in(&post, Edge::Word).next(), None);
        }
        // In a debug build this took 6 s, and 77 s when each list kept a state for every
        // character, so the bound sits well clear of both.
        assert!(began.elapsed().as_secs() < 30, "{:?}", began.elapsed());
    }

    #[test]
    fn a_long_list_and_a_long_run_of_signs_stay_quick() {
        let list: String = (0..3000)
            .map(|n| format!("alpha{n} beta{n} gamma{n} delta{n}\n"))
            .collect();
        let text = format!("alpha1{}beta1 gamma1 delta1", "-".repeat(100_000));
        assert_quick(|| assert_in(&list, Edge::Word, &[&text], &["alpha1 beta2 gamma1 delta1"]));
    }

    #[test]
    fn each_joining_sign_splits_an_entry_and_carries_a_name_over_a_line() {
        let wrapped = names("Acme Widgets");
        for sign in [
            ' ', '_', '-', '\u{2013}', '\u{1}', '\u{2212}', '.', '/', '+', '\'', '\u{2019}',
        ] {
            assert_in(
                &format!("Acme{sign}Widgets"),
                Edge::Word,
                &["acmewidgets"],
                &[],
            );
            let text = format!("acme{sign}\nwidgets");
            assert!(wrapped.is_in(text.as_bytes(), Edge::Word), "{sign:?}");
        }
    }

    #[test]
    fn parts_are_taken_from_any_entry_with_a_letter_or_digit() {
        assert_in("24 7", Edge::Word, &["247", "24-7"], &[]);
        assert_in("Q.Z.V.", Edge::Word, &["QZV"], &[]);
        assert_in("Zorb.", Edge::Word, &["zorb"], &[]);
    }

    #[test]
    fn the_white_space_round_an_entry_is_no_part_of_it() {
        assert_in("  && \t", Edge::Inside, &["x&&y"], &[]);
        assert_in("A+ \t", Edge::Word, &["a+"], &[]);
    }

    #[test]
    fn an_entry_is_matched_in_every_form() {
        assert_in("\u{ff3a}orb", Edge::Word, &["zorb"], &[]);
        // A sign that spells letters stays a sign, so they do not run on from the name.
        assert_in("Zorb\u{2122}", Edge::Word, &["\u{2122}Zorb\u{2122}"], &[]);
    }

    #[test]
    fn a_look_alike_letter_is_read_beside_a_sign_that_spells_letters() {
        assert_in(
            "Zorb",
            Edge::Word,
            &["\u{ff3a}orb\u{2122}", "\u{2120}\u{ff3a}orb", "\u{24cf}orb"],
            &[],
        );
        // A look-alike sign that spells no letters is still made plain.
        assert_in(
            "Zorb & Sons",
            Edge::Word,
            &["zorb \u{ff06} sons", "zorb \u{ff06} sons\u{2122}"],
            &[],
        );
    }

    #[test]
    fn a_sign_is_still_read_as_the_letters_it_spells() {
        assert_in("No 5", Edge::Word, &["\u{2116} 5"], &[]);
        // An entry written with the sign is found where the letters are typed out.
        assert_in("Zorb\u{2122}", Edge::Word, &["zorbtm"], &[]);
    }

    #[test]
    fn a_utf16_byte_order_mark_does_not_hide_the_first_word() {
        let names = names("Zorb");
        for text in [&b"\xff\xfez\0o\0r\0b\0"[..], b"\xfe\xff\0z\0o\0r\0b"] {
            assert_eq!(names.find(text, Edge::Word), [1], "{text:?}");
        }
    }
}
