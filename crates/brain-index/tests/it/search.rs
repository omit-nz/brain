use brain_index::{Found, Hit, Index, Query, Scope, Scores, is_gap};
use brain_note::{Kind, Place};
use ll_core::embed::{EmbeddingProvider, ModelConfig};

use super::Fixture;

fn query(text: &str) -> Query<'_> {
    Query {
        text,
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: false,
        today: jiff::civil::date(2026, 11, 28),
    }
}

fn paths(hits: &[Hit]) -> Vec<&str> {
    hits.iter().map(|h| h.path.as_str()).collect()
}

/// Embeds by concept: words in one group share a vector, so "car" finds "automobile".
struct Concepts {
    config: ModelConfig,
}

impl Concepts {
    const GROUPS: &[&[&str]] = &[
        &["car", "automobile", "vehicle"],
        &["tea", "kettle"],
        &["ledger", "invoice"],
    ];

    fn new() -> Concepts {
        Concepts {
            config: ModelConfig::new("concepts".into(), Self::GROUPS.len() + 1, 512),
        }
    }
}

impl EmbeddingProvider for Concepts {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; Self::GROUPS.len() + 1];
                for w in t.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
                    let g = Self::GROUPS.iter().position(|g| g.contains(&w));
                    v[g.unwrap_or(Self::GROUPS.len())] += 1.0;
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
                v.iter().map(|x| x / n).collect()
            })
            .collect())
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

