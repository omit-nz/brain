use brain_index::HashEmbedder;
use brain_index::profiles::{Cluster, Line, cluster, long_enough};
use ll_core::embed::EmbeddingProvider;

/// The hash embedder's bound for lines that share most of their words. Not a production value:
/// joins by meaning are held (`profiles` module doc).
const BOUND: f32 = 0.8;

/// `(writer, day, text)` lines as a source would give them, each with its hash vector.
fn lines(given: &[(&str, &str, &str)]) -> Vec<(Line, Vec<f32>)> {
    let texts: Vec<String> = given.iter().map(|(_, _, t)| t.to_string()).collect();
    let vectors = HashEmbedder::new(256).embed_batch(&texts).unwrap();
    given
        .iter()
        .zip(vectors)
        .enumerate()
        .map(|(i, ((writer, day, text), v))| {
            let line = Line {
                chat: 1,
                sender: writer.as_bytes().to_vec(),
                msg_id: format!("m{i:03}"),
                day: day.to_string(),
                at: i as i64,
                text: text.to_string(),
            };
            (line, v)
        })
        .collect()
}

/// Each cluster as its writer and its lines' texts, oldest first.
fn said(given: &[(Line, Vec<f32>)], clusters: &[Cluster]) -> Vec<(String, Vec<String>)> {
    clusters
        .iter()
        .map(|c| {
            let texts = c.lines.iter().map(|&i| given[i].0.text.clone()).collect();
            (String::from_utf8(c.writer.clone()).unwrap(), texts)
        })
        .collect()
}

const OVEN: &str = "the bakery oven is broken again this week";

#[test]
fn three_days_make_one_pattern_shown_as_newest() {
    let given = lines(&[
        ("ana", "2026-10-03", OVEN),
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-02", OVEN),
    ]);
    let found = cluster(&given, BOUND, 0.25);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].days, 3);
    assert_eq!(given[*found[0].lines.last().unwrap()].0.day, "2026-10-03");
}

#[test]
fn one_day_makes_no_pattern() {
    let given = lines(&[
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-01", OVEN),
    ]);
    assert_eq!(cluster(&given, BOUND, 0.25), []);
}

#[test]
fn unlike_lines_make_no_pattern() {
    let given = lines(&[
        ("ana", "2026-10-01", OVEN),
        (
            "ana",
            "2026-10-02",
            "the swimming lessons moved to Saturday mornings",
        ),
    ]);
    assert_eq!(cluster(&given, BOUND, 0.25), []);
}

/// A near B and B near C, A far from C: read in day order the three are one cluster, so a line
/// read first because it arrived first must not change that.
#[test]
fn arrival_order_does_not_change_patterns() {
    let a = "alpha bravo charlie delta echo foxtrot golf hotel india juliet";
    let b = "charlie delta echo foxtrot golf hotel india juliet kilo lima";
    let c = "echo foxtrot golf hotel india juliet kilo lima mike november";
    let in_order = lines(&[
        ("ana", "2026-10-01", a),
        ("ana", "2026-10-02", b),
        ("ana", "2026-10-03", c),
    ]);
    let mut late = in_order.clone();
    late.rotate_left(2);
    let by_id = |given: &[(Line, Vec<f32>)]| -> Vec<Vec<String>> {
        cluster(given, 0.7, 0.25)
            .iter()
            .map(|c| c.lines.iter().map(|&i| given[i].0.msg_id.clone()).collect())
            .collect()
    };
    assert_eq!(by_id(&in_order), [["m000", "m001", "m002"]]);
    assert_eq!(by_id(&late), by_id(&in_order));
}

const HELLO: &str = "good morning to everyone in here";

/// Four writers, each with a repeat of their own and the same greeting on two days.
fn group() -> Vec<(&'static str, &'static str, &'static str)> {
    let own = [
        ("ana", OVEN),
        ("ben", "the van needs a new clutch before winter"),
        ("cleo", "the council permit is still not through"),
        ("dev", "parking near the shop is impossible on Fridays"),
    ];
    let mut given = Vec::new();
    for (writer, text) in own {
        given.push((writer, "2026-10-01", text));
        given.push((writer, "2026-10-05", text));
        given.push((writer, "2026-10-02", HELLO));
        given.push((writer, "2026-10-06", HELLO));
    }
    given
}

