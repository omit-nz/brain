use brain_note::guard::{Finding, Hunk, Problem, Rules, Wrote, check, fix_dashes};

fn rules(dashes: bool, require: &[&str]) -> Rules {
    Rules {
        dashes,
        require: require.iter().map(|k| k.to_string()).collect(),
    }
}

fn new(text: &str, rules: &Rules) -> Vec<Finding> {
    check(text, &Wrote::New, rules)
}

fn hunk(old_start: usize, new_start: usize, lines: &[&str]) -> Hunk {
    Hunk {
        old_start,
        new_start,
        lines: lines.iter().map(|l| l.to_string()).collect(),
    }
}

fn patched(text: &str, hunks: &[Hunk], rules: &Rules) -> Vec<Finding> {
    check(text, &Wrote::Patch(hunks), rules)
}

fn at(line: usize, problem: Problem) -> Finding {
    Finding { line, problem }
}

fn dash(line: usize, old: &str, new: Option<&str>) -> Finding {
    at(
        line,
        Problem::Dash {
            old: old.into(),
            new: new.map(Into::into),
        },
    )
}

fn missing(key: &str) -> Finding {
    at(1, Problem::Missing(key.into()))
}

const EM: char = '\u{2014}';

#[test]
fn dash_offers() {
    let d = rules(true, &[]);
    for (line, offer) in [
        ("a \u{2014} b", Some("a, b")),
        ("a\u{2014}b", Some("a, b")),
        ("11\u{2013}17", Some("11-17")),
        ("11 \u{2013} 17", Some("11-17")),
        ("40 \u{2014} 3 more", Some("40, 3 more")),
        ("40\u{2014}50", Some("40-50")),
        ("| a | \u{2013} |", Some("| a | - |")),
        ("**Title** \u{2014} gloss", Some("**Title**, gloss")),
        ("[[a]] \u{2014} [[b]]", Some("[[a]], [[b]]")),
        ("\u{2014} Author", None),
        ("ends \u{2014}", None),
        ("a, \u{2014} b", None),
        ("a \u{2014} b, and 1\u{2013}2", Some("a, b, and 1-2")),
        ("a \u{2014} b \u{2014}", None),
        ("caf\u{e9} \u{2014} \u{e9}lan", Some("caf\u{e9}, \u{e9}lan")),
        ("* \u{2014} item", None),
        ("- \u{2014} item", None),
        ("1. \u{2014} item", None),
        ("- [ ] \u{2014} task", None),
        ("> [!note] \u{2014} Title", None),
        ("> > \u{2014} said", None),
        ("# \u{2014} Heading", None),
        ("- [x] done \u{2014} then", Some("- [x] done, then")),
        ("> a \u{2014} b", Some("> a, b")),
        ("    echo \"a \u{2014} b\"", None),
        ("\tx \u{2014} y", None),
        ("    - a \u{2014} b", Some("    - a, b")),
    ] {
        assert_eq!(new(line, &d), vec![dash(1, line, offer)], "{line:?}");
    }
}

#[test]
fn exempt_dashes() {
    let d = rules(true, &[]);
    for text in [
        "`a \u{2014} b`",
        "``a ` \u{2014} b``",
        "[[a \u{2014} b]]",
        "[t](x\u{2014}y)",
        "https://x.test/a\u{2013}b",
        "Source: a \u{2014} b",
        "  Sources: a \u{2014} b",
        "Related: a \u{2014} b",
        "```\na \u{2014} b\n```",
        "> ```\n> a \u{2014} b\n> ```",
        "x `foo\nbar \u{2014} baz` y",
        "[w](https://x.test/A_(b)\u{2013}c)",
        "see www.x.test/a\u{2013}b",
        "---\ntitle: a \u{2014} b\n---\nok",
    ] {
        assert_eq!(new(text, &d), vec![], "{text:?}");
    }
}

