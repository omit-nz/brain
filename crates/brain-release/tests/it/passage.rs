use brain_release::{PASSAGE_TOKENS, Passage, TooLong, cut};

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

fn cut_by_words<'a>(raw: &'a str) -> Vec<Passage<'a>> {
    cut("a.md", raw, &words).unwrap()
}

fn many(n: usize, unit: impl Fn(usize) -> String) -> String {
    (0..n).map(unit).collect()
}

#[test]
fn every_passage_is_a_slice_of_its_note_within_the_budget() {
    let fixtures = [
        "---\ntitle: T\nvisibility: shared\n---\n# T\n\nintro words\n\n## One\n\nbody one\n\n## Two\n\nbody two\n".to_string(),
        many(1000, |i| format!("w{i} ")),
        many(600, |i| format!("line {i} here\n")),
        many(300, |i| format!("## H{i}\r\n\r\nsome words {i}\r\n")),
        format!("\u{feff}---\ntitle: B\n---\n{}", many(500, |i| format!("s{i}. "))),
        many(500, |i| format!("これは文です{i}。 ")),
        many(200, |i| format!("| cell {i} | other |\n")),
        many(500, |i| format!("https://example.com/{i} ")),
        many(40, |i| format!("{}\n\n", many(30, |j| format!("p{i}w{j} ")))),
    ];
    for raw in &fixtures {
        let passages = cut_by_words(raw);
        assert!(!passages.is_empty());
        let whole = raw.as_bytes().as_ptr_range();
        for p in &passages {
            let part = p.text.as_bytes().as_ptr_range();
            assert!(whole.start <= part.start && part.end <= whole.end);
            assert!(words(&format!("{}\n{}", p.headline(), p.text)) <= PASSAGE_TOKENS);
            assert!(!p.text.contains("visibility:"));
        }
        let body = raw.rsplit("---\n").next().unwrap();
        let expected: Vec<&str> = body
            .lines()
            .filter(|l| !l.starts_with('#'))
            .flat_map(str::split_whitespace)
            .collect();
        let served: Vec<&str> = passages
            .iter()
            .flat_map(|p| p.text.split_whitespace())
            .collect();
        assert_eq!(served, expected);
    }
}

#[test]
fn headings_name_each_passage() {
    let raw = "# Dough\n\nintro\n\n## Sticky\n\n### At shaping\n\nflour\n\n## Dry\n\nwater\n";
    let passages = cut_by_words(raw);
    let named: Vec<(&str, String, &str)> = passages
        .iter()
        .map(|p| (p.heading.as_str(), p.headline(), p.text))
        .collect();
    assert_eq!(
        named,
        [
            ("", "Dough".to_string(), "intro"),
            (
                "Sticky > At shaping",
                "Dough: Sticky > At shaping".to_string(),
                "flour"
            ),
            ("Dry", "Dough: Dry".to_string(), "water"),
        ]
    );
}

#[test]
fn a_hash_line_inside_a_fence_is_not_a_heading() {
    let raw = "## Shell\n\n````\n```\n# not this\n````\n\nafter\n\n~~~\n# nor this\n~~~\n";
    let passages = cut_by_words(raw);
    assert_eq!(passages.len(), 1);
    assert_eq!(passages[0].heading, "Shell");
    assert!(passages[0].text.contains("# not this"));
    assert!(passages[0].text.contains("# nor this"));
}

#[test]
fn crlf_headings_are_found() {
    let passages = cut_by_words("## One\r\n\r\n    kept indent\r\n\r\n## Two\r\nb\r\n");
    let got: Vec<(&str, &str)> = passages
        .iter()
        .map(|p| (p.heading.as_str(), p.text))
        .collect();
    assert_eq!(got, [("One", "    kept indent"), ("Two", "b")]);
}

#[test]
fn a_word_too_long_stops_the_cut_and_names_the_line() {
    let raw = format!("short\n\n{}\n", "x".repeat(500));
    assert_eq!(
        cut("a.md", &raw, &str::len).err(),
        Some(TooLong {
            path: "a.md".into(),
            line: 3
        })
    );
}

#[test]
fn a_note_with_no_body_yields_nothing() {
    assert!(cut_by_words("---\ntitle: t\n---\n").is_empty());
    assert!(cut_by_words("# Only\n\n## Headings\n").is_empty());
}
