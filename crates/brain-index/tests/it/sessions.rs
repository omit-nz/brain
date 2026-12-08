use std::fs;
use std::path::{Path, PathBuf};

use brain_index::sessions::{Exchange, Hit, Parsed, Sessions, Switch, Taken, Which};
use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;

/// Noon here on a day of November 2026.
fn at(day: i8) -> Timestamp {
    let noon = date(2026, 11, day).at(12, 0, 0, 0);
    noon.to_zoned(TimeZone::system()).unwrap().timestamp()
}

fn day(day: i8) -> Date {
    date(2026, 11, day)
}

fn ex(uuid: &str, session: &str, on: i8, text: &str) -> Exchange {
    Exchange {
        uuid: uuid.into(),
        records: vec![uuid.into()],
        session: session.into(),
        cwd: Some("/work/kiln".into()),
        branch: None,
        at: at(on),
        until: at(on),
        agent: false,
        typed: false,
        text: text.into(),
        title: None,
    }
}

struct Store {
    dir: tempfile::TempDir,
    s: Sessions,
}

impl Store {
    /// A store switched on, today the 28th.
    fn new() -> Store {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Sessions::open(&dir.path().join("transcripts.db"), at(28), "1").unwrap();
        s.set_switch(Switch::On).unwrap();
        Store { dir, s }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("transcripts.db")
    }

    fn take(&mut self, file: &str, exchanges: Vec<Exchange>) -> Taken {
        self.titled(file, exchanges, Vec::new())
    }

    fn titled(
        &mut self,
        file: &str,
        exchanges: Vec<Exchange>,
        titles: Vec<(String, String, u8)>,
    ) -> Taken {
        let read = Parsed {
            exchanges,
            titles,
            withheld: 0,
            agents: false,
        };
        self.s.take_file(Path::new(file), (1, 1), &read).unwrap()
    }

    fn find(&self, query: &str) -> Vec<Hit> {
        self.s.search(query, 10, false, None).unwrap()
    }

    fn texts(&self, query: &str) -> Vec<String> {
        self.find(query).into_iter().map(|h| h.text).collect()
    }

    /// Whether the store's file or its log holds `needle` anywhere in its bytes.
    fn holds(&self, needle: &str) -> bool {
        ["transcripts.db", "transcripts.db-wal"]
            .iter()
            .filter_map(|name| fs::read(self.dir.path().join(name)).ok())
            .any(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
    }
}

#[test]
fn an_exchange_is_found_by_one_of_its_words() {
    let mut t = Store::new();
    t.titled(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "where is the glaze\n\non the top shelf")],
        vec![("s1".into(), "Glazes".into(), 1)],
    );
    let hits = t.find("which shelf holds the glazes?");
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.session, "s1");
    assert_eq!(hit.title.as_deref(), Some("Glazes"));
    assert_eq!(hit.cwd.as_deref(), Some("/work/kiln"));
    assert_eq!(hit.at, at(20));
    assert!(!hit.agent);
    assert!(hit.text.contains("top shelf"));
    assert_eq!(hit.score, None);
}