#[test]
fn dash_and_require_rules_are_off_by_default() {
    assert_eq!(new(&format!("a {EM} b\n"), &Rules::default()), vec![]);
}

#[test]
fn frontmatter_brain_cannot_read() {
    let r = Rules::default();
    let fm = |body: &str| new(&format!("---\n{body}\n---\n"), &r);
    assert_eq!(new("---\na: 1\n", &r), vec![at(1, Problem::Unclosed)]);
    assert_eq!(
        fm("date: 1\ndate: 2"),
        vec![at(3, Problem::Twice("date".into()))]
    );
    for bad in ["date: 27 Nov", "date:", "date: [a]"] {
        assert_eq!(fm(bad), vec![at(2, Problem::Date)], "{bad}");
    }
    assert_eq!(fm("date: 2026-11-29T10:00"), vec![]);
    assert_eq!(fm("date: \"2026-11-29\""), vec![]);
    assert_eq!(fm("review: 2026-11-29T10:00"), vec![]);
    assert_eq!(fm("review: soon"), vec![at(2, Problem::Review)]);
    assert_eq!(fm("kind: web"), vec![at(2, Problem::Kind)]);
    assert_eq!(fm("kind: rule"), vec![]);
    assert_eq!(fm("kind:"), vec![]);
    assert_eq!(fm("# note: twice\n# note: twice"), vec![]);
}

#[test]
fn missing_keys_are_named_at_line_1() {
    let r = rules(false, &["date", "source", "tags"]);
    assert_eq!(
        new("---\nsource:\ntags: []\n---\nx\n", &r),
        vec![missing("date"), missing("source"), missing("tags")]
    );
    assert_eq!(
        new("x\n", &r),
        vec![missing("date"), missing("source"), missing("tags")]
    );
    assert_eq!(
        new("---\ndate: 2026-01-01\nsource: \"\"\ntags: [a]\n---\n", &r),
        vec![missing("source")]
    );
    assert_eq!(
        new("---\ndate: 2026-01-01\nsource: s\ntags:\n  - a\n---\n", &r),
        vec![]
    );
}

#[test]
fn old_frontmatter_problems_are_not_reported_for_a_body_edit() {
    let r = rules(true, &["source"]);
    let text = "---\nkind: web\ndate: soon\nx: 1\nx: 2\n---\nnew body\n";
    let h = hunk(4, 4, &[" x: 1", " x: 2", " ---", "-old body", "+new body"]);
    assert_eq!(patched(text, &[h], &r), vec![]);
}

#[test]
fn a_frontmatter_change_reports_its_own_key() {
    let r = rules(false, &["source"]);
    let added = patched(
        "---\ntitle: t\nkind: web\n---\n",
        &[hunk(2, 2, &[" title: t", "+kind: web"])],
        &r,
    );
    assert_eq!(added, vec![at(3, Problem::Kind)]);
    let removed = patched(
        "---\ntitle: t\n---\n",
        &[hunk(2, 2, &[" title: t", "-source: x"])],
        &r,
    );
    assert_eq!(removed, vec![missing("source")]);
}

#[test]
fn a_removed_list_item_touches_its_key() {
    let r = rules(false, &["tags"]);
    let h = hunk(2, 2, &[" tags:", "-  - a"]);
    assert_eq!(
        patched("---\ntags:\n---\n", &[h], &r),
        vec![missing("tags")]
    );
}

#[test]
fn unclosed_is_reported_only_when_a_fence_changed() {
    let r = Rules::default();
    let text = "---\ntitle: t\nbody\n";
    let body = hunk(3, 3, &["-old", "+body"]);
    assert_eq!(patched(text, &[body], &r), vec![]);
    let lost = hunk(2, 2, &[" title: t", "----", " body"]);
    assert_eq!(patched(text, &[lost], &r), vec![at(1, Problem::Unclosed)]);
}

