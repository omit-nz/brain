use brain_serve::{Refused, build};
use sha2::Digest;

use crate::{at, models, release, today};

const CAPITAL: &str = "# France\n\nParis is the capital and largest city of France.\n";

fn long_note() -> String {
    format!(
        "# Filler\n\n{}\n",
        "Sentence number 0 says nothing of capitals, only of filler words and more filler. Sentence number 1 says nothing of capitals, only of filler words and more filler. Sentence number 2 says nothing of capitals, only of filler words and more filler. Sentence number 3 says nothing of capitals, only of filler words and more filler. Sentence number 4 says nothing of capitals, only of filler words and more filler. Sentence number 5 says nothing of capitals, only of filler words and more filler. Sentence number 6 says nothing of capitals, only of filler words and more filler. Sentence number 7 says nothing of capitals, only of filler words and more filler. Sentence number 8 says nothing of capitals, only of filler words and more filler. Sentence number 9 says nothing of capitals, only of filler words and more filler. Sentence number 10 says nothing of capitals, only of filler words and more filler. Sentence number 11 says nothing of capitals, only of filler words and more filler. Sentence number 12 says nothing of capitals, only of filler words and more filler. Sentence number 13 says nothing of capitals, only of filler words and more filler. Sentence number 14 says nothing of capitals, only of filler words and more filler. Sentence number 15 says nothing of capitals, only of filler words and more filler. Sentence number 16 says nothing of capitals, only of filler words and more filler. Sentence number 17 says nothing of capitals, only of filler words and more filler. Sentence number 18 says nothing of capitals, only of filler words and more filler. Sentence number 19 says nothing of capitals, only of filler words and more filler. Sentence number 20 says nothing of capitals, only of filler words and more filler. Sentence number 21 says nothing of capitals, only of filler words and more filler. Sentence number 22 says nothing of capitals, only of filler words and more filler. Sentence number 23 says nothing of capitals, only of filler words and more filler. Sentence number 24 says nothing of capitals, only of filler words and more filler. Sentence number 25 says nothing of capitals, only of filler words and more filler. Sentence number 26 says nothing of capitals, only of filler words and more filler. Sentence number 27 says nothing of capitals, only of filler words and more filler. Sentence number 28 says nothing of capitals, only of filler words and more filler. Sentence number 29 says nothing of capitals, only of filler words and more filler. Sentence number 30 says nothing of capitals, only of filler words and more filler. Sentence number 31 says nothing of capitals, only of filler words and more filler. Sentence number 32 says nothing of capitals, only of filler words and more filler. Sentence number 33 says nothing of capitals, only of filler words and more filler. Sentence number 34 says nothing of capitals, only of filler words and more filler. Sentence number 35 says nothing of capitals, only of filler words and more filler. Sentence number 36 says nothing of capitals, only of filler words and more filler. Sentence number 37 says nothing of capitals, only of filler words and more filler. Sentence number 38 says nothing of capitals, only of filler words and more filler. Sentence number 39 says nothing of capitals, only of filler words and more filler. Sentence number 40 says nothing of capitals, only of filler words and more filler. Sentence number 41 says nothing of capitals, only of filler words and more filler. Sentence number 42 says nothing of capitals, only of filler words and more filler. Sentence number 43 says nothing of capitals, only of filler words and more filler. Sentence number 44 says nothing of capitals, only of filler words and more filler. Sentence number 45 says nothing of capitals, only of filler words and more filler. Sentence number 46 says nothing of capitals, only of filler words and more filler. Sentence number 47 says nothing of capitals, only of filler words and more filler. Sentence number 48 says nothing of capitals, only of filler words and more filler. Sentence number 49 says nothing of capitals, only of filler words and more filler. Sentence number 50 says nothing of capitals, only of filler words and more filler. Sentence number 51 says nothing of capitals, only of filler words and more filler. Sentence number 52 says nothing of capitals, only of filler words and more filler. Sentence number 53 says nothing of capitals, only of filler words and more filler. Sentence number 54 says nothing of capitals, only of filler words and more filler. Sentence number 55 says nothing of capitals, only of filler words and more filler. Sentence number 56 says nothing of capitals, only of filler words and more filler. Sentence number 57 says nothing of capitals, only of filler words and more filler. Sentence number 58 says nothing of capitals, only of filler words and more filler. Sentence number 59 says nothing of capitals, only of filler words and more filler."
    )
}

