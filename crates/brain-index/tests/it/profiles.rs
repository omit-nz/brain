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

/// A line within the bound of several clusters joins the one holding its nearest line, neither the
/// oldest nor the newest.
#[test]
fn a_line_joins_its_nearest_cluster() {
    let mut given = lines(&[
        ("ana", "2026-10-01", "first"),
        ("ana", "2026-10-02", "second"),
        ("ana", "2026-10-03", "third"),
        ("ana", "2026-10-04", "fourth"),
    ]);
    let vectors = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.5, 0.7, 0.5],
    ];
    for (line, v) in given.iter_mut().zip(vectors) {
        line.1 = v.to_vec();
    }
    assert_eq!(
        said(&given, &cluster(&given, 0.45, 0.25)),
        [(
            "ana".to_string(),
            vec!["second".to_string(), "fourth".to_string()]
        )]
    );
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

/// A pattern said by exactly the share of the writers with a pattern is not more than the share:
/// it stays.
#[test]
fn a_pattern_at_the_share_stays() {
    let roof = "the shop roof is leaking over the till again";
    let mut given = group();
    given.extend([
        ("ana", "2026-10-03", roof),
        ("ana", "2026-10-04", roof),
        ("ben", "2026-10-03", roof),
    ]);
    let given = lines(&given);
    let found = said(&given, &cluster(&given, BOUND, 0.25));
    assert!(
        found.contains(&("ana".to_string(), vec![roof.to_string(); 2])),
        "{found:?}"
    );
}

/// Lines of one day are read by time, not by key: a source's message ids need not follow time,
/// and the last line read is the one shown.
#[test]
fn a_day_is_read_by_time_not_by_key() {
    let later = "the bakery oven is broken again this week sadly";
    let mut given = lines(&[
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-02", OVEN),
        ("ana", "2026-10-02", later),
    ]);
    (given[1].0.at, given[1].0.msg_id) = (5, "m900".to_string());
    (given[2].0.at, given[2].0.msg_id) = (9, "m100".to_string());
    let found = cluster(&given, BOUND, 0.25);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(given[*found[0].lines.last().unwrap()].0.text, later);
}

/// Lines of one time are read by their key, chat before message id.
#[test]
fn one_time_is_read_by_chat_then_message_id() {
    let later = "the bakery oven is broken again this week sadly";
    let mut given = lines(&[
        ("ana", "2026-10-01", OVEN),
        ("ana", "2026-10-02", OVEN),
        ("ana", "2026-10-02", later),
    ]);
    (given[1].0.chat, given[1].0.at, given[1].0.msg_id) = (2, 5, "a".to_string());
    (given[2].0.chat, given[2].0.at, given[2].0.msg_id) = (1, 5, "b".to_string());
    let found = cluster(&given, BOUND, 0.25);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(given[*found[0].lines.last().unwrap()].0.chat, 2);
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
    assert!(!long_enough(
        "see https://a.example/x https://b.example/y www.c.example now"
    ));
    assert!(!long_enough("see www.a.example www.b.example now"));
    assert!(!long_enough("see WWW.A.EXAMPLE WWW.B.EXAMPLE now"));
    assert!(!long_enough("see (www.a.example) and (www.b.example) now"));
    assert!(!long_enough(
        "<HTTPS://A.EXAMPLE/X> \"ftp://b.example/y\" ok now"
    ));
    assert!(!long_enough("see http://a.example http://b.example now"));
    assert!(!long_enough(
        "see https://a.example/x\u{2026}https://b.example/y and now"
    ));
    assert!(!long_enough(
        "see www.a.example\u{2026}www.b.example and now"
    ));
    assert!(!long_enough(
        "\u{1F600} \u{1F600} \u{1F600} \u{1F600} -- !!"
    ));
}

#[test]
fn twelve_letters_count_only_in_unspaced_scripts() {
    assert!(long_enough("今日は仕事がとても忙しくて大変です"));
    assert!(long_enough("วันนี้งานยุ่งมากจริงๆเลย"));
    assert!(!long_enough("今日は忙しい"));
    assert!(long_enough("人々は毎日とても忙しいね"));
    assert!(long_enough("〇〇さんは毎日とても忙しい"));
    assert!(long_enough("〆切は明日までにお願いね"));
    assert!(long_enough("資料はhttps://example.jp/aにあります明日確認"));
    assert!(!long_enough("๑๒๓๔๕๖๗๘๙๐๑๒"));
    assert!(!long_enough("・・・・・・・・・・・・"));
    assert!(long_enough("Zoomの会議は来週の火曜日に変更になりました"));
    assert!(long_enough(
        "今日は仕事がとても忙しくて大変ですhttps://example.jp/a"
    ));
    assert!(long_enough("ｷｮｳﾊｼｺﾞﾄｶﾞﾄﾃﾓｲｿｶﾞｼｲﾃﾞｽ"));
    assert!(!long_enough("abcdefghijklmnop"));
    assert!(!long_enough(
        "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}"
    ));
}