#[test]
fn a_removed_line_belongs_to_the_key_above_it() {
    let r = rules(false, &["tags", "source"]);
    let h = hunk(2, 2, &[" tags:", "-  - a", " source:"]);
    assert_eq!(
        patched("---\ntags:\nsource:\n---\n", &[h], &r),
        vec![missing("tags")]
    );
}

#[test]
fn a_long_excerpt_holds_the_whole_fix() {
    let (word, gap) = ("a".repeat(200), " ".repeat(90));
    let line = format!("{word}{gap}{EM}{gap}b");
    let fixed = fix_dashes(&line);
    let (_, old, offer) = &fixed.changed[0];
    assert!(line.contains(old.as_str()), "{old}");
    assert!(old.contains(EM) && offer == ", ", "{offer:?}");
}

#[test]
fn adding_frontmatter_judges_it_whole_and_leaves_the_old_body() {
    let r = rules(true, &["source"]);
    let text = format!("---\nkind: web\n---\nold {EM} body\n");
    let h = hunk(
        1,
        1,
        &["+---", "+kind: web", "+---", &format!(" old {EM} body")],
    );
    assert_eq!(
        patched(&text, &[h], &r),
        vec![missing("source"), at(2, Problem::Kind)]
    );
}

#[test]
fn a_line_that_keeps_its_dash_is_not_reported() {
    let d = rules(true, &[]);
    let kept = hunk(1, 1, &["-a \u{2014} b", "+a \u{2014} bee"]);
    assert_eq!(patched("a \u{2014} bee\n", &[kept], &d), vec![]);
    let more = hunk(1, 1, &["-a \u{2014} b", "+a \u{2014} bee", "+c \u{2014} d"]);
    assert_eq!(
        patched("a \u{2014} bee\nc \u{2014} d\n", &[more], &d),
        vec![
            dash(1, "a \u{2014} bee", Some("a, bee")),
            dash(2, "c \u{2014} d", Some("c, d"))
        ]
    );
}

#[test]
fn a_backslash_line_does_not_shift_the_count() {
    let d = rules(true, &[]);
    let no_end = "\\ No newline at end of file";
    let h = hunk(1, 1, &["-a", no_end, "+c \u{2014} d"]);
    assert_eq!(
        patched("c \u{2014} d", &[h], &d),
        vec![dash(1, "c \u{2014} d", Some("c, d"))]
    );
}

#[test]
fn a_dash_inside_an_added_fenced_block_is_exempt() {
    let d = rules(true, &[]);
    let text = "```\nx \u{2014} y\n```\n";
    let h = hunk(2, 2, &["+x \u{2014} y"]);
    assert_eq!(patched(text, &[h], &d), vec![]);
}

#[test]
fn crlf_and_bom_notes_read_as_their_lines() {
    let d = rules(true, &[]);
    let text = "\u{feff}---\r\ntitle: t\r\n---\r\nx\r\na \u{2014} b\r\n";
    assert_eq!(new(text, &d), vec![dash(5, "a \u{2014} b", Some("a, b"))]);
}

#[test]
fn long_lines_are_cut_round_the_first_dash() {
    let d = rules(true, &[]);
    let line = format!("{} {EM} {} {EM} end", "a".repeat(150), "b".repeat(150));
    let Problem::Dash { old, new: offer } = new(&line, &d).remove(0).problem else {
        panic!("not a dash");
    };
    let offer = offer.unwrap();
    assert_eq!(old, format!("{} {EM} {}", "a".repeat(59), "b".repeat(59)));
    assert_eq!(offer, format!("{}, {}", "a".repeat(59), "b".repeat(59)));
    assert!(line.contains(&old));
}

