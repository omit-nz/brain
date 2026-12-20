//! What a search means: a question no note answers is logged as a gap, against the nearest
//! area, and filled once a note answers it.

use brain_index::RERANK_FLOOR;
use brain_index::activity::Activity;
use brain_platform::clock::{Clock, SystemClock};
use brain_report::Event;
use serde_json::{Value, json};

use super::Home;

fn open_gaps(h: &Home) -> Vec<Value> {
    h.json(&["gaps", "--json"])["open"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn search_json_says_gap() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    let found = h.json(&["search", "--json", "pruning"]);
    assert_eq!(found["gap"], false);
    assert_eq!(found["hits"][0]["path"], "a.md");
    let missed = h.json(&["search", "--json", "zeppelin"]);
    assert_eq!(missed["gap"], true);
}

/// With ONNX Runtime, as every install has it, `brain search` reranks: a note that shares the
/// question's words but does not answer it is not listed, and with only such notes it is a gap.
#[test]
fn search_with_the_runtime_lists_only_what_answers() {
    let ort = std::env::var_os("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = Home::new();
    h.init();
    h.put(
        "recipe.md",
        "French toast: bread soaked in eggs and milk, fried in butter, a breakfast in France.\n",
    );
    h.run(&["index"]);
    let search = || {
        let out = h
            .brain_with_runtime(&ort)
            .args(["search", "--json", "what is the capital of France"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let missed = search();
    assert_eq!(missed["gap"], true, "{missed}");
    assert_eq!(missed["hits"], json!([]), "{missed}");
    h.put(
        "answer.md",
        "Paris is the capital and largest city of France.\n",
    );
    h.run(&["index"]);
    let found = search();
    assert_eq!(found["gap"], false, "{found}");
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["answer.md"], "{found}");
}

/// A bare word the notes plainly hold is listed with the runtime too, and logs no gap.
#[test]
fn a_one_word_search_with_the_runtime_lists_the_note_holding_it() {
    let ort = std::env::var_os("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = Home::new();
    h.init();
    h.put(
        "meeting.md",
        "# Meeting notes with the plumber\n\nThe plumber wants a booking form. They asked for a meeting next Thursday to see a draft.\n",
    );
    h.run(&["index"]);
    let out = h
        .brain_with_runtime(&ort)
        .args(["search", "--json", "meeting"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let found: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(found["gap"], false, "{found}");
    assert_eq!(found["hits"][0]["path"], "meeting.md", "{found}");
    assert!(open_gaps(&h).is_empty());
}

#[test]
fn a_search_with_nothing_above_the_floor_logs_a_gap() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    let out = h.run(&["search", "zeppelin", "hangar"]);
    assert!(
        out.starts_with("no note answers this; logged as a gap"),
        "{out}"
    );
    let gaps = open_gaps(&h);
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0]["query"], "zeppelin hangar");
    assert_eq!(gaps[0]["door"], "cli");
}

/// `NEAR_FLOOR` in crates/brain-index/src/search.rs, private there: with no hit, the lowest
/// score still named as close.
const NEAR_FLOOR: f64 = -7.0;

/// A gap still names the notes on its subject, apart from the hits, at the terminal and in JSON.
/// The question is about the orchard but not answered by the note. The reranker scores the note
/// near the middle of the margin (about -3.35 on linux, margin -5.0 to -2.0), and the margin is a
/// tripwire: a score outside it fails with its numbers before it can flip the gap.
#[test]
fn a_gap_names_the_closest_notes() {
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = Home::new();
    h.init();
    h.put(
        "garden/pruning.md",
        "# Orchard pruning\n\nPrune the apple trees in July while they are dormant.\n",
    );
    h.run(&["index"]);
    let run = |args: &[&str]| {
        let out = h.brain_with_runtime(&ort).args(args).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let words = "which apple varieties grow best in an orchard";
    let out = run(&["search", "--json", words]);
    let found: Value = serde_json::from_str(&out).unwrap();
    let best = ["hits", "near"]
        .iter()
        .flat_map(|k| found[*k].as_array().unwrap())
        .map(|hit| hit["score"].as_f64().unwrap())
        .fold(f64::NEG_INFINITY, f64::max);
    let said = format!(
        "best score {best:.2}, floor {RERANK_FLOOR:.1}, near floor {NEAR_FLOOR:.1}, in {found}"
    );
    assert_eq!(found["gap"], true, "{said}");
    assert_eq!(found["hits"], serde_json::json!([]), "{said}");
    assert_eq!(found["near"][0]["path"], "garden/pruning.md", "{said}");
    // The margin, not only the side: 2 under the floor and 2 over the near floor.
    assert!(best <= RERANK_FLOOR - 2.0, "{said}");
    assert!(best >= NEAR_FLOOR + 2.0, "{said}");
    let out = run(&["search", words]);
    assert!(
        out.starts_with(
            "no note answers this; logged as a gap\nclosest notes, which may not answer it:\n"
        ),
        "{out}\n{said}"
    );
    assert!(out.contains("pruning.md"), "{out}\n{said}");
    assert_eq!(open_gaps(&h)[0]["area"], "garden");
}

/// Without a reranker a gap can still list hits by meaning, under the same line.
#[test]
fn an_unreranked_gap_says_its_notes_may_not_answer() {
    let h = Home::new();
    h.init();
    h.put("a.md", "the acme account renews in march\n");
    let run = |args: &[&str]| {
        let out = h
            .brain()
            .env("BRAIN_TEST_EMBEDDER", "1")
            .args(args)
            .output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    run(&["index"]);
    let out = run(&["search", "what", "is", "the", "wifi", "password"]);
    assert!(
        out.starts_with(
            "no note answers this; logged as a gap\nclosest notes, which may not answer it:\n"
        ),
        "{out}"
    );
}

#[test]
fn a_search_that_matches_a_word_logs_no_gap() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    let out = h.run(&["search", "pruning"]);
    assert!(!out.contains("gap"), "{out}");
    assert!(open_gaps(&h).is_empty());
}

#[test]
fn a_gap_names_the_nearest_area() {
    let h = Home::new();
    h.init();
    h.put("clients/acme.md", "the acme account renews in march\n");
    let embed = |args: &[&str]| {
        let out = h
            .brain()
            .env("BRAIN_TEST_EMBEDDER", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    embed(&["index"]);
    embed(&["search", "what is the wifi password"]);
    let gaps = open_gaps(&h);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0]["area"], "clients");
}

/// A question asked again while its gap is open is the same gap, listed and counted once, however
/// it is cased or spaced.
#[test]
fn a_question_asked_again_is_one_gap() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    h.run(&["search", "zeppelin hangar"]);
    h.run(&["search", " Zeppelin Hangar "]);
    let gaps = open_gaps(&h);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let usage = h.run(&["usage"]);
    assert!(usage.contains("gap_logged  cli  1"), "{usage}");
}

#[test]
fn a_gap_is_filled_when_a_note_answers_it() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    h.run(&["search", "zeppelin"]);
    assert_eq!(open_gaps(&h).len(), 1);
    h.put("z.md", "the zeppelin is moored at the north field\n");
    let out = h.run(&["index"]);
    assert!(out.contains("1 gap filled"), "{out}");
    let g = h.json(&["gaps", "--json"]);
    assert_eq!(g["open"].as_array().unwrap().len(), 0);
    assert_eq!(g["filled_last_30_days"], 1);
    assert!(h.run(&["gaps"]).contains("1 filled in the last 30 days"));
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
    let today = activity.day(SystemClock.today()).unwrap();
    let filled: u64 = today
        .iter()
        .filter(|(e, _, _)| *e == Event::GapFilled)
        .map(|(_, _, n)| n)
        .sum();
    assert_eq!(filled, 1);
}

/// The daemon's and `brain index`'s recheck judges a gap as a search does: with the runtime, a new
/// note that only shares the question's words leaves the gap open, and one that answers fills it.
#[test]
fn with_the_runtime_a_gap_is_filled_only_by_an_answer() {
    let ort = std::env::var_os("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = Home::new();
    h.init();
    let run = |args: &[&str]| {
        let out = h.brain_with_runtime(&ort).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    h.put(
        "recipe.md",
        "French toast: bread soaked in eggs and milk, fried in butter, a breakfast in France.\n",
    );
    run(&["index"]);
    run(&["search", "what is the capital of France"]);
    assert_eq!(open_gaps(&h).len(), 1);
    h.put(
        "packing.md",
        "Packing for France: passport, plug adapter, a phrasebook for the capital's cafes.\n",
    );
    let out = run(&["index"]);
    assert!(!out.contains("gap filled"), "{out}");
    assert_eq!(open_gaps(&h).len(), 1);
    h.put(
        "answer.md",
        "Paris is the capital and largest city of France.\n",
    );
    let out = run(&["index"]);
    assert!(out.contains("1 gap filled"), "{out}");
}

#[test]
fn a_gap_taken_back_while_a_recheck_holds_it_is_not_counted_filled() {
    let h = Home::new();
    h.init();
    h.put("a.md", "orchard pruning schedule\n");
    h.run(&["index"]);
    h.run(&["search", "zeppelin"]);
    h.put("z.md", "the zeppelin is moored at the north field\n");
    let rechecking = crate::confined(&crate::built(), h.user.path())
        .arg("index")
        .env("BRAIN_HOME", h.home.path())
        .env_remove("ORT_DYLIB_PATH")
        .env("BRAIN_TEST_RECHECK_PAUSE_MS", "5000")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The recheck has read the gap and is held before it searches.
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
    let today = SystemClock.today();
    let gap = activity.open_gaps(1).unwrap().remove(0);
    activity.withdraw_gap(gap.id, today, gap.door).unwrap();
    let out = rechecking.wait_with_output().unwrap();
    assert!(out.status.success());
    let filled = activity.day(today).unwrap();
    assert!(
        !filled.iter().any(|(e, _, _)| *e == Event::GapFilled),
        "{filled:?}"
    );
}
