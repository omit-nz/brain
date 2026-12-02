use std::path::Path;

use brain_note::{Note, Place};

/// The note's candidate dates, in the order they are tried.
fn dates(path: &str, raw: &str) -> Vec<String> {
    Note::parse(Path::new(path), raw, Place::Kept)
        .dates
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_notes_date_comes_from_frontmatter_name_or_first_line() {
    assert_eq!(
        dates("a.md", "---\ndate: 2026-10-27\n---\nbody\n"),
        ["2026-10-27"]
    );
    assert_eq!(
        dates("a.md", "---\ncreated: 2026-10-27T09:00:00\n---\nbody\n"),
        ["2026-10-27"]
    );
    assert_eq!(dates("notes_2026_11_27.md", "body\n"), ["2026-11-27"]);
    assert_eq!(dates("call-2026-11-13-x.md", "body\n"), ["2026-11-13"]);
    assert_eq!(
        dates(
            "a.md",
            "---\nid: x\n---\n\n2026-11-24 rulings: a gate\nlater 2026-01-01\n"
        ),
        ["2026-11-24"]
    );
    assert_eq!(
        dates("a.md", "Garden rulings 27 Nov 2026: vents\n"),
        ["2026-11-27"]
    );
    assert_eq!(dates("a.md", "on 3 September 2026, said\n"), ["2026-09-03"]);
    assert_eq!(
        dates(
            "2026-11-01-x.md",
            "---\ndate: 2026-11-05\n---\n2026-11-02 seen\n"
        ),
        ["2026-11-05", "2026-11-01", "2026-11-02"]
    );
    // A bulk edit stamped a later date: the name's goes first.
    assert_eq!(
        dates("2026-05-01-x.md", "---\ndate: 2026-08-02\n---\nbody\n"),
        ["2026-05-01", "2026-08-02"]
    );
    for none in [
        "body\n2026-11-27 on the second line\n",
        "v1.2026-13-40 is no date\n",
        "id 12026-11-27x\n",
        "---\ndate: soon\n---\nbody\n",
        "5 Maybe 2026\n",
    ] {
        assert_eq!(dates("a.md", none), Vec::<String>::new(), "{none:?}");
    }
}

#[test]
fn corrects_and_supersedes_are_kept_as_written() {
    let parse = |raw: &str| Note::parse(Path::new("a.md"), raw, Place::Kept);
    let n = parse("---\ncorrects: 0195f2e0\nsupersedes: old-plan.md\n---\nx\n");
    assert_eq!(n.corrects.as_deref(), Some("0195f2e0"));
    assert_eq!(n.supersedes.as_deref(), Some("old-plan.md"));
    let n = parse("---\nsupersedes:\n  - one\n  - two\n---\nx\n");
    assert_eq!(n.supersedes.as_deref(), Some("one\ntwo"));
    assert_eq!(parse("x\n").supersedes, None);
}

/// The copier puts a memory's description first, so the memory's own first line is the second.
#[test]
fn a_memory_copy_is_dated_by_its_own_first_line_too() {
    let raw = "---\nid: x\n---\nwhat it is about\n\nRuled 27 Nov 2026: vents open\n";
    let copy = "working-memory/-proj/ruling.md";
    assert_eq!(dates(copy, raw), ["2026-11-27"]);
    assert_eq!(dates("Working-Memory/-proj/ruling.md", raw), ["2026-11-27"]);
    // The description's own date still goes first.
    assert_eq!(
        dates(copy, "2026-11-28 vents\n\nruled 2026-11-01\n"),
        ["2026-11-28", "2026-11-01"]
    );
    // No further than that, and nowhere else.
    assert_eq!(
        dates(copy, "about\n\nno date\n\nseen 2026-11-27\n"),
        Vec::<String>::new()
    );
    assert_eq!(dates("notes/ruling.md", raw), Vec::<String>::new());
}

#[test]
fn a_date_says_where_it_came_from() {
    let from = |path: &str, raw: &str| Note::parse(Path::new(path), raw, Place::Kept).said_from;
    assert_eq!(
        from("2026-11-02 call.md", "---\ndate: 2026-11-01\n---\ntext\n"),
        ["date", "name"]
    );
    assert_eq!(
        from(
            "call.md",
            "---\ncreated: 2026-11-01\n---\nOn 2026-10-30 we met\n"
        ),
        ["created", "line"]
    );
    let memory = "---\nmodified: 2026-11-05\n---\nA memory.\nSaid on 2026-11-03.\n";
    assert_eq!(
        from("working-memory/-proj/m.md", memory),
        ["memory-line", "modified"]
    );
    // A bulk edit stamped the frontmatter long after the name's day: the name is tried first.
    assert_eq!(
        from("2026-01-02 call.md", "---\ndate: 2026-11-01\n---\ntext\n"),
        ["name", "date"]
    );
}