/// Two writers, each with a repeat no one else says: neither is common, however few writers
/// there are.
#[test]
fn few_writers_keep_their_own_patterns() {
    let given = lines(&[
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-02", OVEN),
        (
            "ben",
            "2026-10-01",
            "the van needs a new clutch before winter",
        ),
        (
            "ben",
            "2026-10-02",
            "the van needs a new clutch before winter",
        ),
    ]);
    assert_eq!(cluster(&given, BOUND, 0.25).len(), 2);
}

#[test]
fn common_speech_is_in_no_profile() {
    let given = lines(&group());
    let found = said(&given, &cluster(&given, BOUND, 0.25));
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(
        found.iter().all(|(_, texts)| texts[0] != HELLO),
        "{found:?}"
    );
}

#[test]
fn a_pattern_becomes_common_speech_when_others_start_saying_it() {
    let mut given = group();
    given.push(("ana", "2026-10-03", "the hall roof leaks whenever it rains"));
    given.push(("ana", "2026-10-07", "the hall roof leaks whenever it rains"));
    let alone = lines(&given);
    let found = said(&alone, &cluster(&alone, BOUND, 0.25));
    assert_eq!(
        found.iter().filter(|(w, _)| w == "ana").count(),
        2,
        "{found:?}"
    );

    given.push(("ben", "2026-10-08", "the hall roof leaks whenever it rains"));
    given.push((
        "cleo",
        "2026-10-08",
        "the hall roof leaks whenever it rains",
    ));
    let shared = lines(&given);
    let found = said(&shared, &cluster(&shared, BOUND, 0.25));
    assert_eq!(
        found.iter().filter(|(w, _)| w == "ana").count(),
        1,
        "{found:?}"
    );
}

/// Quiet writers have no pattern, so they count neither for a line being common nor against it.
#[test]
fn a_quiet_group_does_not_stop_common_speech() {
    let quiet: Vec<String> = (0..30).map(|i| format!("quiet{i:02}")).collect();
    let mut given = group();
    for writer in &quiet {
        given.push((writer, "2026-10-04", "is the meeting still on tonight"));
    }
    let given = lines(&given);
    let found = said(&given, &cluster(&given, BOUND, 0.25));
    assert!(
        found.iter().all(|(_, texts)| texts[0] != HELLO),
        "{found:?}"
    );
}

#[test]
fn quiet_writers_saying_a_line_do_not_make_it_common() {
    let quiet: Vec<String> = (0..30).map(|i| format!("quiet{i:02}")).collect();
    let mut given = group();
    for writer in &quiet {
        given.push((writer, "2026-10-04", OVEN));
    }
    let given = lines(&given);
    let found = said(&given, &cluster(&given, BOUND, 0.25));
    assert!(found.iter().any(|(_, texts)| texts[0] == OVEN), "{found:?}");
}

#[test]
fn one_line_writers_make_no_patterns() {
    let writers: Vec<String> = (0..300).map(|i| format!("w{i:03}")).collect();
    let given: Vec<_> = writers
        .iter()
        .map(|w| (w.as_str(), "2026-10-01", OVEN))
        .collect();
    assert_eq!(cluster(&lines(&given), BOUND, 0.25), []);
}

#[test]
fn a_link_alone_is_not_evidence_text() {
    assert!(!long_enough(
        "https://example.com/a/long/path/with/many/parts"
    ));
    assert!(!long_enough("see www.example.com"));
    assert!(long_enough("the bakery oven is broken"));
    assert!(!long_enough("the oven broke"));
}

#[test]
fn twelve_letters_count_only_in_unspaced_scripts() {
    assert!(long_enough("今日は仕事がとても忙しくて大変です"));
    assert!(long_enough("วันนี้งานยุ่งมากจริงๆเลย"));
    assert!(!long_enough("今日は忙しい"));
    assert!(!long_enough("abcdefghijklmnop"));
    assert!(!long_enough(
        "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}"
    ));
}