/// A fix takes out the whitespace round its dash, so past the part shown there is none to offer.
#[test]
fn a_dash_in_a_sea_of_spaces_is_shown_short_and_not_offered() {
    let d = rules(true, &[]);
    let gap = " ".repeat(50_000);
    let line = format!("a{gap}{EM}{gap}b");
    let Problem::Dash { old, new: offer } = new(&line, &d).remove(0).problem else {
        panic!("not a dash");
    };
    assert_eq!(offer, None);
    assert!(old.chars().count() <= 121, "{}", old.len());
    let fixed = fix_dashes(&line);
    assert_eq!(fixed.text, line);
    assert!(fixed.changed.is_empty());
    assert_eq!(fixed.left.len(), 1);
}

/// A comma would change what these say: a close en dash joins, and a dash close on one side
/// only is a minus sign or something brain cannot punctuate.
#[test]
fn a_fix_never_turns_a_range_or_a_minus_into_a_list() {
    for (words, saved) in [
        ("open Mon\u{2013}Fri", "open Mon-Fri"),
        ("9am\u{2013}5pm", "9am-5pm"),
        ("Q1\u{2013}Q3", "Q1-Q3"),
        ("Nov 30\u{2013}Dec 2", "Nov 30-Dec 2"),
        (
            "the Michelson\u{2013}Morley test",
            "the Michelson-Morley test",
        ),
        (
            "the low was \u{2013}5 overnight",
            "the low was \u{2013}5 overnight",
        ),
        ("the low was 5 \u{2013}3", "the low was 5 \u{2013}3"),
        ("this \u{2014}that", "this \u{2014}that"),
        ("this \u{2013} that", "this, that"),
    ] {
        assert_eq!(fix_dashes(words).text, saved, "{words}");
    }
}

/// A dash named in quotes is the subject, not punctuation.
#[test]
fn a_quoted_dash_is_left_alone() {
    for words in [
        "Never write \"\u{2014}\" in a note",
        "the character \"\u{2014}\" is banned",
        "it's '\u{2014}' here",
        "He said \"\u{2014}wait\"",
    ] {
        assert_eq!(fix_dashes(words).text, words);
    }
    assert_eq!(
        fix_dashes("\"yes\" \u{2014} \"no\"").text,
        "\"yes\", \"no\""
    );
}

#[test]
fn markup_that_holds_code_is_left_alone() {
    for words in [
        "- > ```\n  > a \u{2014} b\n  > ```\n",
        "<code>a \u{2014} b</code>",
        "<pre>\na \u{2014} b\n</pre>",
        "<!-- a \u{2014} b -->",
        "[text][ref\u{2014}x]",
    ] {
        let fixed = fix_dashes(words);
        assert_eq!(fixed.text, words);
        assert!(fixed.left.is_empty(), "{words}");
    }
}