/// The folder a session works in names the work, so its name is found with what was said there;
/// a repo's main checkout names only the repo, so its name is not.
#[test]
fn a_session_is_found_by_the_name_of_its_folder() {
    let mut t = Store::new();
    let repo = t.dir.path().join("glaze-repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let mut worktree = ex("u1", "s1", 20, "plan approved, running its thirteen tasks");
    worktree.cwd = Some("/work/.claude/worktrees/deck-process".into());
    let mut checkout = ex("u2", "s2", 21, "the tests pass on main");
    checkout.cwd = Some(repo.to_string_lossy().into_owned());
    t.take("a.jsonl", vec![worktree, checkout]);
    let sessions = |q| t.find(q).into_iter().map(|h| h.session).collect::<Vec<_>>();
    assert_eq!(sessions("who is on the deck process"), ["s1"]);
    assert!(sessions("glaze repo").is_empty());
}

/// An exchange read again from another folder is found by that folder's name, not the old one's.
#[test]
fn an_exchange_read_from_another_folder_takes_its_name() {
    let mut t = Store::new();
    let mut first = ex("u1", "s1", 20, "plan approved");
    first.cwd = Some("/work/.claude/worktrees/deck-process".into());
    t.take("a.jsonl", vec![first.clone()]);
    first.cwd = Some("/work/.claude/worktrees/glaze_chart".into());
    t.take("a.jsonl", vec![first]);
    assert!(t.find("deck process").is_empty());
    assert_eq!(t.texts("glaze chart"), ["plan approved"]);
}

/// Exchanges said in `folder`, one session each, for the judged searches below.
fn in_folder(folder: &str, said: &[(&str, &str, i8, &str)]) -> Vec<Exchange> {
    said.iter()
        .map(|&(uuid, session, on, text)| {
            let mut e = ex(uuid, session, on, text);
            e.cwd = Some(format!("/work/.claude/worktrees/{folder}"));
            e
        })
        .collect()
}

fn judged(t: &Store, query: &str) -> Vec<String> {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    t.s.search(query, 10, true, None)
        .unwrap()
        .into_iter()
        .map(|h| h.session)
        .collect()
}

/// Two sessions in a folder talking about its work, and one that only says what it is doing.
fn deck_process() -> Store {
    let mut t = Store::new();
    let mut said = Vec::new();
    for n in 0..7 {
        let uuid = format!("a{n}");
        said.push((
            uuid,
            "talk",
            1 + n,
            "the deck process spec: the price is one slide in the main deck",
        ));
    }
    for n in 0..6 {
        let uuid = format!("b{n}");
        said.push((
            uuid,
            "chief",
            8 + n,
            "the deck process walk is done and the plan is on its way",
        ));
    }
    let mut said: Vec<(&str, &str, i8, &str)> = said
        .iter()
        .map(|(u, s, on, text)| (u.as_str(), *s, *on, *text))
        .collect();
    said.push((
        "c0",
        "building",
        20,
        "Plan approved, so I'm running it inline, 13 tasks. The branch is behind main, so I'm \
         merging main first.\n\nBaseline: 102 of 102 slides tests pass.",
    ));
    t.take("a.jsonl", in_folder("deck-process", &said));
    t
}

/// Case 26: the session building in a folder is found by a question naming the folder, though
/// nothing said in it names the work, and the folder's longer sessions do not fill every place.
#[test]
fn a_question_naming_a_folder_finds_the_session_working_in_it() {
    let t = deck_process();
    let found = judged(&t, "who is working on deck process right now");
    assert!(found.contains(&"building".to_string()), "{found:?}");
    assert_eq!(
        found.iter().filter(|s| *s == "talk").count(),
        1,
        "{found:?}"
    );
}

/// A folder's words are matched as the index matches words, marks and endings aside.
#[test]
fn a_folder_is_named_as_the_index_reads_words() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        in_folder(
            "café-roster",
            &[(
                "c0",
                "building",
                20,
                "Plan approved, so I'm running it inline, 13 tasks. Baseline: 102 of 102 tests pass.",
            )],
        ),
    );
    let found = judged(&t, "who is working on the cafe rosters right now");
    assert_eq!(found, ["building"]);
}

/// A long question naming no folder keeps the floor: an exchange it judges off-topic stays out.
#[test]
fn a_question_naming_no_folder_keeps_the_floor() {
    let t = deck_process();
    let found = judged(&t, "which tests are failing on the slides branch today");
    assert!(!found.contains(&"talk".to_string()), "{found:?}");
}

/// A question naming a folder and more lists the folder's sessions below an exchange that says
/// the rest of it.
#[test]
fn a_folder_named_in_a_question_ranks_below_what_answers_it() {
    let mut t = deck_process();
    t.take(
        "b.jsonl",
        vec![ex(
            "p0",
            "pricing",
            21,
            "what did we decide about deck process pricing\n\n5% of net revenue with a $1,500 floor",
        )],
    );
    let found = judged(&t, "what did we decide about deck process pricing");
    assert_eq!(
        found.first().map(String::as_str),
        Some("pricing"),
        "{found:?}"
    );
    assert!(found.contains(&"building".to_string()), "{found:?}");
}

/// A folder named in one word is a common word, not the name of a piece of work: a question
/// holding it keeps the floor, in a project folder as in a checkout's subfolder.
#[test]
fn a_one_word_folder_named_in_a_question_keeps_the_floor() {
    let mut t = Store::new();
    let mut crates = ex("u2", "s2", 20, "the tests pass on main, merging now");
    crates.cwd = Some("/work/glaze-repo/crates".into());
    t.take(
        "a.jsonl",
        vec![
            ex(
                "u1",
                "s1",
                20,
                "what colour should the kiln shed door be\n\ngreen would suit it",
            ),
            crates,
        ],
    );
    assert_eq!(
        judged(&t, "which rust crates fire the glaze in the kiln"),
        Vec::<String>::new()
    );
}

/// A short search naming a one-word folder keeps the floor too: holding its words means saying
/// them, not working in a folder called that.
#[test]
fn a_short_search_naming_a_one_word_folder_keeps_the_floor() {
    let mut t = Store::new();
    let mut crates = ex("u1", "s1", 20, "the tests pass on main, merging now");
    crates.cwd = Some("/work/glaze-repo/crates".into());
    let mut documents = ex("u2", "s2", 20, "the tests pass on main, merging now");
    documents.cwd = Some("/Users/someone/Documents".into());
    t.take("a.jsonl", vec![crates, documents]);
    for words in ["crates", "documents", "my documents"] {
        assert_eq!(judged(&t, words), Vec::<String>::new(), "{words}");
    }
}