#[test]
fn a_taken_release_answers_with_its_own_words() {
    let dir = tempfile::tempdir().unwrap();
    let long = long_note();
    let release = release(&[("capital.md", CAPITAL), ("long.md", &long)]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let answer = built
        .ask(&models, "what is the capital of France", 5, today())
        .unwrap();
    assert!(answer.answered);
    let first = &answer.passages[0];
    assert_eq!(first.note, "capital.md");
    assert!(CAPITAL.contains(first.text.as_str()));
    assert_eq!(first.approved_at, at(1000));
    assert_eq!(answer.number, 1);
    for p in &answer.passages {
        let headline = format!("{}\n{}", p.title, p.text);
        assert!((models.tokens)(&headline) <= brain_release::PASSAGE_TOKENS);
    }
}

#[test]
fn a_question_nothing_answers_is_not_answered() {
    let dir = tempfile::tempdir().unwrap();
    let release = release(&[("capital.md", CAPITAL)]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let answer = built
        .ask(&models, "how long do I bake sourdough bread", 5, today())
        .unwrap();
    assert!(!answer.answered);
    assert!(answer.passages.is_empty());
}

#[test]
fn a_headline_with_a_colon_and_quotes_comes_back_as_cut() {
    let dir = tempfile::tempdir().unwrap();
    let note = "# Animals\n\n## Say \"no\": when\n\nWombats make cube shaped droppings.\n";
    let release = release(&[("animals.md", note)]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let answer = built
        .ask(&models, "what shape are wombat droppings", 5, today())
        .unwrap();
    assert_eq!(answer.passages[0].heading, "Say \"no\": when");
    let index = brain_index::Index::open(built.data()).unwrap();
    let query = brain_index::Query {
        text: "what shape are wombat droppings",
        limit: 5,
        kinds: None,
        scope: brain_index::Scope::Mine,
        rerank: false,
        include_rooms: false,
        today: today(),
    };
    let found = index.search(&query, Some(&*models.embedder), None).unwrap();
    assert_eq!(found.hits[0].title, "Animals: Say \"no\": when");
}

#[test]
fn two_notes_of_the_same_words_each_keep_their_path() {
    let dir = tempfile::tempdir().unwrap();
    let release = release(&[("a.md", CAPITAL), ("b.md", CAPITAL)]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let answer = built
        .ask(&models, "what is the capital of France", 5, today())
        .unwrap();
    let mut notes: Vec<&str> = answer.passages.iter().map(|p| p.note.as_str()).collect();
    notes.sort();
    assert_eq!(notes, ["a.md", "b.md"]);
}

#[test]
fn a_question_or_limit_out_of_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let release = release(&[("capital.md", CAPITAL)]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let words = |n: usize| vec!["capital"; n].join(" ");
    // Each word is two tokens here, so 60 words are 120 tokens.
    assert!(matches!(
        built.ask(&models, &words(61), 5, today()),
        Err(Refused::Question)
    ));
    assert!(built.ask(&models, &words(60), 5, today()).is_ok());
    assert!(matches!(
        built.ask(&models, "  ", 5, today()),
        Err(Refused::Question)
    ));
    assert!(matches!(
        built.ask(&models, "\0\0", 5, today()),
        Err(Refused::Question)
    ));
    assert!(matches!(
        built.ask(&models, "capital", 0, today()),
        Err(Refused::Limit)
    ));
    assert!(matches!(
        built.ask(&models, "capital", 11, today()),
        Err(Refused::Limit)
    ));
    assert!(built.ask(&models, "capital", 1, today()).is_ok());
    assert!(built.ask(&models, "capital", 10, today()).is_ok());
}

#[test]
fn ask_order_and_notes_match_the_index_search() {
    let dir = tempfile::tempdir().unwrap();
    let release = release(&[("capital.md", CAPITAL), ("long.md", &long_note())]);
    let models = models();
    let built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
    let question = "what is the capital of France";
    let answer = built.ask(&models, question, 5, today()).unwrap();
    let index = brain_index::Index::open(built.data()).unwrap();
    let query = brain_index::Query {
        text: question,
        limit: 5,
        kinds: None,
        scope: brain_index::Scope::Mine,
        rerank: true,
        include_rooms: false,
        today: today(),
    };
    let found = index
        .search(&query, Some(&*models.embedder), Some(&*models.reranker))
        .unwrap();
    assert_eq!(found.hits.len(), answer.passages.len());
    for (hit, passage) in found.hits.iter().zip(&answer.passages) {
        assert!(hit.body.contains(passage.text.trim()), "{}", hit.path);
    }
}

/// The cross-encoder reads a question of 120 tokens and a passage of 380 beside it whole: an
/// answer in the passage's last words still moves the score, so nothing is cut at the window.
#[test]
fn the_cross_encoder_reads_a_full_passage_beside_a_full_question() {
    // Before ll-core makes its session: left to itself, ONNX Runtime's telemetry is on.
    brain_index::embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    // The tokenizer ll-core pins for bge-small (sha256 d241a60d...), kept here so the test needs no
    // download. Its 22 dash and symbol characters are written as \u escapes, which parse to the same
    // tokenizer, so the dash scan passes; the digest below is of this file.
    let tokenizer = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/bge-small-tokenizer.json");
    let digest = sha2::Sha256::digest(std::fs::read(&tokenizer).unwrap());
    assert_eq!(
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "3e4b6ead0564697ef18d51be4722a42492a6d2270b890d53b08e4e8b77c57579"
    );
    let count = brain_index::embed::token_counter(&tokenizer).unwrap();
    let mut question = String::from("what is the capital of France");
    while count(&question) < brain_serve::QUESTION_TOKENS {
        question.push_str(" and");
    }
    assert_eq!(count(&question), brain_serve::QUESTION_TOKENS);
    let passage = |tail: &str| {
        let mut text = String::from("France\n");
        while count(&format!("{text} the {tail}")) < brain_release::PASSAGE_TOKENS {
            text.push_str(" the");
        }
        format!("{text} {tail}")
    };
    let score = |text: String| {
        assert!(
            count(&text) <= brain_release::PASSAGE_TOKENS + 2,
            "{}",
            count(&text)
        );
        ll_core::rerank::rerank(&question, &[("p.md".to_string(), text)], 1)[0].score
    };
    let answering = score(passage("Paris is the capital of France."));
    let silent = score(passage("Tulips are the flowers of a spring."));
    eprintln!("SCORES {answering} {silent}");
    assert!(answering > silent + 1.0, "{answering} {silent}");
}

/// A bundle's data folder holds brain's two databases and the marker of the record, nothing of a
/// release before them and no daily copies.
#[test]
fn bundle_build_creates_only_brain_db_cache_db_and_brain_made() {
    use brain_index::files;
    let dir = tempfile::tempdir().unwrap();
    let release = release(&[("capital.md", CAPITAL)]);
    let built = build(dir.path(), &release, &models(), None, at(2000)).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(built.data())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    names.sort();
    assert_eq!(names, [files::BRAIN, files::BRAIN_MADE, files::CACHE]);
}
