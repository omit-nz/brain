use std::time::{Duration, Instant};

use super::*;

pub(crate) fn names(list: &str) -> Names {
    Names::from_list(list).expect("a usable list")
}

fn holds(names: &Names, text: &[u8], edge: Edge) -> bool {
    names.is_in(text, edge).expect("a short text")
}

fn found(names: &Names, text: &[u8], edge: Edge) -> Vec<u32> {
    names.find(text, edge).expect("a short text")
}

#[track_caller]
pub(crate) fn assert_in(list: &str, edge: Edge, hit: &[&str], miss: &[&str]) {
    let names = names(list);
    for text in hit {
        assert!(
            holds(&names, text.as_bytes(), edge),
            "should match {text:?}"
        );
    }
    for text in miss {
        assert!(
            !holds(&names, text.as_bytes(), edge),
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
            found(&names, text.as_bytes(), Edge::Inside),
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
            found(&names, text.as_bytes(), Edge::Inside).is_empty(),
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
    let run = format!("zorb{}", "&".repeat(100_000));
    assert_quick(|| {
        assert_in("Zorb & Sons", Edge::Inside, &[], &[&run]);
        assert_in("& & Sons", Edge::Inside, &[], &[&run]);
    });
}

/// Every sign of the run starts the name, and each walks the same gap.
#[test]
fn a_run_walked_from_every_place_in_it_is_walked_once() {
    let names = names("& Sons");
    let run = "&".repeat(32_000);
    let began = Instant::now();
    assert!(!holds(&names, run.as_bytes(), Edge::Inside));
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
    let on = |list: &str, text: &str| found(&names(list), text.as_bytes(), Edge::Word);
    assert_eq!(on("Zorb", "one\nZorb\n\nZorb"), [2, 4]);
    // Read both as written and unescaped, and reported once.
    assert_eq!(on("Zorb Sons", "zorb\nsons \\t"), [1]);
    assert_eq!(on("Zorb Sons", "\\x5aorb\n\\x73ons"), [1]);
    // Only the unescaped reading holds it, from where the written one gave up.
    assert_eq!(on("Zorb Sons", "Zorb \\x73ons"), [1]);
    // A written line break adds no line.
    assert_eq!(on("Zorb", "a\\nZorb\nZorb"), [1, 2]);
    // Two starts on two lines that end in the same place are two lines.
    assert_eq!(on("& & Sons", "&\n& & sons"), [1, 2]);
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
    // A known limit: at whole words, a written NUL between two words joins them.
    assert_in("Zorb", Edge::Word, &[], &[r"a\x00zorb"]);
    assert_in("Zorb", Edge::Inside, &[r"a\x00zorb"], &[]);
    // A NUL byte as written still parts them, in the reading as written.
    assert_in("Zorb", Edge::Word, &["a\0zorb"], &[]);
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
fn an_octal_escape_of_one_or_two_digits_needs_no_leading_zero() {
    assert_in("Acme Widgets", Edge::Word, &[r"Acme\40Widgets"], &[]);
    assert_in("Globex Nine", Edge::Word, &[r"Globex\55Nine"], &[]);
    assert_in("Zorb Holdings", Edge::Word, &[r"Zorb\7Holdings"], &[]);
    assert_in("Client1", Edge::Word, &[r"Client\61"], &[]);
}

#[test]
fn a_braced_code_point_may_have_leading_zeros() {
    assert_in("Zorblat", Edge::Word, &[r"Zorbl\u{0000000061}t"], &[]);
}

/// Two known limits, neither seen in what was looked through: a name escaped twice over, and an
/// escaped accent in a path with doubled backslashes, right after a folder starting t, n or r.
#[test]
fn a_name_escaped_twice_is_not_read() {
    assert_in("Zorb Treblat", Edge::Word, &[], &["zorb%2520treblat"]);
    assert_in("Treblat", Edge::Inside, &[], &[r"C:\\tr\u00e9blat"]);
}

/// A JSON text inside a JSON text writes a line break with two backslashes, which are not eaten.
#[test]
fn a_doubled_backslash_still_parts_a_name_from_a_line_break() {
    assert_in("Zorb", Edge::Word, &[r"notes\\nZorb"], &[]);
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
    let reading = &variants(b"zorb zorb\nzorb").expect("a short text")[0];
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
    let lists: Vec<Names> = (0..5)
        .map(|n| names(&format!("Zorb{n}\nAcme Widgets {n}")))
        .collect();
    // Names begun and never finished, so each list walks from many places.
    let chars: Vec<char> = "acme - widgets - zorb - "
        .chars()
        .cycle()
        .take(2 << 20)
        .collect();
    let lines = vec![1; chars.len()];
    let post = Folded { chars, lines };
    let began = Instant::now();
    for list in &lists {
        assert_eq!(list.lines_in(&post, Edge::Word).next(), None);
    }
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
        assert!(holds(&wrapped, text.as_bytes(), Edge::Word), "{sign:?}");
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

/// The room guard still refuses these, by the rule of 0.13.0.
#[test]
fn a_sign_is_not_read_as_the_letters_it_spells() {
    assert_in("No 5", Edge::Word, &[], &["\u{2116} 5"]);
}

#[test]
fn a_utf16_byte_order_mark_does_not_hide_the_first_word() {
    let names = names("Zorb");
    for text in [&b"\xff\xfez\0o\0r\0b\0"[..], b"\xfe\xff\0z\0o\0r\0b"] {
        assert_eq!(found(&names, text, Edge::Word), [1], "{text:?}");
    }
}