/// A session is judged by more than the exchange holding the most of the question's words, so a
/// log that repeats them never hides the answer said beside it.
#[test]
fn a_session_is_judged_by_its_answer_not_its_busiest_words() {
    let mut t = Store::new();
    let soup = "glaze firing check ok\n".repeat(12);
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s", 20, &format!("run the glaze firing\n\n{soup}")),
            ex(
                "u2",
                "s",
                21,
                "and the kiln for the pots?\n\nWe decided on 1222 C for the glaze.",
            ),
        ],
    );
    let hits =
        t.s.search(
            "what did we decide about the glaze firing temperature",
            10,
            true,
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].text.contains("1222"), "{hits:?}");
}

/// Talk that names nothing anyone asks about, so a store has the size of a real one.
fn filler(n: usize) -> Vec<Exchange> {
    (0..n)
        .map(|i| {
            ex(
                &format!("f{i}"),
                &format!("f{}", i / 4),
                3,
                "the kettle is on and the cat wants feeding",
            )
        })
        .collect()
}

/// A few exchanges that repeat a question's words never keep their session's answer from being
/// judged.
#[test]
fn a_session_answer_is_judged_behind_its_busier_exchanges() {
    let mut t = Store::new();
    let soup = "glaze firing check ok\n".repeat(12);
    let mut said = filler(200);
    for n in 0..4 {
        said.push(ex(
            &format!("l{n}"),
            "s",
            20,
            &format!("run the glaze firing\n\n{soup}"),
        ));
    }
    said.push(ex(
        "a0",
        "s",
        21,
        "and the kiln for the pots?\n\nWe decided on 1222 C for the glaze.",
    ));
    t.take("a.jsonl", said);
    let hits =
        t.s.search(
            "what did we decide about the glaze firing temperature",
            10,
            true,
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].text.contains("1222"), "{hits:?}");
}

/// Other sessions sharing one common word with a question never push a session's answer, behind
/// its busier exchanges, out of the judging.
#[test]
fn a_session_answer_is_judged_behind_other_sessions_sharing_a_word() {
    let mut t = Store::new();
    let soup = "glaze firing check ok\n".repeat(12);
    let mut said = filler(200);
    for n in 0..30 {
        said.push(ex(
            &format!("o{n}"),
            &format!("o{}", n / 3),
            19,
            "we decided to push the branch after the tests passed",
        ));
    }
    for n in 0..4 {
        said.push(ex(
            &format!("l{n}"),
            "s",
            20,
            &format!("run the glaze firing\n\n{soup}"),
        ));
    }
    said.push(ex(
        "a0",
        "s",
        21,
        "and the kiln for the pots?\n\nWe decided on 1222 C for the glaze.",
    ));
    t.take("a.jsonl", said);
    let hits =
        t.s.search(
            "what did we decide about the glaze firing temperature",
            10,
            true,
            None,
        )
        .unwrap();
    assert_eq!(
        hits.first().map(|h| h.session.as_str()),
        Some("s"),
        "{hits:?}"
    );
    assert!(hits[0].text.contains("1222"), "{hits:?}");
}

/// The session working in a named folder now is found however many older, shorter sessions
/// worked there before it.
#[test]
fn the_newest_session_in_a_named_folder_is_found_behind_older_ones() {
    let mut t = Store::new();
    let older: Vec<(String, String)> = (0..12)
        .map(|n| (format!("k{n}"), format!("old{n}")))
        .collect();
    let mut said: Vec<(&str, &str, i8, &str)> = older
        .iter()
        .map(|(u, s)| (u.as_str(), s.as_str(), 10, "ok, merged it"))
        .collect();
    said.push((
        "c0",
        "building",
        27,
        "Plan approved, so I'm running it inline, 13 tasks. The branch is behind main, so I'm \
         merging main first.\n\nBaseline: 102 of 102 slides tests pass.",
    ));
    t.take("a.jsonl", in_folder("deck-process", &said));
    let found = judged(&t, "who is working on deck process right now");
    assert_eq!(
        found.first().map(String::as_str),
        Some("building"),
        "{found:?}"
    );
}

/// A folder sharing a word with a question never crowds out an answer said in another folder.
#[test]
fn a_busy_folder_never_crowds_out_an_answer_elsewhere() {
    let mut t = Store::new();
    let mut said = filler(200);
    let busy: Vec<(String, String)> = (0..60)
        .map(|n| (format!("d{n}"), format!("deck{}", n / 3)))
        .collect();
    let busy: Vec<(&str, &str, i8, &str)> = busy
        .iter()
        .map(|(u, s)| {
            (
                u.as_str(),
                s.as_str(),
                20,
                "we decided to push the branch after the tests passed",
            )
        })
        .collect();
    said.extend(in_folder("deck-process", &busy));
    said.push(ex(
        "k0",
        "kiln",
        21,
        &format!(
            "what did we land on for the slides\n\nWe decided the deck pricing is 5% of net revenue \
         with a $1,500 floor, shown on one slide near the end, after the case studies and before \
         the team page, so the number lands once the buyer has seen the work. The floor covers \
         the setup and the first month of hosting, and anything past it is billed as it happens. \
         Nothing else on the deck names a price, and the proposal repeats it word for word.\n\n{}",
            "Then we went through the rest of the slides one at a time and tidied the wording. "
                .repeat(25)
        ),
    ));
    t.take("a.jsonl", said);
    assert_eq!(
        judged(&t, "what did we decide about deck pricing")
            .first()
            .map(String::as_str),
        Some("kiln")
    );
}