/// One long paragraph of masked words is read once, not once for each of its lines.
#[test]
fn a_long_paragraph_is_read_in_one_pass() {
    let words = "`a` x\n".repeat(60_000);
    let start = std::time::Instant::now();
    assert!(fix_dashes(&words).changed.is_empty());
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn fix_dashes_changes_only_what_it_offers() {
    let text = "a \u{2014} b\r\n\u{2014} Author\r\n```\r\nc \u{2014} d\r\n```\r\n";
    let fixed = fix_dashes(text);
    assert_eq!(
        fixed.text,
        "a, b\r\n\u{2014} Author\r\n```\r\nc \u{2014} d\r\n```\r\n"
    );
    assert_eq!(
        fixed.changed,
        vec![(1, "a \u{2014} b".to_string(), "a, b".to_string())]
    );
    assert_eq!(fixed.left, vec![(2, "\u{2014} Author".to_string())]);
}

#[test]
fn caller_words_are_all_body() {
    let fixed = fix_dashes("---\na \u{2014} b\n---\n");
    assert_eq!(fixed.text, "---\na, b\n---\n");
    assert_eq!(fixed.changed[0].0, 2);
}

#[test]
fn removing_a_whole_key_touches_no_other() {
    let r = rules(false, &["source"]);
    let h = hunk(1, 1, &[" ---", " source:", "-aliases:", "-  - a", " ---"]);
    assert_eq!(patched("---\nsource:\n---\n", &[h], &r), vec![]);
}

#[test]
fn a_blank_or_comment_line_belongs_to_no_key() {
    let r = Rules::default();
    let text = "---\nkind: web\n# c\n\ndate: soon\n\n---\n";
    let h = hunk(2, 2, &[" kind: web", "+# c", "+", " date: soon", "+"]);
    assert_eq!(patched(text, &[h], &r), vec![]);
}

#[test]
fn removing_the_opening_fence_judges_whole() {
    let r = rules(false, &["source"]);
    let h = hunk(1, 1, &["----", " kind: web"]);
    assert_eq!(
        patched("kind: web\n---\n", &[h], &r),
        vec![missing("source")]
    );
}

#[test]
fn a_value_brain_cannot_know_is_not_missing() {
    let r = rules(false, &["source"]);
    assert_eq!(new("---\nsource: |\n  x\n---\n", &r), vec![]);
    assert_eq!(new("---\nsource: a\nsource: b\n---\n", &r).len(), 1);
}

#[test]
fn empty_spellings() {
    let r = rules(false, &[]);
    for fm in ["kind: \"\"", "kind: ''", "kind: # none yet"] {
        assert_eq!(new(&format!("---\n{fm}\n---\n"), &r), vec![], "{fm}");
    }
    assert_eq!(
        new("---\nsource: \"  \"\n---\n", &rules(false, &["source"])),
        vec![missing("source")]
    );
    assert_eq!(
        new(
            "---\ndate: 2026-01-01\ndate: 2026-01-01\ndate: 2026-01-01\n---\n",
            &r
        ),
        vec![at(3, Problem::Twice("date".into()))]
    );
}

#[test]
fn only_body_dashes_count_towards_a_hunk() {
    let d = rules(true, &[]);
    let text = "---\ntitle: a \u{2014} b\n---\nold \u{2014} line x\n";
    let h = hunk(
        1,
        1,
        &[
            " ---",
            "+title: a \u{2014} b",
            " ---",
            "-old \u{2014} line",
            "+old \u{2014} line x",
        ],
    );
    assert_eq!(patched(text, &[h], &d), vec![]);
}

#[test]
fn a_removed_line_keeps_the_key_it_had_before_the_write() {
    let r = rules(false, &["tags", "other"]);
    let h = hunk(2, 2, &[" tags:", "+other: x", "-  - a"]);
    assert_eq!(
        patched("---\ntags:\nother: x\n---\n", &[h], &r),
        vec![missing("tags")]
    );
}

#[test]
fn a_dash_taken_from_frontmatter_does_not_pay_for_one_added_to_the_body() {
    let d = rules(true, &[]);
    let h = hunk(
        2,
        2,
        &["-title: a \u{2014} b", "+title: t", " ---", "+c \u{2014} d"],
    );
    assert_eq!(
        patched("---\ntitle: t\n---\nc \u{2014} d\n", &[h], &d),
        vec![dash(4, "c \u{2014} d", Some("c, d"))]
    );
}

#[test]
fn a_dash_added_in_code_does_not_report_the_old_one_beside_it() {
    let d = rules(true, &[]);
    let text = "```\nx \u{2014} y\n```\nold \u{2014} line x\n";
    let h = hunk(
        2,
        2,
        &[
            "+x \u{2014} y",
            " ```",
            "-old \u{2014} line",
            "+old \u{2014} line x",
        ],
    );
    assert_eq!(patched(text, &[h], &d), vec![]);
}

#[test]
fn a_stray_backtick_hides_nothing_past_its_paragraph() {
    let d = rules(true, &[]);
    for text in [
        "a `x\n\nb \u{2014} c` d",
        "a `x\n```\ny\n```\nb \u{2014} c` d",
    ] {
        assert_eq!(new(text, &d).len(), 1, "{text:?}");
    }
}