#[test]
fn bm25_finds_a_title_word() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\ntitle: Quarterly harvest\n---\nnotes on the season\n",
    );
    f.put("b.md", "unrelated text about the office\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = idx.search(&query("harvest"), None).unwrap().hits;
    assert_eq!(paths(&hits), vec!["a.md"]);
    assert_eq!(hits[0].title, "Quarterly harvest");
    let written: Option<String> = f
        .sql()
        .query_row(
            "SELECT frontmatter_id FROM notes WHERE path = 'a.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(written, None, "the file holds none");
}

/// A row the final lookup cannot read is an error, not a hit quietly left out.
#[test]
fn a_row_the_lookup_cannot_read_is_an_error() {
    let f = Fixture::new();
    f.put("a.md", "---\ntitle: Quarterly harvest\n---\nnotes\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    rusqlite::Connection::open(f.db())
        .unwrap()
        .execute("UPDATE notes SET title = X'FF' WHERE path = 'a.md'", [])
        .unwrap();
    assert!(idx.search(&query("harvest"), None).is_err());
}

#[test]
fn a_vector_match_ranks_without_a_shared_word() {
    let f = Fixture::new();
    f.put("auto.md", "the automobile needs a service\n");
    f.put("tea.md", "put the kettle on\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let p = Concepts::new();
    idx.embed_pending(&p, 10, crate::today()).unwrap();
    assert_eq!(idx.search(&query("car"), None).unwrap().hits.len(), 0);
    let hits = idx.search(&query("car"), Some(&p)).unwrap().hits;
    assert_eq!(paths(&hits)[0], "auto.md");
}

#[test]
fn a_linked_note_rises_by_the_graph() {
    let f = Fixture::new();
    f.put("hub.md", "zephyr zephyr zephyr, see [[spoke]]\n");
    f.put("spoke.md", "a note with none of the words\n");
    f.put("other.md", "another note entirely\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = idx.search(&query("zephyr"), None).unwrap().hits;
    assert_eq!(paths(&hits), vec!["hub.md", "spoke.md"]);
}

#[test]
fn rerank_reorders_when_asked() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let f = Fixture::new();
    f.put(
        "stuffed.md",
        "---\ntitle: France capital capital France\n---\ncapital France capital France, a list of words with no answer\n",
    );
    f.put(
        "answer.md",
        "Paris is the capital and largest city of France.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut q = query("what is the capital of France");
    let plain = idx.search(&q, None).unwrap().hits;
    assert_eq!(paths(&plain)[0], "stuffed.md");
    q.rerank = true;
    let reranked = idx.search(&q, None).unwrap().hits;
    assert_eq!(paths(&reranked)[0], "answer.md");
}

/// A reranked search keeps only the hits the cross-encoder scores at or above the floor: a note
/// that shares the question's words but does not answer it is dropped, not listed tenth.
#[test]
fn a_reranked_search_keeps_only_what_answers() {
    let f = Fixture::new();
    f.put(
        "answer.md",
        "Paris is the capital and largest city of France.\n",
    );
    f.put(
        "recipe.md",
        "French toast: bread soaked in eggs and milk, fried in butter, a breakfast in France.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut q = query("what is the capital of France");
    assert_eq!(paths(&idx.search(&q, None).unwrap().hits).len(), 2);
    q.rerank = true;
    let found = idx.search(&q, None).unwrap();
    assert_eq!(paths(&found.hits), vec!["answer.md"]);
    assert!(!is_gap(&found));
}

/// A remembered score is the model's own: the same question over the same notes asks the model
/// nothing and finds what a plain search finds, while another question is scored afresh.
#[test]
fn a_remembered_search_scores_each_pair_once() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let f = Fixture::new();
    f.put(
        "pruning.md",
        "Prune the orchard in July, while the trees are dormant.\n",
    );
    f.put(
        "spraying.md",
        "Spray the orchard after the blossom has fallen.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut scores = Scores::default();
    let mut ask = |text: &str| {
        let mut q = query(text);
        q.rerank = true;
        let found = idx.search_remembering(&q, None, &mut scores).unwrap();
        let ranked = |hits: &[Hit]| {
            hits.iter()
                .map(|h| (h.path.clone(), h.score))
                .collect::<Vec<_>>()
        };
        let plain = idx.search(&q, None).unwrap();
        assert_eq!(ranked(&found.hits), ranked(&plain.hits), "{text}");
        assert_eq!(ranked(&found.near), ranked(&plain.near), "{text}");
        scores.pairs_scored()
    };
    // Both notes hold "orchard", so both are judged on each question.
    assert_eq!(ask("when is the orchard pruned"), 2);
    assert_eq!(ask("when is the orchard pruned"), 2);
    assert_eq!(ask("when is the orchard sprayed"), 4);
}

/// With no note that answers, a reranked search keeps nothing, and that is a gap, though the
/// question's words matched.
#[test]
fn a_reranked_search_with_no_answer_is_a_gap() {
    let f = Fixture::new();
    f.put(
        "recipe.md",
        "French toast: bread soaked in eggs and milk, fried in butter, a breakfast in France.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut q = query("what is the capital of France");
    q.rerank = true;
    let found = idx.search(&q, None).unwrap();
    assert!(found.words);
    assert_eq!(paths(&found.hits), Vec::<&str>::new());
    assert!(is_gap(&found));
}

/// Invented notes about one small business, none of which "answers" a bare word.
fn topics() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put(
        "meeting.md",
        "# Meeting notes with the plumber\n\nThe plumber wants a booking form. They asked for a meeting next Thursday to see a draft.\n",
    );
    f.put(
        "website.md",
        "# Website launch checklist\n\nCheck the contact form, the map, the opening hours and the page titles before a website goes live.\n",
    );
    f.put(
        "orchard.md",
        "# Orchard pruning\n\nPrune the apple trees in July while they are dormant.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

fn judged(idx: &Index, text: &str) -> Found {
    let mut q = query(text);
    q.rerank = true;
    idx.search(&q, None).unwrap()
}

/// A few bare words are no question for the cross-encoder, which scores most notes about them
/// below the floor: a note holding every one of them is kept.
#[test]
fn a_reranked_search_of_a_few_words_keeps_the_notes_holding_them() {
    let (_f, idx) = topics();
    for (words, path) in [
        ("meeting", "meeting.md"),
        ("website", "website.md"),
        ("map form", "website.md"),
        ("form map page", "website.md"),
    ] {
        let found = judged(&idx, words);
        assert_eq!(paths(&found.hits), vec![path], "{words}");
        assert!(!is_gap(&found), "{words}");
    }
}

/// Every word, not any: a note sharing only one of a few words is still judged on the floor.
#[test]
fn a_few_words_no_note_holds_together_are_a_gap() {
    let (_f, idx) = topics();
    for words in ["meeting zeppelin", "scuba diving lessons"] {
        let found = judged(&idx, words);
        assert_eq!(paths(&found.hits), Vec::<&str>::new(), "{words}");
        assert!(is_gap(&found), "{words}");
    }
}

/// From four words on, a search is a question and the floor alone judges it.
#[test]
fn a_longer_search_is_judged_on_the_floor_though_a_note_holds_every_word() {
    let (_f, idx) = topics();
    let found = judged(&idx, "form map page live");
    assert!(found.words);
    assert_eq!(paths(&found.hits), Vec::<&str>::new());
    assert!(is_gap(&found));
}

/// Short is what the person typed: a long question for the latest, whose topic alone is a word or
/// three, is still judged on the floor.
#[test]
fn a_long_question_for_the_latest_does_not_become_a_short_search_by_its_topic() {
    let (_f, idx) = topics();
    let found = judged(&idx, "what is the latest update on website");
    assert_eq!(paths(&found.hits), Vec::<&str>::new());
    assert!(is_gap(&found));
}

/// A dash or a stray mark between words is not a word.
#[test]
fn punctuation_on_its_own_is_not_counted_as_a_word() {
    let (_f, idx) = topics();
    let found = judged(&idx, "form - map page");
    assert_eq!(paths(&found.hits), vec!["website.md"]);
}

#[test]
fn a_short_shared_only_search_never_keeps_a_private_note() {
    let f = Fixture::new();
    f.put(
        "private.md",
        "---\nvisibility: private\n---\n# Meeting notes with the plumber\n\nThey asked for a meeting next Thursday.\n",
    );
    f.put(
        "open.md",
        "# Meeting notes with the sparky\n\nThey asked for a meeting next Friday.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    let mut mine = paths(&judged(&idx, "meeting").hits).join(" ");
    assert!(mine.contains("private.md"), "{mine}");
    let mut q = query("meeting");
    q.rerank = true;
    q.scope = Scope::SharedOnly;
    mine = paths(&idx.search(&q, None).unwrap().hits).join(" ");
    assert_eq!(mine, "open.md");
}

/// A word such as "the" or "our" says nothing about the topic, so a note need not hold it.
#[test]
fn a_short_search_asks_only_for_the_words_that_name_something() {
    let (_f, idx) = topics();
    let found = judged(&idx, "our map form");
    assert_eq!(paths(&found.hits), vec!["website.md"]);
}

/// With nothing but such words there is no topic, so the floor alone judges.
#[test]
fn a_short_search_of_only_common_words_is_judged_on_the_floor() {
    let f = Fixture::new();
    f.put(
        "orchard.md",
        "# Orchard pruning\n\nWhat it needs is a dry day in July. Prune the apple trees while they are dormant.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    for words in ["what is it", "What is it?", "the"] {
        let found = judged(&idx, words);
        assert!(found.words, "{words}");
        assert_eq!(paths(&found.hits), Vec::<&str>::new(), "{words}");
        assert!(is_gap(&found), "{words}");
    }
}

/// An AI tool can send any text, and SQLite reads a NUL as the end of a string.
#[test]
fn a_nul_in_a_query_separates_words() {
    let (_f, idx) = topics();
    assert_eq!(paths(&judged(&idx, "form\0map").hits), vec!["website.md"]);
}

#[test]
fn rerank_without_a_runtime_is_refused() {
    let f = Fixture::new();
    f.put("a.md", "words\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
    unsafe { std::env::remove_var("ORT_DYLIB_PATH") };
    let mut q = query("words");
    q.rerank = true;
    let err = format!("{:#}", idx.search(&q, None).err().unwrap());
    assert!(err.contains("ORT_DYLIB_PATH"), "{err}");
}

#[test]
fn shared_only_never_shows_private_or_inbox_notes() {
    let f = Fixture::new();
    for i in 0..5 {
        f.put(
            &format!("p{i}.md"),
            "---\nvisibility: private\n---\nmeridian meridian meridian meridian\n",
        );
    }
    for i in 0..2 {
        f.put(
            &format!("0-inbox/i{i}.md"),
            "meridian meridian meridian meridian\n",
        );
    }
    f.put("private/x.md", "meridian meridian meridian\n");
    f.put(
        "listed.md",
        "---\nvisibility: listed\n---\nmeridian meridian\n",
    );
    for i in 0..4 {
        f.put(
            &format!("s{i}.md"),
            &format!("meridian once, note {i}, see [[p0]]\n"),
        );
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    let p = Concepts::new();
    idx.embed_pending(&p, 50, crate::today()).unwrap();
    let mut q = query("meridian");
    q.limit = 3;
    q.scope = Scope::SharedOnly;
    let hits = idx.search(&q, Some(&p)).unwrap().hits;
    assert_eq!(hits.len(), 3);
    for h in &hits {
        assert!(
            h.path.starts_with('s'),
            "{} leaked into a shared-only search",
            h.path
        );
        assert_eq!(h.disclosure, brain_note::Disclosure::Shared);
    }
    q.scope = Scope::Mine;
    q.limit = 20;
    assert_eq!(idx.search(&q, Some(&p)).unwrap().hits.len(), 13);
}

#[test]
fn kinds_filter_works() {
    let f = Fixture::new();
    f.put("r.md", "---\nkind: rule\n---\nlantern rule\n");
    f.put("h.md", "---\nkind: history\n---\nlantern history\n");
    f.put("k.md", "lantern knowledge\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut q = query("lantern");
    q.kinds = Some(&[Kind::Rule, Kind::History]);
    let mut got = paths(&idx.search(&q, None).unwrap().hits)
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    got.sort();
    assert_eq!(got, vec!["h.md", "r.md"]);
}

#[test]
fn fts_syntax_in_a_query_is_searched_as_words() {
    let f = Fixture::new();
    f.put("a.md", "a b x foo near title don't\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    for text in [
        "\"a b",
        "-x",
        "foo*",
        "NEAR(a b)",
        "title:x",
        "a AND",
        "don't",
        "",
        "   ",
    ] {
        assert!(idx.search(&query(text), None).is_ok(), "{text:?}");
    }
}

#[test]
fn search_without_a_model_still_answers() {
    let f = Fixture::new();
    f.put("a.md", "orchard pruning schedule\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = idx.search(&query("pruning"), None).unwrap().hits;
    assert_eq!(paths(&hits), vec!["a.md"]);
    assert!(hits[0].snippet.contains("orchard pruning"));
}

#[test]
fn found_reports_whether_words_matched() {
    let f = Fixture::new();
    f.put("a.md", "orchard pruning schedule\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert!(idx.search(&query("orchard"), None).unwrap().words);
    let none = idx.search(&query("zeppelin"), None).unwrap();
    assert!(!none.words);
    assert!(!none.reranked);
}

#[test]
fn a_hit_carries_its_body_and_place() {
    let f = Fixture::new();
    f.put("0-inbox/x.md", "harvest notes from the north block\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = idx.search(&query("harvest"), None).unwrap().hits;
    assert_eq!(hits[0].place, Place::Inbox);
    assert!(hits[0].body.contains("north block"));
}

#[test]
fn is_gap_reads_the_hits_when_reranked_and_the_words_otherwise() {
    let found = |words, reranked| Found {
        hits: Vec::new(),
        near: Vec::new(),
        words,
        reranked,
    };
    assert!(
        is_gap(&found(true, true)),
        "words do not rescue a reranked search with nothing left"
    );
    assert!(is_gap(&found(false, false)));
    assert!(!is_gap(&found(true, false)));
}

/// Invented notes for a keyword search no note answers: one on the subject, one on something else
/// that shares a word with it.
fn orchard() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put(
        "pruning.md",
        "# Orchard pruning\n\nPrune the apple trees in July while they are dormant.\n",
    );
    f.put(
        "dentist.md",
        "Book the dentist and write the date in my diary.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

const BARELY: &str = "orchard pruning frost spray diary harvest";

/// A search the floor leaves empty is still a gap, and says which notes came closest, apart from
/// the hits, so nothing reads them as an answer.
#[test]
fn a_gap_names_the_closest_notes_apart_from_the_hits() {
    let (_f, idx) = orchard();
    let found = judged(&idx, BARELY);
    assert_eq!(paths(&found.hits), Vec::<&str>::new());
    assert!(is_gap(&found));
    assert_eq!(paths(&found.near), vec!["pruning.md"]);
}

#[test]
fn an_answered_search_names_no_closest_notes() {
    let (_f, idx) = orchard();
    let found = judged(&idx, "when are the apple trees pruned");
    assert_eq!(paths(&found.hits), vec!["pruning.md"]);
    assert_eq!(paths(&found.near), Vec::<&str>::new());
}

/// A close note another note has replaced is shown under its replacement, as a hit would be.
#[test]
fn a_close_note_lists_what_overtakes_it_above_it() {
    let (f, mut idx) = orchard();
    f.put("fix.md", "---\ncorrects: pruning.md\n---\nAugust now.\n");
    f.pass(&mut idx);
    let found = judged(&idx, BARELY);
    assert_eq!(paths(&found.near), vec!["fix.md", "pruning.md"]);
    assert_eq!(found.near[1].overtaken_by.as_deref(), Some("fix.md"));
}

#[test]
fn only_the_three_closest_are_named() {
    let (f, mut idx) = orchard();
    for n in 1..5 {
        f.put(
            &format!("block{n}.md"),
            &format!("# Orchard pruning\n\nPrune block {n} of the apple trees in July.\n"),
        );
    }
    f.pass(&mut idx);
    assert_eq!(judged(&idx, BARELY).near.len(), 3);
}

/// A shared-only search draws its close notes, and what overtakes them, from what is shared.
#[test]
fn a_shared_search_names_no_private_note_as_close() {
    let (f, mut idx) = orchard();
    f.put(
        "mine.md",
        "---\nvisibility: private\n---\n# Orchard pruning\n\nPrune the pear trees in July.\n",
    );
    f.put(
        "fix.md",
        "---\nvisibility: private\ncorrects: pruning.md\n---\nAugust now.\n",
    );
    f.pass(&mut idx);
    f.share_all();
    let mut q = query(BARELY);
    q.rerank = true;
    q.scope = Scope::SharedOnly;
    let found = idx.search(&q, None).unwrap();
    assert_eq!(paths(&found.near), vec!["pruning.md"]);
}

#[test]
fn due_reads_the_record_not_the_line() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nowner: robin\nreview: 2026-01-01\n---\na note to review\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    f.store()
        .execute("UPDATE notes SET review = '2027-01-01'", [])
        .unwrap();
    let due = idx.due("robin", jiff::civil::date(2026, 6, 1)).unwrap();
    assert!(due.is_empty(), "{due:?}");
}

/// Each reader takes the owner, review and day said from the record, wherever the line differs.
#[test]
fn every_reader_reads_the_record_not_the_line() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nowner: robin\ndate: 2026-11-01\n---\nquince alpha\n",
    );
    f.put(
        "b.md",
        "---\nowner: robin\ndate: 2026-11-01\nsupersedes: a\n---\nquince beta\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let s = f.store();
    // b said before a, so its supersedes does not hold; b is dana's now, and reviewed.
    s.execute(
        "UPDATE notes SET said = '2026-10-01' WHERE path = 'a.md'",
        [],
    )
    .unwrap();
    s.execute(
        "UPDATE notes SET said = '2026-09-01', owner = 'dana', review = '2027-01-01'
         WHERE path = 'b.md'",
        [],
    )
    .unwrap();
    let today = jiff::civil::date(2026, 11, 28);
    let a_said = jiff::civil::date(2026, 10, 1);
    let newest = idx.newest(today, 10).unwrap();
    let a = newest.iter().find(|n| n.path == "a.md").unwrap();
    assert_eq!(a.said, Some(a_said), "shown");
    let open: Vec<_> = idx.unconfirmed("robin", today, 10).unwrap();
    let open: Vec<&str> = open.iter().map(|n| n.path.as_str()).collect();
    assert_eq!(open, ["a.md"], "unconfirmed, and not overtaken");
    let written = idx
        .written_since("robin", jiff::civil::date(2026, 1, 1), today)
        .unwrap();
    let written: Vec<_> = written.iter().map(|w| (w.path.as_str(), w.said)).collect();
    assert_eq!(written, [("a.md", a_said)], "written since");
    let hits = idx.search(&query("alpha"), None).unwrap().hits;
    assert_eq!(hits[0].said, Some(a_said), "a hit");
}

/// Forty notes one note links all score the same: a search keeps them in path order, whichever
/// scope reads them and whatever order they were indexed in.
#[test]
fn notes_tied_by_links_go_by_path_in_either_scope() {
    let f = Fixture::new();
    let links: String = (0..40).map(|i| format!("[[s{i:02}]] ")).collect();
    f.put("hub.md", &format!("gamma {links}\n"));
    for i in 20..40 {
        f.put(&format!("s{i:02}.md"), "a spoke\n");
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    for i in 0..20 {
        f.put(&format!("s{i:02}.md"), "a spoke\n");
    }
    f.pass(&mut idx);
    let want: Vec<String> = std::iter::once("hub.md".into())
        .chain((0..30).map(|i| format!("s{i:02}.md")))
        .collect();
    for scope in [Scope::Mine, Scope::SharedOnly] {
        let mut q = query("gamma");
        q.limit = 50;
        q.scope = scope;
        assert_eq!(
            paths(&idx.search(&q, None).unwrap().hits),
            want,
            "{scope:?}"
        );
    }
}

/// Copies of one text under one heading share a vector: of more than the 200 a lane keeps, the
/// first by path are kept, whichever scope reads them and whatever order they were indexed in.
#[test]
fn notes_tied_by_vector_go_by_path_in_either_scope() {
    let f = Fixture::new();
    let text = "# Service\n\nthe automobile needs a service\n";
    let put = |i: usize| f.put(&format!("s{i:03}.md"), text);
    (200..260).for_each(put);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    (0..200).for_each(put);
    f.pass(&mut idx);
    f.share_all();
    let p = Concepts::new();
    idx.embed_pending(&p, 300, crate::today()).unwrap();
    let want: Vec<String> = (0..200).map(|i| format!("s{i:03}.md")).collect();
    for scope in [Scope::Mine, Scope::SharedOnly] {
        let mut q = query("car");
        q.limit = 300;
        q.scope = scope;
        assert_eq!(
            paths(&idx.search(&q, Some(&p)).unwrap().hits),
            want,
            "{scope:?}"
        );
    }
}

/// Copies of one text score the same on words too: of more than the 200 a lane keeps, the first by
/// path are kept.
#[test]
fn notes_tied_by_words_go_by_path_in_either_scope() {
    let f = Fixture::new();
    let put = |i: usize| f.put(&format!("s{i:03}.md"), "the automobile needs a service\n");
    (200..260).for_each(put);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    (0..200).for_each(put);
    f.pass(&mut idx);
    f.share_all();
    let want: Vec<String> = (0..200).map(|i| format!("s{i:03}.md")).collect();
    for scope in [Scope::Mine, Scope::SharedOnly] {
        let mut q = query("automobile");
        q.limit = 300;
        q.scope = scope;
        assert_eq!(
            paths(&idx.search(&q, None).unwrap().hits),
            want,
            "{scope:?}"
        );
    }
}

/// Copies tying below the cut go by path too.
#[test]
fn two_copies_tied_by_words_go_by_path() {
    let f = Fixture::new();
    f.put("b.md", "the automobile needs a service\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put("a.md", "the automobile needs a service\n");
    f.pass(&mut idx);
    let hits = idx.search(&query("automobile"), None).unwrap().hits;
    assert_eq!(paths(&hits), ["a.md", "b.md"]);
}

/// The tie that matters is the one at the cut, whatever scores better above it.
#[test]
fn a_tie_across_the_cut_under_better_notes_goes_by_path() {
    let f = Fixture::new();
    for i in 0..199 {
        f.put(
            &format!("b{i:03}.md"),
            "the automobile needs a automobile\n",
        );
    }
    f.put("s2.md", "the automobile needs a service\n");
    f.put("s1.md", "the automobile needs a service\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put("s0.md", "the automobile needs a service\n");
    f.pass(&mut idx);
    let mut q = query("automobile");
    q.limit = 300;
    let hits = idx.search(&q, None).unwrap().hits;
    assert_eq!(hits.len(), 200);
    assert_eq!(paths(&hits)[199], "s0.md");
}

/// Reading every match after a tie stays in the scope asked: private copies take none of the 200.
#[test]
fn a_shared_search_rereads_a_tie_in_its_own_scope() {
    let f = Fixture::new();
    let put = |i: usize| f.put(&format!("s{i:03}.md"), "the automobile needs a service\n");
    (10..270).for_each(put);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    for i in 0..10 {
        f.put(
            &format!("s{i:03}.md"),
            "---\nvisibility: private\n---\nthe automobile needs a service\n",
        );
    }
    f.pass(&mut idx);
    let mut q = query("automobile");
    q.limit = 300;
    q.scope = Scope::SharedOnly;
    let want: Vec<String> = (10..210).map(|i| format!("s{i:03}.md")).collect();
    assert_eq!(paths(&idx.search(&q, None).unwrap().hits), want);
}

/// A tie across the cut reads every match, and the word lane still votes for 200 of them only.
#[test]
fn a_note_past_the_word_cut_gets_no_word_vote() {
    let f = Fixture::new();
    for i in 0..259 {
        f.put(
            &format!("s{i:03}.md"),
            "# Service\n\nthe automobile needs a service\n",
        );
    }
    f.put("s259.md", "# Service\n\nthe automobile needs a car\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let p = Concepts::new();
    idx.embed_pending(&p, 300, crate::today()).unwrap();
    let mut q = query("automobile");
    q.limit = 300;
    let hits = idx.search(&q, Some(&p)).unwrap().hits;
    // First by vector alone: one share of the vector weight, and nothing from words.
    let last = hits.iter().find(|h| h.path == "s259.md").unwrap();
    assert!((last.score - 1.0 / 6.0).abs() < 1e-9, "{}", last.score);
}

/// A link reaches the last by path of the notes that answer to its name, and a note linking
/// itself weighs as if it did not.
#[test]
fn a_walk_follows_one_note_of_a_name_and_no_link_to_itself() {
    let f = Fixture::new();
    f.put("x.md", "gamma [[x]] [[x]] [[a]]\n");
    f.put("y.md", "gamma [[b]]\n");
    f.put("z.md", "delta [[dup]]\n");
    f.put("a.md", "linked\n");
    f.put("b.md", "linked\n");
    f.put("one/dup.md", "linked\n");
    f.put("two/dup.md", "linked\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let found = |word| idx.search(&query(word), None).unwrap().hits;
    // x and y weigh the same, so what they link ties and goes by path.
    assert_eq!(paths(&found("gamma"))[2..], ["a.md", "b.md"]);
    assert_eq!(paths(&found("delta")), ["z.md", "two/dup.md"]);
}

/// Records that `from` repeats, corrects or replaces `to`, as `brain link` does.
fn link(f: &Fixture, from: &str, kind: brain_index::Link, to: &str) {
    let id = |p: &str| -> uuid::Uuid { f.record_of(p).expect(p).parse().unwrap() };
    brain_index::store::Store::open(f.data.path())
        .unwrap()
        .link(&id(from), kind, &id(to), super::now())
        .unwrap();
}

/// Each hit for "gate" and what overtakes it, by path.
fn marks(idx: &Index, scope: Scope) -> std::collections::BTreeMap<String, Option<String>> {
    let mut q = query("gate");
    q.scope = scope;
    let found = idx.search(&q, None).unwrap();
    found
        .hits
        .into_iter()
        .map(|h| (h.path, h.overtaken_by))
        .collect()
}

fn by<'a>(
    m: &'a std::collections::BTreeMap<String, Option<String>>,
    path: &str,
) -> Option<&'a str> {
    m.get(path)
        .unwrap_or_else(|| panic!("{path} not found: {m:?}"))
        .as_deref()
}

fn gate_fixture(notes: &[(&str, &str)]) -> (Fixture, Index) {
    let f = Fixture::new();
    for (rel, text) in notes {
        f.put(rel, text);
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

use brain_index::Link::{CopyOf, Corrects, Supersedes};

#[test]
fn a_copy_of_an_overtaken_note_is_overtaken() {
    let (f, idx) = gate_fixture(&[
        ("orig.md", "the gate code is 1234\n"),
        ("copy.md", "a copy: the gate code is 1234\n"),
        ("copy2.md", "a copy of a copy: gate 1234\n"),
        (
            "fix.md",
            "---\ncorrects: orig.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "copy.md", CopyOf, "orig.md");
    link(&f, "copy2.md", CopyOf, "copy.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "orig.md"), Some("fix.md"));
    assert_eq!(by(&m, "copy.md"), Some("fix.md"));
    assert_eq!(by(&m, "copy2.md"), Some("fix.md"));
    assert_eq!(by(&m, "fix.md"), None);
}

#[test]
fn a_copy_is_not_overtaken_by_its_own_original() {
    let (f, idx) = gate_fixture(&[
        (
            "orig.md",
            "---\nsupersedes: copy.md\n---\nthe gate code is 1234\n",
        ),
        ("copy.md", "a copy: the gate code is 1234\n"),
    ]);
    link(&f, "copy.md", CopyOf, "orig.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "copy.md"), None);
}

#[test]
fn a_note_is_never_marked_as_replaced_by_what_it_copies() {
    let (f, idx) = gate_fixture(&[
        ("orig.md", "the gate code is 1234\n"),
        ("copy.md", "a copy: the gate code is 1234\n"),
    ]);
    link(&f, "copy.md", CopyOf, "orig.md");
    link(&f, "orig.md", Corrects, "copy.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "copy.md"), None);
    assert_eq!(by(&m, "orig.md"), None);
}

#[test]
fn a_ring_of_copies_ends() {
    let (f, idx) = gate_fixture(&[
        ("a.md", "gate one\n"),
        ("b.md", "gate two\n"),
        ("fix.md", "---\ncorrects: a.md\n---\ngate three\n"),
    ]);
    link(&f, "a.md", CopyOf, "b.md");
    link(&f, "b.md", CopyOf, "a.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "a.md"), Some("fix.md"));
    assert_eq!(by(&m, "b.md"), Some("fix.md"));
    // A copy that corrects its own original marks nothing wrong either.
    link(&f, "fix.md", CopyOf, "a.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "fix.md"), None);
    assert_eq!(by(&m, "a.md"), Some("fix.md"));
    assert_eq!(by(&m, "b.md"), Some("fix.md"));
}

#[test]
fn a_copy_that_corrects_the_correction_is_not_marked_by_it() {
    let (f, idx) = gate_fixture(&[
        (
            "o.md",
            "the gate code is 1234
",
        ),
        (
            "c.md",
            "a copy: the gate code is 1234
",
        ),
        ("x.md", "---\ncorrects: o.md\n---\nthe gate code is 9999\n"),
    ]);
    link(&f, "c.md", CopyOf, "o.md");
    link(&f, "c.md", Corrects, "x.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "c.md"), None);
    assert_eq!(by(&m, "x.md"), Some("c.md"));
}

#[test]
fn a_copy_keeps_a_mark_its_original_outranks() {
    let (f, idx) = gate_fixture(&[
        (
            "c.md",
            "---\ndate: 2026-01-01\n---\na copy: the gate code is 1234\n",
        ),
        (
            "o.md",
            "---\ndate: 2026-03-01\n---\nthe gate code is 1234\n",
        ),
        (
            "y.md",
            "---\ndate: 2026-01-02\nsupersedes: c.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "c.md", CopyOf, "o.md");
    link(&f, "o.md", Corrects, "c.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "c.md"), Some("y.md"));
}

#[test]
fn a_copy_of_a_mutual_pair_is_not_marked() {
    let (f, idx) = gate_fixture(&[
        ("a.md", "---\nsupersedes: b.md\n---\ngate one\n"),
        ("b.md", "---\nsupersedes: a.md\n---\ngate two\n"),
        ("copy.md", "gate copy\n"),
    ]);
    link(&f, "copy.md", CopyOf, "a.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "a.md"), None);
    assert_eq!(by(&m, "copy.md"), None);
}

#[test]
fn a_new_note_at_a_corrected_path_is_not_marked() {
    let (f, mut idx) = gate_fixture(&[
        ("target.md", "the gate code is 1234\n"),
        (
            "fix.md",
            "---\ncorrects: target.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "fix.md", Corrects, "target.md");
    std::fs::rename(
        f.vault.path().join("target.md"),
        f.vault.path().join("moved.md"),
    )
    .unwrap();
    f.put("target.md", "a new note about the gate\n");
    f.pass(&mut idx);
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "moved.md"), Some("fix.md"));
    assert_eq!(by(&m, "target.md"), None);
}

#[test]
fn a_new_note_at_a_deleted_corrected_path_is_not_marked() {
    let (f, mut idx) = gate_fixture(&[
        ("target.md", "the gate code is 1234\n"),
        (
            "fix.md",
            "---\ncorrects: target.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "fix.md", Corrects, "target.md");
    std::fs::remove_file(f.vault.path().join("target.md")).unwrap();
    f.pass(&mut idx);
    f.put("target.md", "a new note about the gate\n");
    f.pass(&mut idx);
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "target.md"), None);
}

#[test]
fn a_correct_still_marks_through_its_row_with_no_line() {
    let (f, mut idx) = gate_fixture(&[
        ("target.md", "the gate code is 1234\n"),
        (
            "fix.md",
            "---\ncorrects: target.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "fix.md", Corrects, "target.md");
    f.put("fix.md", "the gate code is 9999 now\n");
    f.pass(&mut idx);
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "target.md"), Some("fix.md"));
}

#[test]
fn a_supersedes_link_ignores_the_dates() {
    let (f, idx) = gate_fixture(&[
        (
            "old.md",
            "---\ndate: 2026-06-01\n---\nthe gate code is 1234\n",
        ),
        (
            "new.md",
            "---\ndate: 2026-01-01\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "new.md", Supersedes, "old.md");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "old.md"), Some("new.md"));
}

/// A link the person made wins over a file's line that says the reverse.
#[test]
fn a_link_beats_a_line_naming_the_reverse() {
    for (line, kind) in [("corrects", Corrects), ("supersedes", Supersedes)] {
        let (f, idx) = gate_fixture(&[
            ("a.md", "---\ndate: 2026-11-01\n---\ngate 200 dollars\n"),
            (
                "b.md",
                &format!("---\ndate: 2026-11-05\n{line}: a.md\n---\ngate 250 dollars\n"),
            ),
        ]);
        assert_eq!(by(&marks(&idx, Scope::Mine), "a.md"), Some("b.md"));
        link(&f, "a.md", kind, "b.md");
        let m = marks(&idx, Scope::Mine);
        assert_eq!(by(&m, "b.md"), Some("a.md"), "{line}");
        assert_eq!(by(&m, "a.md"), None, "{line}");
    }
}

#[test]
fn a_shared_search_never_takes_a_link_to_a_private_note() {
    let (f, idx) = gate_fixture(&[
        ("a.md", "---\ncorrects: b.md\n---\ngate one\n"),
        ("b.md", "---\nvisibility: private\n---\ngate two\n"),
    ]);
    link(&f, "b.md", Corrects, "a.md");
    f.share_all();
    let m = marks(&idx, Scope::SharedOnly);
    assert_eq!(by(&m, "a.md"), None);
    assert!(!m.contains_key("b.md"), "{m:?}");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "a.md"), Some("b.md"));
}

#[test]
fn two_lines_naming_each_other_mark_neither() {
    let (_f, idx) = gate_fixture(&[
        ("a.md", "---\ncorrects: b.md\n---\ngate one\n"),
        ("b.md", "---\ncorrects: a.md\n---\ngate two\n"),
    ]);
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "a.md"), None);
    assert_eq!(by(&m, "b.md"), None);
}

#[test]
fn two_links_naming_each_other_mark_neither() {
    for kind in [Corrects, Supersedes] {
        let (f, idx) = gate_fixture(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
        link(&f, "a.md", kind, "b.md");
        link(&f, "b.md", kind, "a.md");
        let m = marks(&idx, Scope::Mine);
        assert_eq!(by(&m, "a.md"), None);
        assert_eq!(by(&m, "b.md"), None);
    }
}

#[test]
fn a_shared_search_never_follows_a_private_copy_chain() {
    let (f, idx) = gate_fixture(&[
        ("orig.md", "the gate code is 1234\n"),
        (
            "mid.md",
            "---\nvisibility: private\n---\nthe gate code is 1234\n",
        ),
        ("copy.md", "a copy: the gate code is 1234\n"),
        (
            "fix.md",
            "---\ncorrects: orig.md\n---\nthe gate code is 9999\n",
        ),
    ]);
    link(&f, "copy.md", CopyOf, "mid.md");
    link(&f, "mid.md", CopyOf, "orig.md");
    f.share_all();
    let m = marks(&idx, Scope::SharedOnly);
    assert_eq!(by(&m, "orig.md"), Some("fix.md"));
    assert_eq!(by(&m, "copy.md"), None);
    assert!(!m.contains_key("mid.md"), "{m:?}");
    let m = marks(&idx, Scope::Mine);
    assert_eq!(by(&m, "copy.md"), Some("fix.md"));
}

#[test]
fn open_notes_leave_out_a_note_a_row_overtook() {
    let day = jiff::civil::date(2026, 11, 20);
    let (f, idx) = gate_fixture(&[
        (
            "a.md",
            "---\nowner: robin\ndate: 2026-11-20\n---\ngate one\n",
        ),
        (
            "b.md",
            "---\nowner: robin\ndate: 2026-11-21\n---\ngate two\n",
        ),
    ]);
    link(&f, "b.md", Supersedes, "a.md");
    let written: Vec<String> = idx
        .written_since("robin", day, jiff::civil::date(2026, 11, 28))
        .unwrap()
        .into_iter()
        .map(|w| w.path)
        .collect();
    assert_eq!(written, ["b.md"]);
}

#[test]
fn the_tutorial_never_offers_a_note_a_row_overtook() {
    let (f, idx) = gate_fixture(&[
        ("a.md", "---\nowner: robin\n---\ngate one\n"),
        ("b.md", "---\nowner: robin\n---\ngate two\n"),
    ]);
    link(&f, "b.md", Corrects, "a.md");
    let offered: Vec<String> = idx
        .unconfirmed("robin", jiff::civil::date(2026, 11, 28), 10)
        .unwrap()
        .into_iter()
        .map(|n| n.path)
        .collect();
    assert_eq!(offered, ["b.md"]);
}

/// A room is one conversation: its best post keeps its place and the rest of its posts wait below
/// the notes, so talk about a thing never buries the note that records it.
#[test]
fn a_rooms_other_posts_rank_below_the_notes() {
    let f = Fixture::new();
    for day in 1..=3 {
        f.put(
            &format!("rooms/chief/2026120{day}T000000Z-kiln.md"),
            "kiln firing kiln firing kiln firing schedule\n",
        );
    }
    f.put(
        "rooms/lane/20261204T000000Z-kiln.md",
        "kiln firing kiln firing schedule\n",
    );
    f.put(
        "kiln.md",
        "# Kiln\n\nThe kiln firing schedule is Tuesdays.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = idx
        .search(&query("kiln firing schedule"), None)
        .unwrap()
        .hits;
    assert_eq!(
        paths(&hits),
        [
            "rooms/lane/20261204T000000Z-kiln.md",
            "rooms/chief/20261201T000000Z-kiln.md",
            "kiln.md",
            "rooms/chief/20261202T000000Z-kiln.md",
            "rooms/chief/20261203T000000Z-kiln.md",
        ]
    );
}