/// Each session is listed by its best exchange before the candidates are cut, so a long session
/// in a folder never pushes another session there out of the list.
#[test]
fn a_long_session_leaves_room_for_another() {
    let mut t = Store::new();
    let mut said: Vec<Exchange> = (0..40)
        .map(|n| {
            ex(
                &format!("a{n}"),
                "long",
                20,
                "deck process, deck process, the deck process",
            )
        })
        .collect();
    said.push(ex("b0", "other", 1, "working on the deck process"));
    t.take("a.jsonl", said);
    let mut found: Vec<String> = t
        .find("deck process")
        .into_iter()
        .map(|h| h.session)
        .collect();
    found.sort();
    assert_eq!(found, ["long", "other"]);
}

/// A session never finds itself: what it is asking now is not an answer to it.
#[test]
fn a_search_leaves_out_the_session_asking() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, "where is the glaze\n\non the top shelf"),
            ex("u2", "s2", 21, "where is the glaze\n\nin the kiln shed"),
        ],
    );
    let hits = t.s.search("glaze", 10, false, Some("s1")).unwrap();
    let sessions: Vec<&str> = hits.iter().map(|h| h.session.as_str()).collect();
    assert_eq!(sessions, ["s2"]);
}

#[test]
fn a_query_of_stopwords_finds_nothing() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "this is the one that we had")],
    );
    assert!(t.find("what is the").is_empty());
    assert!(t.find("").is_empty());
    assert!(t.find("\"AND NOT (").is_empty());
}

#[test]
fn an_unrelated_exchange_falls_below_the_floor() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex(
                "u1",
                "s1",
                20,
                "how hot does the kiln get for a glaze firing\n\n1240 degrees",
            ),
            ex(
                "u2",
                "s2",
                20,
                "what colour should the kiln shed door be\n\ngreen would suit it",
            ),
        ],
    );
    let hits =
        t.s.search(
            "what temperature is the glaze fired at in the kiln",
            10,
            true,
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].session, "s1");
    assert!(hits[0].score.is_some_and(|score| score >= 0.0));
}

/// Notes' rule for a short search holds for past sessions too: three words or fewer keep the
/// exchanges holding every one that names something, though the cross-encoder puts them under the
/// floor. Anything longer, or a word none holds, is judged as before.
#[test]
fn a_short_search_keeps_the_exchanges_holding_its_words() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex(
                "u1",
                "s1",
                20,
                "the plumber wants a booking form and asked for a meeting next Thursday\n\nI will draft it",
            ),
            ex("u2", "s2", 21, "prune the apple trees in July\n\nnoted"),
        ],
    );
    let found = |words: &str| -> Vec<String> {
        let hits = t.s.search(words, 10, true, None).unwrap();
        assert!(hits.iter().all(|h| h.score.is_some()), "{words}");
        hits.into_iter().map(|h| h.session).collect()
    };
    for words in ["meeting", "our - meeting", "booking form thursday"] {
        assert_eq!(found(words), ["s1"], "{words}");
    }
    // "the?" reaches the judging, unlike "what is the", and names nothing to hold.
    for words in [
        "meeting zeppelin",
        "next draft will form",
        "what is the",
        "the?",
    ] {
        assert_eq!(found(words), Vec::<String>::new(), "{words}");
    }
}

/// An AI tool can send any text, and SQLite reads a NUL as the end of a string.
#[test]
fn a_nul_in_a_query_separates_words() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "where is the glaze")]);
    assert_eq!(t.texts("glaze\0shelf").len(), 1);
}

#[test]
fn reading_again_replaces_an_exchange() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let mut longer = ex("u1", "s1", 20, "glaze shelf by the window");
    longer.records.push("a1".into());
    t.take("a.jsonl", vec![longer]);
    assert_eq!(t.texts("glaze"), ["glaze shelf by the window"]);
}

/// A fork holds the same records under another session id, and may hold fewer of them.
#[test]
fn a_shorter_copy_never_replaces_a_longer_one() {
    let mut long = ex("u1", "s1", 20, "glaze shelf and the whole answer");
    long.records.push("a1".into());
    let short = ex("u1", "s2", 20, "glaze shelf");
    for (first, then) in [(&long, &short), (&short, &long)] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![first.clone()]);
        t.take("b.jsonl", vec![then.clone()]);
        assert_eq!(t.texts("glaze"), [long.text.clone()]);
    }
    for session in ["s1", "s2"] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![long.clone()]);
        t.take("b.jsonl", vec![short.clone()]);
        let gone =
            t.s.delete(&Which::Session(session.into()), &Default::default(), at(28))
                .unwrap();
        assert_eq!(gone.exchanges, 1, "{session}");
        assert!(t.find("glaze").is_empty(), "{session}");
    }
}

/// A longer file read again holds its own records, whatever a fork of it added.
#[test]
fn a_fork_with_its_own_answer_never_pins_the_first() {
    let mut t = Store::new();
    let mut first = ex("u1", "s1", 20, "glaze shelf, first answer");
    first.records.push("a1".into());
    let mut fork = ex("u1", "s2", 20, "glaze shelf, another answer");
    fork.records.push("b1".into());
    t.take("a.jsonl", vec![first.clone()]);
    t.take("b.jsonl", vec![fork]);
    assert_eq!(t.texts("glaze"), [first.text.clone()]);
    first.records.push("a2".into());
    first.text = "glaze shelf, first answer, and more".into();
    t.take("a.jsonl", vec![first.clone()]);
    assert_eq!(t.texts("glaze"), [first.text.clone()]);
    // A record first seen in the fork is one of the text kept once a longer reading holds it.
    let mut both = first.clone();
    both.records.push("b1".into());
    both.text = "glaze shelf, both answers".into();
    t.take("a.jsonl", vec![both.clone()]);
    t.take("a.jsonl", vec![first]);
    assert_eq!(t.texts("glaze"), [both.text]);
}

#[test]
fn a_title_goes_with_its_last_exchange() {
    let one = || {
        let mut t = Store::new();
        t.titled(
            "a.jsonl",
            vec![ex("u1", "s1", 2, "glaze shelf")],
            vec![("s1".into(), "qzvx7title".into(), 2)],
        );
        assert!(t.holds("qzvx7title"));
        t
    };
    let mut t = one();
    assert_eq!(t.s.skip(Path::new("/work/kiln")).unwrap().exchanges, 1);
    assert!(!t.holds("qzvx7title"), "after skip");
    let mut t = one();
    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    assert!(!t.holds("qzvx7title"), "after delete");
    let mut t = one();
    t.s.set_days(7).unwrap();
    assert_eq!(t.s.prune(at(28)).unwrap(), 1);
    assert!(!t.holds("qzvx7title"), "after prune");
}

#[test]
fn a_paused_store_marks_no_file_read() {
    let mut t = Store::new();
    t.s.set_paused(true).unwrap();
    assert_eq!(
        t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]),
        Taken::Off
    );
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
    t.s.set_paused(false).unwrap();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]);
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), Some((1, 1)));
    t.s.forget_reads().unwrap();
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
}

#[test]
fn off_or_paused_refuses_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Sessions::open(&dir.path().join("transcripts.db"), at(28), "1").unwrap();
    let read = Parsed {
        exchanges: vec![ex("u1", "s1", 20, "glaze")],
        titles: vec![("s1".into(), "Glazes".into(), 1)],
        withheld: 0,
        agents: false,
    };
    // Never asked reads as off.
    assert_eq!(s.settings().unwrap().switch, None);
    for switch in [None, Some(Switch::Off)] {
        if let Some(switch) = switch {
            s.set_switch(switch).unwrap();
        }
        let taken = s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
        assert_eq!(taken, Taken::Off);
    }
    s.set_switch(Switch::On).unwrap();
    s.set_paused(true).unwrap();
    let taken = s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
    assert_eq!(taken, Taken::Off);
    assert!(s.search("glaze", 10, false, None).unwrap().is_empty());
}

#[test]
fn a_deleted_exchange_leaves_no_bytes_in_the_store_or_its_log() {
    let mut t = Store::new();
    // Held open, so closing the writer never folds the log away by itself.
    let other = rusqlite::Connection::open(t.path()).unwrap();
    other
        .query_row("SELECT count(*) FROM exchanges", [], |r| r.get::<_, i64>(0))
        .unwrap();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
    );
    // A second, so the index keeps a segment that held the deleted words.
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    assert!(t.holds("qzvx7word"));
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert!(!gone.log_kept);
    assert!(!t.holds("qzvx7word"));
    drop(other);
}

#[test]
fn a_tombstoned_session_or_range_is_refused() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 10, "glaze one"),
            ex("u2", "s2", 12, "glaze two"),
        ],
    );
    let preview =
        t.s.preview(
            &Which::Days {
                from: day(12),
                to: day(13),
                folders: Vec::new(),
            },
            &Default::default(),
        )
        .unwrap();
    assert_eq!(preview.exchanges, 1);
    assert_eq!(preview.sessions, ["s2"]);
    assert_eq!(preview.by_folder.get("/work/kiln"), Some(&1));
    assert_eq!(t.find("glaze").len(), 2, "a preview deletes nothing");

    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    t.s.delete(
        &Which::Days {
            from: day(12),
            to: day(13),
            folders: vec!["/work/kiln".into()],
        },
        &Default::default(),
        at(28),
    )
    .unwrap();
    assert!(t.find("glaze").is_empty());

    // The same records under another session id, new records of the deleted session, and a
    // new record dated inside the deleted days under the named folder.
    let mut other_folder = ex("u6", "s6", 13, "glaze in another folder");
    other_folder.cwd = Some("/work/loom".into());
    let taken = t.take(
        "b.jsonl",
        vec![
            ex("u1", "s9", 10, "glaze copied by a fork"),
            ex("u3", "s1", 20, "glaze said later in the deleted session"),
            ex("u4", "s4", 13, "glaze dated inside the deleted days"),
            ex("u5", "s5", 14, "glaze after the days"),
            other_folder,
        ],
    );
    assert_eq!(
        taken,
        Taken::Read {
            stored: 2,
            refused: 3
        }
    );
    let mut texts = t.texts("glaze");
    texts.sort();
    assert_eq!(texts, ["glaze after the days", "glaze in another folder"]);
}

/// An answer that went on into a later day is words said that day: deleting the day takes it,
/// and a copy read again is refused.
#[test]
fn deleting_a_day_takes_what_was_said_on_it_whenever_it_began() {
    let mut t = Store::new();
    let mut long = ex("u1", "s1", 10, "glaze, finished two days later");
    long.until = at(12);
    t.take(
        "a.jsonl",
        vec![long.clone(), ex("u2", "s2", 14, "glaze after")],
    );
    let day_of = |d: i8| Which::Days {
        from: day(d),
        to: day(d),
        folders: Vec::new(),
    };
    assert_eq!(
        t.s.preview(&day_of(9), &Default::default())
            .unwrap()
            .exchanges,
        0
    );
    assert_eq!(
        t.s.preview(&day_of(13), &Default::default())
            .unwrap()
            .exchanges,
        0
    );
    for on in [10, 11, 12] {
        assert_eq!(
            t.s.preview(&day_of(on), &Default::default())
                .unwrap()
                .exchanges,
            1,
            "{on}"
        );
    }
    t.s.delete(&day_of(12), &Default::default(), at(28))
        .unwrap();
    assert_eq!(t.texts("glaze"), ["glaze after"]);
    // The same span under another record, as a rewritten file would give.
    long.uuid = "u9".into();
    long.records = vec!["u9".into()];
    t.take("b.jsonl", vec![long]);
    assert_eq!(t.texts("glaze"), ["glaze after"]);
}

/// A session deleted before any of it was read is still never read.
#[test]
fn a_session_deleted_before_it_was_read_is_refused() {
    let mut t = Store::new();
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert_eq!(gone.exchanges, 0);
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]);
    assert!(t.find("glaze").is_empty());
}

#[test]
fn a_skipped_folder_takes_what_is_under_it() {
    let mut t = Store::new();
    let in_folder = |uuid: &str, cwd: &str| {
        let mut e = ex(uuid, uuid, 20, &format!("glaze {uuid}"));
        e.cwd = Some(cwd.into());
        e
    };
    let all = vec![
        in_folder("top", "/work/kiln"),
        in_folder("under", "/work/kiln/.claude/worktrees/a"),
        in_folder("beside", "/work/kiln-shed"),
    ];
    t.take("a.jsonl", all.clone());
    assert_eq!(t.s.skip(Path::new("/work/kiln")).unwrap().exchanges, 2);
    assert_eq!(t.texts("glaze"), ["glaze beside"]);
    assert_eq!(t.s.skipped().unwrap(), [PathBuf::from("/work/kiln")]);
    t.take("a.jsonl", all.clone());
    assert_eq!(t.texts("glaze"), ["glaze beside"]);
    t.s.unskip(Path::new("/work/kiln")).unwrap();
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
    t.take("a.jsonl", all);
    assert_eq!(t.find("glaze").len(), 3);
}

#[test]
fn pruning_drops_what_is_older_than_the_window() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, "glaze old"),
            ex("u2", "s2", 27, "glaze new"),
        ],
    );
    t.s.set_days(7).unwrap();
    assert_eq!(t.s.prune(at(28)).unwrap(), 1);
    assert_eq!(t.texts("glaze"), ["glaze new"]);
    // And what is older is never taken in.
    let taken = t.take("b.jsonl", vec![ex("u3", "s3", 20, "glaze old again")]);
    assert_eq!(
        taken,
        Taken::Read {
            stored: 0,
            refused: 1
        }
    );
}

#[test]
fn a_new_version_drops_what_now_holds_a_secret() {
    let mut t = Store::new();
    let secret = format!("password={}", "q7".repeat(6));
    t.titled(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, &format!("glaze {secret}")),
            ex("u2", "s2", 20, "glaze shelf"),
            ex("u3", "s3", 20, "glaze kiln"),
        ],
        vec![("s3".into(), format!("about {secret}"), 2)],
    );
    let again = Sessions::open(&t.path(), at(28), "1").unwrap();
    assert_eq!(again.search("glaze", 10, false, None).unwrap().len(), 3);
    let newer = Sessions::open(&t.path(), at(28), "2").unwrap();
    let mut left = newer.search("glaze", 10, false, None).unwrap();
    left.sort_by(|a, b| a.session.cmp(&b.session));
    let kept: Vec<_> = left
        .iter()
        .map(|h| (h.session.as_str(), &h.title))
        .collect();
    assert_eq!(kept, [("s2", &None), ("s3", &None)]);
    assert!(!t.holds(&secret));
}

#[test]
fn days_outside_7_to_365_read_as_the_nearest() {
    let mut t = Store::new();
    assert_eq!(t.s.settings().unwrap().days, 90);
    for (set, read) in [(1, 7), (7, 7), (200, 200), (365, 365), (9999, 365)] {
        t.s.set_days(set).unwrap();
        assert_eq!(t.s.settings().unwrap().days, read);
    }
}

#[test]
fn a_lower_title_never_replaces_a_higher() {
    let mut t = Store::new();
    let title = |t: &mut Store, text: &str, rank: u8| {
        t.titled(
            "a.jsonl",
            vec![ex("u1", "s1", 20, "glaze")],
            vec![("s1".into(), text.into(), rank)],
        );
        t.find("glaze")[0].title.clone().unwrap()
    };
    assert_eq!(title(&mut t, "first turn", 0), "first turn");
    assert_eq!(title(&mut t, "made by the model", 1), "made by the model");
    assert_eq!(
        title(&mut t, "named by the person", 2),
        "named by the person"
    );
    assert_eq!(title(&mut t, "made again", 1), "named by the person");
    assert_eq!(title(&mut t, "named again", 2), "named again");
}

/// A title is a session's own: an agent's briefing never names it, and dropping agent rows
/// takes nothing else.
#[test]
fn agent_rows_give_no_title_and_drop_apart() {
    let mut t = Store::new();
    let mut agent = ex("a1", "s1", 20, "glaze briefing for an agent");
    agent.agent = true;
    t.titled(
        "s1/agent.jsonl",
        vec![agent],
        vec![("s1".into(), "Briefing".into(), 0)],
    );
    assert_eq!(t.find("glaze")[0].title, None);
    t.titled(
        "s1.jsonl",
        vec![ex("u1", "s1", 20, "glaze question")],
        vec![("s1".into(), "Glazes".into(), 0)],
    );
    assert_eq!(t.s.drop_agents().unwrap().exchanges, 1);
    let left = t.find("glaze");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].title.as_deref(), Some("Glazes"));
}

/// What agents said is read under one choice and written under the same, or not at all.
#[test]
fn a_choice_about_agents_made_under_a_read_holds() {
    let mut t = Store::new();
    let mut said = ex("u1", "s1", 20, "glaze from an agent");
    said.agent = true;
    for (parsed, chosen) in [(true, false), (false, true)] {
        t.s.set_agents(chosen).unwrap();
        let read = Parsed {
            exchanges: vec![said.clone()],
            agents: parsed,
            ..Parsed::default()
        };
        let taken = t.s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
        assert_eq!(taken, Taken::Off, "{parsed} {chosen}");
        assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
        assert!(t.find("glaze").is_empty());
    }
}

/// A file read again as it was leaves the full text index as it was.
#[test]
fn reading_the_same_words_again_rewrites_no_index() {
    let mut t = Store::new();
    let said = vec![
        ex("u1", "s1", 20, "glaze shelf"),
        ex("u2", "s2", 20, "kiln door"),
    ];
    t.take("a.jsonl", said.clone());
    let index = |t: &Store| -> Vec<(i64, Vec<u8>)> {
        let conn = rusqlite::Connection::open(t.path()).unwrap();
        let mut st = conn
            .prepare("SELECT id, block FROM exchanges_fts_data ORDER BY id")
            .unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let before = index(&t);
    t.take("a.jsonl", said);
    assert_eq!(index(&t), before);
}

/// What the person typed, `minute` minutes past noon on the 20th.
fn typed(uuid: &str, minute: i64, folder: &str, branch: Option<&str>) -> Exchange {
    let said = at(20) + jiff::SignedDuration::from_mins(minute);
    Exchange {
        cwd: Some(folder.into()),
        branch: branch.map(String::from),
        at: said,
        until: said,
        typed: true,
        ..ex(uuid, "s1", 20, "words")
    }
}

#[test]
fn typed_before_takes_the_newest_typed_exchange_in_the_window() {
    let mut store = Store::new();
    let unasked = Exchange {
        typed: false,
        ..typed("u3", 8, "/work/other", None)
    };
    store.take(
        "a.jsonl",
        vec![
            typed("u1", 0, "/work/kiln", None),
            typed("u2", 5, "/work/bolt", Some("fix/glaze")),
            unasked,
        ],
    );
    let ms = |minute: i64| (at(20) + jiff::SignedDuration::from_mins(minute)).as_millisecond();
    let before = |minute: i64| store.s.typed_before(ms(minute), 600_000).unwrap();
    let got = before(9).unwrap();
    assert_eq!(got.cwd.as_deref(), Some("/work/bolt"));
    assert_eq!(got.branch.as_deref(), Some("fix/glaze"));
    // One typed after the moment asked about is not before it.
    assert_eq!(before(4).unwrap().cwd.as_deref(), Some("/work/kiln"));
    // The window's first instant is inside it; one millisecond later is not.
    assert_eq!(before(15).unwrap().cwd.as_deref(), Some("/work/bolt"));
    assert!(store.s.typed_before(ms(15) + 1, 600_000).unwrap().is_none());
}

/// A copy of a session that holds an exchange as its first never takes away what a fuller
/// file said of it, whichever is read first.
#[test]
fn a_copy_never_takes_the_typed_flag_away() {
    for copy_first in [true, false] {
        let mut store = Store::new();
        let full = typed("u1", 0, "/work/kiln", None);
        let copy = Exchange {
            typed: false,
            ..full.clone()
        };
        let (first, second) = if copy_first {
            (copy, full)
        } else {
            (full, copy)
        };
        store.take("a.jsonl", vec![first]);
        store.take("b.jsonl", vec![second]);
        let ms = at(20).as_millisecond();
        assert!(
            store.s.typed_before(ms, 1).unwrap().is_some(),
            "{copy_first}"
        );
    }
}

const FIRST_SCHEMA: &str = include_str!("../../migrations/sessions/0001_sessions.sql");

#[test]
fn typed_migration_reads_every_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.db");
    let old =
        brain_index::db::open(&path, &[FIRST_SCHEMA], brain_index::db::Durability::Normal).unwrap();
    old.execute_batch(
        "INSERT INTO reads(file, size, mtime_ns, withheld) VALUES ('a.jsonl', 1, 1, 0);
         INSERT INTO exchanges(uuid, session, at, until, agent, text)
         VALUES ('u1', 's1', 1, 1, 0, 'said before the flag');",
    )
    .unwrap();
    drop(old);
    let s = Sessions::open(&path, at(28), "1").unwrap();
    assert_eq!(s.read_state(Path::new("a.jsonl")).unwrap(), None);
    // What was stored before is kept, typed by nobody until its file is read again.
    assert_eq!(s.counts().unwrap().exchanges, 1);
    assert!(s.typed_before(1, 1).unwrap().is_none());
}

const TYPED_SCHEMA: &str = include_str!("../../migrations/sessions/0002_typed.sql");

/// What a store held before folders were searched is searched by its folder's words once it is
/// opened, whether or not reading is on, and its words are still found.
#[test]
fn folder_migration_fills_what_was_stored_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.db");
    let old = brain_index::db::open(
        &path,
        &[FIRST_SCHEMA, TYPED_SCHEMA],
        brain_index::db::Durability::Normal,
    )
    .unwrap();
    old.execute_batch(
        "INSERT INTO exchanges(uuid, session, cwd, at, until, agent, text)
         VALUES ('u1', 's1', '/work/.claude/worktrees/deck-process', 1, 1, 0,
                 'said before the folder');",
    )
    .unwrap();
    drop(old);
    let s = Sessions::open(&path, at(28), "1").unwrap();
    for words in ["deck process", "said before"] {
        let found: Vec<String> = s
            .search(words, 10, false, None)
            .unwrap()
            .into_iter()
            .map(|h| h.session)
            .collect();
        assert_eq!(found, ["s1"], "{words}");
    }
}

/// A store whose every folder is worked out opens while another process is writing: a search
/// never waits on the daemon.
#[test]
fn opening_a_filled_store_waits_for_no_writer() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "where is the glaze")]);
    let writer = rusqlite::Connection::open(t.path()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    Sessions::open(&t.path(), at(28), "1").unwrap();
}

/// The last released brain knows one migration: it refuses the store.
#[test]
fn old_daemon_refuses_typed_store() {
    let store = Store::new();
    let err = brain_index::db::open(
        &store.path(),
        &[FIRST_SCHEMA],
        brain_index::db::Durability::Normal,
    )
    .unwrap_err();
    assert!(
        err.downcast_ref::<brain_index::sessions::Newer>().is_some(),
        "{err:#}"
    );
}

#[test]
fn opening_only_an_existing_store_makes_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.db");
    assert!(
        Sessions::open_existing(&path, at(28), "1")
            .unwrap()
            .is_none()
    );
    assert!(!path.exists());
    drop(Sessions::open(&path, at(28), "1").unwrap());
    assert!(
        Sessions::open_existing(&path, at(28), "1")
            .unwrap()
            .is_some()
    );
}
