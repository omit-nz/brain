//! What a note's own dates and declarations do to a search: asking for the latest, and notes
//! another one corrects or supersedes. Ranking needs the cross-encoder, so ONNX Runtime.

use brain_index::{Found, Hit, Query, Scope, is_gap};
use brain_platform::clock::SystemClock;
use jiff::civil::{Date, date};

use super::Fixture;

const TODAY: Date = date(2026, 11, 28);

/// The older note answers the question in its own words; the newer one only in substance.
fn rental(f: &Fixture) {
    f.put(
        "rental.md",
        "---\ntitle: Hall rental decision\ndate: 2026-10-27\n---\nThe decision on hall rental: hall rental is a share of takings for weekend markets.\n",
    );
    f.put(
        "working-memory/p/direction.md",
        "2026-11-24 hall rental decision: bond fee plus flat weekly cleaning, on every booking.\n",
    );
}

fn query(text: &str) -> Query<'_> {
    Query {
        text,
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: true,
        include_rooms: false,
        today: TODAY,
    }
}

fn search(f: &Fixture, q: &Query<'_>) -> Found {
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.search(q, None, judge(q)).unwrap()
}

/// `search` with the whole vault chosen as the shared folder.
fn company_search(f: &Fixture, q: &Query<'_>) -> Found {
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    idx.search(q, None, judge(q)).unwrap()
}

fn ask(f: &Fixture, text: &str) -> Found {
    search(f, &query(text))
}

/// A search by words alone, where every note holding them is listed.
fn words(f: &Fixture, text: &str) -> Found {
    search(
        f,
        &Query {
            rerank: false,
            ..query(text)
        },
    )
}

fn paths(found: &Found) -> Vec<&str> {
    found.hits.iter().map(|h| h.path.as_str()).collect()
}

fn hit<'a>(found: &'a Found, path: &str) -> &'a Hit {
    found
        .hits
        .iter()
        .find(|h| h.path == path)
        .unwrap_or_else(|| panic!("no {path} in {:?}", paths(found)))
}

#[test]
fn a_query_for_the_latest_orders_by_date() {
    let f = Fixture::new();
    rental(&f);
    // A question about now on the subject both notes name: the newer goes first already.
    let now = ask(&f, "decision on hall rental");
    assert_eq!(paths(&now), ["working-memory/p/direction.md", "rental.md"]);
    assert_eq!(
        now.hits[1].older_than.as_deref(),
        Some("working-memory/p/direction.md")
    );
    let latest = ask(&f, "latest decision on hall rental");
    assert_eq!(
        paths(&latest),
        ["working-memory/p/direction.md", "rental.md"]
    );
    assert_eq!(latest.hits[0].said, Some(date(2026, 11, 24)));
}

#[test]
fn undated_hits_keep_their_places() {
    let f = Fixture::new();
    rental(&f);
    f.put(
        "undated.md",
        "---\ntitle: Hall rental decision\n---\nThe decision on hall rental: hall rental is under review.\n",
    );
    let latest = ask(&f, "latest decision on hall rental");
    // Its place is the one its score gives it.
    let at = paths(&latest).iter().position(|p| *p == "undated.md");
    let score = hit(&latest, "undated.md").score;
    let above = latest.hits.iter().filter(|h| h.score > score).count();
    assert_eq!(at, Some(above), "{:?}", paths(&latest));
    let dated: Vec<&str> = paths(&latest)
        .into_iter()
        .filter(|p| *p != "undated.md")
        .collect();
    assert_eq!(dated, ["working-memory/p/direction.md", "rental.md"]);
}

#[test]
fn a_current_question_keeps_score_order() {
    let f = Fixture::new();
    f.put(
        "vents-old.md",
        "---\ntitle: Greenhouse vent setup\ndate: 2026-10-01\n---\nThe current vent setup for the greenhouse is four roof vents, one per bay.\n",
    );
    f.put(
        "vents-new.md",
        "---\ntitle: Vent review\ndate: 2026-11-20\n---\nA review of how vents are used: the current setup works.\n",
    );
    let found = ask(&f, "how does the current greenhouse vent setup work");
    assert_eq!(paths(&found), ["vents-old.md", "vents-new.md"]);
}

#[test]
fn without_a_reranker_score_order_stands() {
    let f = Fixture::new();
    rental(&f);
    assert_eq!(paths(&words(&f, "decision on hall rental"))[0], "rental.md");
    // "latest" is in neither note, so the words fall back to any of them; the older still leads.
    assert_eq!(
        paths(&words(&f, "latest decision on hall rental"))[0],
        "rental.md"
    );
}

#[test]
fn a_future_date_counts_from_its_day() {
    let f = Fixture::new();
    f.put("call.md", "---\ndate: 2026-11-30\n---\nthe quince call\n");
    let on = |today| {
        let q = Query {
            rerank: false,
            include_rooms: false,
            today,
            ..query("quince")
        };
        search(&f, &q).hits[0].said
    };
    assert_eq!(on(date(2026, 11, 28)), None);
    assert_eq!(on(date(2026, 11, 30)), Some(date(2026, 11, 30)));
}

#[test]
fn a_file_time_never_dates_a_note() {
    let f = Fixture::new();
    f.put("a.md", "quince\n");
    let found = words(&f, "quince");
    assert_eq!(found.hits[0].said, None);
    assert_eq!(found.hits[0].changed, None);
}

#[test]
fn an_undated_note_shows_first_seen_and_is_never_latest() {
    let f = Fixture::new();
    f.put(
        "watering.md",
        "---\ntitle: Watering decision\ndate: 2026-10-01\n---\nThe decision on watering: water the tomatoes every second morning.\n",
    );
    f.put(
        "notes/watering.md",
        "watering decision: water the tomatoes at dusk, every day.\n",
    );
    let (_, day) = f.pass_on(&mut f.index(), &SystemClock);
    let latest = ask(&f, "latest decision on watering");
    assert_eq!(paths(&latest), ["watering.md", "notes/watering.md"]);
    let undated = hit(&latest, "notes/watering.md");
    assert_eq!(undated.said, None);
    assert_eq!(undated.first_seen, day);
}

#[test]
fn a_restored_folder_does_not_read_as_news() {
    let f = Fixture::new();
    let text = "---\ndate: 2026-03-02\n---\nquince cuttings go in the shade house\n";
    f.put("a.md", text);
    words(&f, "quince");
    f.put("restored/a.md", text);
    let (_, day) = f.pass_on(&mut f.index(), &SystemClock);
    let found = words(&f, "quince");
    let copy = hit(&found, "restored/a.md");
    assert_eq!(copy.said, Some(date(2026, 3, 2)));
    assert_eq!(copy.changed, None);
    assert_eq!(copy.first_seen, day);
}

#[test]
fn changed_is_the_day_brain_saw_the_words_change() {
    let f = Fixture::new();
    f.put("a.md", "quince cuttings go in the shade house\n");
    words(&f, "quince");
    f.put("a.md", "quince cuttings go in the glasshouse\n");
    let (_, day) = f.pass_on(&mut f.index(), &SystemClock);
    assert_eq!(words(&f, "quince").hits[0].changed, Some(day));
}

const OLD_ID: &str = "0195f2e0-0000-7000-8000-0000000000d1";

fn old_note(f: &Fixture) {
    f.put(
        "plan/old-plan.md",
        &format!("---\nid: {OLD_ID}\ndate: 2026-11-27\n---\npoint the quince at the copy\n"),
    );
}

#[test]
fn a_corrected_note_is_shown_overtaken_under_its_correction() {
    let f = Fixture::new();
    old_note(&f);
    // The same day, and sharing none of the words searched for.
    f.put(
        "0-inbox/correction.md",
        &format!("---\ndate: 2026-11-27\ncorrects: {OLD_ID}\n---\ndone already\n"),
    );
    let found = words(&f, "quince copy");
    assert_eq!(paths(&found), ["0-inbox/correction.md", "plan/old-plan.md"]);
    assert_eq!(
        hit(&found, "plan/old-plan.md").overtaken_by.as_deref(),
        Some("0-inbox/correction.md")
    );
    assert!(hit(&found, "0-inbox/correction.md").added);
    assert!(!hit(&found, "plan/old-plan.md").added);
}

/// A note given an id after brain first saw it keeps its first record, under another id; a
/// correction names the id the file holds, and finds it.
#[test]
fn a_correction_finds_a_note_by_the_id_its_file_holds() {
    let f = Fixture::new();
    f.put("plan/old-plan.md", "point the quince at the copy\n");
    words(&f, "quince");
    old_note(&f);
    f.put(
        "0-inbox/correction.md",
        &format!("---\ncorrects: {OLD_ID}\n---\ndone already\n"),
    );
    let found = words(&f, "quince");
    assert_ne!(hit(&found, "plan/old-plan.md").note.to_string(), OLD_ID);
    assert_eq!(
        hit(&found, "plan/old-plan.md").overtaken_by.as_deref(),
        Some("0-inbox/correction.md")
    );
}

#[test]
fn supersedes_takes_a_path_a_file_name_or_a_link() {
    for name in [
        "plan/old-plan.md",
        "old-plan.md",
        "old-plan",
        "\"[[old-plan]]\"",
        "[[old-plan]]",
        OLD_ID,
    ] {
        let f = Fixture::new();
        old_note(&f);
        f.put("new.md", &format!("---\nsupersedes: {name}\n---\nlater\n"));
        let found = words(&f, "quince");
        assert_eq!(paths(&found), ["new.md", "plan/old-plan.md"], "{name}");
    }
}

#[test]
fn supersedes_free_text_a_shared_stem_or_an_older_note_marks_nothing() {
    let marked = |f: &Fixture| {
        words(f, "quince")
            .hits
            .iter()
            .any(|h| h.overtaken_by.is_some())
    };
    for name in ["the old plan for quinces", "nothing; extends old-plan"] {
        let f = Fixture::new();
        old_note(&f);
        f.put("new.md", &format!("---\nsupersedes: {name}\n---\nlater\n"));
        assert!(!marked(&f), "{name}");
    }
    let f = Fixture::new();
    old_note(&f);
    f.put("other/old-plan.md", "another quince of that name\n");
    f.put("new.md", "---\nsupersedes: old-plan\n---\nlater\n");
    assert!(!marked(&f), "a stem two notes share");
    let f = Fixture::new();
    old_note(&f);
    f.put(
        "new.md",
        "---\ndate: 2026-01-01\nsupersedes: old-plan\n---\nearlier\n",
    );
    assert!(!marked(&f), "an older note");
}

/// A memory copy's date is read from its own words, and a later one there wins over a person's
/// `supersedes`. `corrects` asks no date, so it still counts.
#[test]
fn a_later_date_in_a_memory_copy_outdates_a_supersedes_naming_it() {
    let f = Fixture::new();
    f.put(
        "working-memory/p/gate.md",
        "gate rule\n\nRevisit the quince gate after 2026-11-20.\n",
    );
    f.put(
        "new.md",
        "---\ndate: 2026-11-15\nsupersedes: gate\n---\nquince\n",
    );
    assert!(marked(&f).is_empty());
    f.put(
        "new.md",
        "---\ndate: 2026-11-15\ncorrects: working-memory/p/gate.md\n---\nquince\n",
    );
    assert_eq!(marked(&f), ["working-memory/p/gate.md"]);
}

#[test]
fn two_notes_naming_each_other_mark_neither() {
    let f = Fixture::new();
    f.put("a.md", "---\nsupersedes: b\n---\nquince\n");
    f.put("b.md", "---\nsupersedes: a\n---\nquince\n");
    let found = words(&f, "quince");
    assert!(found.hits.iter().all(|h| h.overtaken_by.is_none()));
}

#[test]
fn an_added_overtaker_raises_none_of_its_own() {
    let f = Fixture::new();
    f.put("a.md", "quince\n");
    f.put("b.md", "---\nsupersedes: a\n---\npear\n");
    f.put("c.md", "---\nsupersedes: b\n---\nplum\n");
    let found = words(&f, "quince");
    assert_eq!(paths(&found), ["b.md", "a.md"]);
    assert!(found.hits[0].added);
    assert_eq!(found.hits[0].overtaken_by.as_deref(), Some("c.md"));
}

#[test]
fn a_ring_of_judged_notes_ends() {
    let f = Fixture::new();
    f.put("a.md", "---\nsupersedes: b\n---\nquince\n");
    f.put("b.md", "---\nsupersedes: c\n---\nquince\n");
    f.put("c.md", "---\nsupersedes: a\n---\nquince\n");
    let found = words(&f, "quince");
    let mut listed = paths(&found);
    listed.sort_unstable();
    assert_eq!(listed, ["a.md", "b.md", "c.md"]);
}

#[test]
fn a_ring_of_three_is_listed_once_each() {
    let f = Fixture::new();
    f.put("a.md", "---\nsupersedes: b\n---\nquince\n");
    f.put("b.md", "---\nsupersedes: c\n---\npear\n");
    f.put("c.md", "---\nsupersedes: a\n---\nplum\n");
    // Only a.md is judged, so only the note over it is added.
    assert_eq!(paths(&words(&f, "quince")), ["c.md", "a.md"]);
}

#[test]
fn an_overtaker_stays_within_the_limit_and_never_fills_a_gap() {
    let f = Fixture::new();
    old_note(&f);
    f.put("new.md", "---\nsupersedes: old-plan\n---\nlater\n");
    let one = search(
        &f,
        &Query {
            limit: 1,
            rerank: false,
            ..query("quince")
        },
    );
    assert_eq!(paths(&one), ["new.md"]);
    let question = "who won the football world cup in the year of the quince";
    assert_eq!(paths(&words(&f, question)), ["new.md", "plan/old-plan.md"]);
    let none = ask(&f, question);
    assert!(is_gap(&none), "{:?}", paths(&none));
    assert_eq!(paths(&none), Vec::<&str>::new());
}

#[test]
fn a_private_overtaker_is_not_shown_to_search_company() {
    let f = Fixture::new();
    f.put("old.md", "---\nvisibility: shared\n---\nthe quince rule\n");
    f.put(
        "new.md",
        "---\nvisibility: private\nsupersedes: old\n---\nsecret\n",
    );
    // A shared declaration, so the company view has some to read.
    f.put(
        "other.md",
        "---\nvisibility: shared\nsupersedes: nothing\n---\npear\n",
    );
    let q = Query {
        scope: Scope::SharedOnly,
        rerank: false,
        ..query("quince")
    };
    let found = company_search(&f, &q);
    assert_eq!(paths(&found), ["old.md"]);
    assert_eq!(found.hits[0].overtaken_by, None);
}

/// Each one-name declaration in `new.md` against `old_note`'s neighbours, and whether any is marked.
fn marked(f: &Fixture) -> Vec<String> {
    let mut over: Vec<String> = words(f, "quince")
        .hits
        .iter()
        .filter(|h| h.overtaken_by.is_some())
        .map(|h| h.path.clone())
        .collect();
    over.sort();
    over
}

#[test]
fn an_exact_path_wins_over_a_shared_file_name() {
    let f = Fixture::new();
    f.put("plan.md", "the quince plan\n");
    f.put("x/plan.md", "another quince plan\n");
    f.put("fix.md", "---\ncorrects: plan.md\n---\nfixed\n");
    assert_eq!(marked(&f), ["plan.md"]);
}

#[test]
fn corrects_takes_an_id_or_a_path_only() {
    for name in [
        "old-plan",
        "old-plan.md",
        "[[old-plan]]",
        "\"[[old-plan]]\"",
    ] {
        let f = Fixture::new();
        old_note(&f);
        f.put("new.md", &format!("---\ncorrects: {name}\n---\nlater\n"));
        assert_eq!(marked(&f), Vec::<String>::new(), "{name}");
    }
    for name in [OLD_ID, "plan/old-plan.md"] {
        let f = Fixture::new();
        old_note(&f);
        f.put("new.md", &format!("---\ncorrects: {name}\n---\nlater\n"));
        assert_eq!(marked(&f), ["plan/old-plan.md"], "{name}");
    }
}

#[test]
fn brackets_and_suffixes_are_stripped_only_from_a_whole_link() {
    // A name that only looks like a link or an anchor is taken whole.
    for (name, note) in [
        ("[[Smith, John]]", "john.md"),
        ("\"C# tips\"", "C.md"),
        ("\"plan|draft\"", "plan.md"),
    ] {
        let f = Fixture::new();
        f.put(note, "quince\n");
        f.put("new.md", &format!("---\nsupersedes: {name}\n---\nlater\n"));
        assert_eq!(marked(&f), Vec::<String>::new(), "{name}");
    }
    for name in ["\"[[old-plan|the old one]]\"", "\"[[old-plan#why]]\""] {
        let f = Fixture::new();
        old_note(&f);
        f.put("new.md", &format!("---\nsupersedes: {name}\n---\nlater\n"));
        assert_eq!(marked(&f), ["plan/old-plan.md"], "{name}");
    }
    let f = Fixture::new();
    f.put("a#1.md", "quince\n");
    f.put("new.md", "---\nsupersedes: a#1\n---\nlater\n");
    assert_eq!(marked(&f), ["a#1.md"], "a name holding the mark");
}

#[test]
fn a_name_two_views_disagree_on_marks_nothing_in_either() {
    let f = Fixture::new();
    f.put("x/plan.md", "---\nvisibility: shared\n---\nquince\n");
    f.put("y/plan.md", "---\nvisibility: private\n---\nquince\n");
    f.put(
        "new.md",
        "---\nvisibility: shared\nsupersedes: plan\n---\nlater\n",
    );
    assert_eq!(marked(&f), Vec::<String>::new());
    let company = Query {
        scope: Scope::SharedOnly,
        rerank: false,
        ..query("quince")
    };
    let found = company_search(&f, &company);
    assert!(
        found.hits.iter().all(|h| h.overtaken_by.is_none()),
        "{:?}",
        paths(&found)
    );
}

/// `old.md` outranks `new.md`, which supersedes it.
fn outranked(f: &Fixture) {
    f.put("old.md", "quince quince quince\n");
    f.put(
        "new.md",
        "---\nsupersedes: old\n---\nquince and much else besides\n",
    );
}

#[test]
fn a_listed_overtaker_moves_above_the_note_it_replaces() {
    let f = Fixture::new();
    outranked(&f);
    let found = words(&f, "quince");
    assert_eq!(paths(&found), ["new.md", "old.md"]);
    assert!(!found.hits[0].added);
}

#[test]
fn an_overtaker_found_past_the_limit_was_still_judged() {
    let f = Fixture::new();
    outranked(&f);
    let one = search(
        &f,
        &Query {
            limit: 1,
            rerank: false,
            ..query("quince")
        },
    );
    assert_eq!(paths(&one), ["new.md"]);
    assert!(!one.hits[0].added);
}

#[test]
fn an_overtaker_already_above_keeps_its_place() {
    let f = Fixture::new();
    f.put(
        "new.md",
        "---\nsupersedes: old\n---\nquince quince quince quince\n",
    );
    f.put("mid.md", "quince quince in a jar\n");
    f.put(
        "old.md",
        "quince in a jar on a shelf in the pantry with the rest\n",
    );
    assert_eq!(paths(&words(&f, "quince")), ["new.md", "mid.md", "old.md"]);
}

#[test]
fn a_note_naming_itself_is_not_overtaken() {
    let f = Fixture::new();
    f.put("a.md", "---\nsupersedes: a\n---\nquince\n");
    assert_eq!(marked(&f), Vec::<String>::new());
}

#[test]
fn the_newest_of_two_overtakers_is_named() {
    let f = Fixture::new();
    f.put("a.md", "quince\n");
    f.put("b.md", "---\ndate: 2026-11-20\nsupersedes: a\n---\npear\n");
    f.put("c.md", "---\ndate: 2026-11-01\nsupersedes: a\n---\nplum\n");
    let found = words(&f, "quince");
    assert_eq!(hit(&found, "a.md").overtaken_by.as_deref(), Some("b.md"));
}

#[test]
fn a_listed_note_holds_every_note_that_overtakes_it_newest_first_and_no_post() {
    let f = Fixture::new();
    f.put("a.md", "quince\n");
    for (path, day) in [
        ("b.md", "2026-11-01"),
        ("c.md", "2026-11-20"),
        ("rooms/squads/20261121T080000Z-p.md", "2026-11-21"),
        ("Rooms/squads/20261122T080000Z-q.md", "2026-11-22"),
    ] {
        f.put(
            path,
            &format!("---\ndate: {day}\nsupersedes: a\n---\npear\n"),
        );
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    let listed = idx.listed(TODAY).unwrap();
    let a = listed.iter().find(|n| n.path == "a.md").unwrap();
    assert_eq!(a.overtakers, ["c.md", "b.md"]);
}

#[test]
fn an_earlier_dated_correction_still_marks() {
    let f = Fixture::new();
    old_note(&f);
    f.put(
        "fix.md",
        &format!("---\ndate: 2026-11-20\ncorrects: {OLD_ID}\n---\nlater\n"),
    );
    assert_eq!(marked(&f), ["plan/old-plan.md"]);
}

#[test]
fn a_framed_question_finds_its_topic() {
    let f = Fixture::new();
    f.put(
        "fees.md",
        "Hall rental is a bond fee plus weekly cleaning.\n",
    );
    let found = ask(&f, "what was the latest decision we made on hall rental");
    assert!(!is_gap(&found));
    assert_eq!(paths(&found), ["fees.md"]);
    assert!(found.near.is_empty(), "answered, so nothing is only close");
}

#[test]
fn a_stripped_query_with_nothing_left_keeps_the_first_run() {
    let f = Fixture::new();
    f.put(
        "ship.md",
        "---\ntitle: Decision\n---\nThe latest decision: ship on Friday.\n",
    );
    let found = ask(&f, "latest decision on");
    assert_eq!(paths(&found), ["ship.md"]);
}

/// The jam notes: the framed question finds `plain` and `note`, and only the topic finds `sugar`,
/// which outscores both.
fn jam(f: &Fixture, date: &str) {
    let front = |title: &str| format!("---\ntitle: {title}\n{date}---\n");
    f.put(
        "plain.md",
        &format!(
            "{}Quince jam sets after forty minutes.\n",
            front("Quince jam")
        ),
    );
    f.put(
        "note.md",
        &format!(
            "{}A note on quince jam: use ripe fruit.\n",
            front("Quince jam note")
        ),
    );
}

#[test]
fn an_undated_topic_hit_sorts_by_score_among_the_first_runs() {
    let f = Fixture::new();
    jam(&f, "");
    f.put("sugar.md", "quince jam needs less sugar\n");
    let found = ask(&f, "latest note on quince jam");
    assert_eq!(paths(&found), ["sugar.md", "note.md", "plain.md"]);
}

#[test]
fn notes_of_one_day_keep_score_order() {
    let f = Fixture::new();
    jam(&f, "date: 2026-11-20\n");
    let found = ask(&f, "latest note on quince jam");
    assert_eq!(paths(&found), ["note.md", "plain.md"]);
}

/// A long note about many things: the framed question is under the floor against it, and short
/// notes that name the topic outrank it when the topic is asked alone, past what is judged.
#[test]
fn the_topic_is_also_judged_against_what_the_whole_question_found() {
    let f = Fixture::new();
    let filler = "The product keeps notes on the computer they were written on and searches them there. Each session starts by reading what is due and what the room holds. Rules are checked before a tool runs and every verdict is kept beside the call it judged. ".repeat(3);
    f.put(
        "direction.md",
        &format!(
            "---\ndate: 2026-11-24\n---\n{filler} Hall rental: bond fee plus cleaning. {filler} Most recent of all: a decision about the ladder.\n"
        ),
    );
    for n in 0..35 {
        f.put(
            &format!("page{n:02}.md"),
            "---\ndate: 2026-10-01\n---\nhall rental page: the font is too small on a phone\n",
        );
    }
    let framed = ask(&f, "most recent decision about hall rental");
    assert_eq!(paths(&framed)[0], "direction.md", "{:?}", paths(&framed));
}

const POST: &str = "rooms/r/20261120T100000Z-bond.md";

/// A post as brain writes one, with `more` frontmatter lines after its own. 10:00 UTC is the 20th
/// from UTC-10 to UTC+13, so the test holds wherever it runs.
fn post(f: &Fixture, more: &str) {
    f.put(
        POST,
        &format!(
            "---\nroom: r\nauthor: a\nposted: 2026-11-20T10:00:00Z\ntitle: bond\n{more}---\nhall rental bond fee\n"
        ),
    );
}

/// `words` with room posts asked for; unasked, the post is not listed.
fn post_words(f: &Fixture, text: &str) -> Found {
    assert!(!paths(&words(f, text)).contains(&POST));
    search(
        f,
        &Query {
            rerank: false,
            include_rooms: true,
            ..query(text)
        },
    )
}

#[test]
fn a_room_post_is_said_on_the_day_it_was_posted() {
    let f = Fixture::new();
    post(&f, "");
    assert_eq!(
        hit(&post_words(&f, "hall rental bond"), POST).said,
        Some(date(2026, 11, 20))
    );
}

#[test]
fn a_post_holding_both_keys_is_said_when_posted() {
    let f = Fixture::new();
    post(&f, "date: 2026-11-02\n");
    assert_eq!(
        hit(&post_words(&f, "hall rental bond"), POST).said,
        Some(date(2026, 11, 20))
    );
}

#[test]
fn a_note_saying_posted_keeps_its_date() {
    let f = Fixture::new();
    f.put(
        "notes/bond.md",
        "---\nposted: 2026-11-20T10:00:00Z\ndate: 2026-11-02\n---\nhall rental bond fee\n",
    );
    assert_eq!(
        hit(&words(&f, "hall rental bond"), "notes/bond.md").said,
        Some(date(2026, 11, 2))
    );
}

/// The reranker a query asks for: the process's own, as a test with no daemon has.
fn judge(q: &Query<'_>) -> Option<&'static dyn brain_index::rerank::Reranker> {
    q.rerank.then(|| {
        brain_index::rerank::local().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does")
            as &dyn brain_index::rerank::Reranker
    })
}

#[test]
fn a_name_in_another_case_or_script_finds_its_note() {
    let f = Fixture::new();
    f.put("Klienten/Über Plan.md", "quince\n");
    f.put(
        "b.md",
        "---\nsupersedes: \"[[über plan|the plan]]\"\n---\npear\n",
    );
    let found = words(&f, "quince");
    assert_eq!(
        hit(&found, "Klienten/Über Plan.md").overtaken_by.as_deref(),
        Some("b.md")
    );
}

#[test]
fn a_name_two_notes_answer_to_marks_neither() {
    let f = Fixture::new();
    f.put("x/plan.md", "quince\n");
    f.put("y/Plan.md", "quince\n");
    f.put("b.md", "---\nsupersedes: plan\n---\npear\n");
    let found = words(&f, "quince");
    assert!(found.hits.iter().all(|h| h.overtaken_by.is_none()));
}

#[test]
fn a_file_name_a_path_and_an_id_each_name_their_note() {
    let f = Fixture::new();
    f.put("x/one.md", "quince\n");
    f.put("x/two.md", "quince\n");
    f.put(
        "x/three.md",
        "---\nid: 0195f2e0-0000-7000-8000-0000000000aa\n---\nquince\n",
    );
    f.put(
        "b.md",
        "---\nsupersedes: [one.md, x/two.md, 0195F2E0-0000-7000-8000-0000000000AA]\n---\npear\n",
    );
    let found = words(&f, "quince");
    for path in ["x/one.md", "x/two.md", "x/three.md"] {
        assert_eq!(
            hit(&found, path).overtaken_by.as_deref(),
            Some("b.md"),
            "{path}"
        );
    }
}

#[test]
fn a_root_note_is_named_by_its_path_and_by_a_heading_link() {
    let f = Fixture::new();
    f.put("one.md", "quince\n");
    f.put("two.md", "quince\n");
    f.put(
        "b.md",
        "---\nsupersedes: [one.md, \"[[two#History]]\"]\n---\npear\n",
    );
    let found = words(&f, "quince");
    for path in ["one.md", "two.md"] {
        assert_eq!(
            hit(&found, path).overtaken_by.as_deref(),
            Some("b.md"),
            "{path}"
        );
    }
}

#[test]
fn a_file_name_two_notes_answer_to_marks_neither() {
    let f = Fixture::new();
    f.put("x/plan.md", "quince\n");
    f.put("y/plan.md", "quince\n");
    f.put("b.md", "---\nsupersedes: plan.md\n---\npear\n");
    let found = words(&f, "quince");
    assert!(found.hits.iter().all(|h| h.overtaken_by.is_none()));
}

#[test]
fn a_greek_name_ending_in_sigma_finds_its_note() {
    let f = Fixture::new();
    f.put("ΟΔΟΣ.md", "quince\n");
    f.put("b.md", "---\nsupersedes: ΟΔΟΣ.md\n---\npear\n");
    let found = words(&f, "quince");
    assert_eq!(hit(&found, "ΟΔΟΣ.md").overtaken_by.as_deref(), Some("b.md"));
}

/// A name with the final sigma finds the note whose file name holds a plain one.
#[test]
fn a_final_sigma_name_finds_a_plain_sigma_note() {
    let f = Fixture::new();
    f.put("οδοσ.md", "quince\n");
    f.put("b.md", "---\nsupersedes: οδος.md\n---\npear\n");
    let found = words(&f, "quince");
    assert_eq!(hit(&found, "οδοσ.md").overtaken_by.as_deref(), Some("b.md"));
}

/// Two notes whose names differ only in the final sigma are one name to a declaration, so it
/// marks neither.
#[test]
fn two_notes_differing_only_in_the_final_sigma_answer_to_neither() {
    let f = Fixture::new();
    // In two folders: a case-insensitive disk holds one file for the two.
    f.put("one/οδος.md", "quince\n");
    f.put("two/οδοσ.md", "quince\n");
    f.put("b.md", "---\nsupersedes: οδος.md\n---\npear\n");
    let found = words(&f, "quince");
    for path in ["one/οδος.md", "two/οδοσ.md"] {
        assert_eq!(hit(&found, path).overtaken_by, None, "{path}");
    }
}

/// A name typed with a plain sigma at the end still finds the note whose file name ends in a
/// final one, as the other way round does.
#[test]
fn a_plain_sigma_name_finds_a_final_sigma_note() {
    let f = Fixture::new();
    f.put("ΟΔΟΣ.md", "quince\n");
    f.put("b.md", "---\nsupersedes: οδοσ.md\n---\npear\n");
    let found = words(&f, "quince");
    assert_eq!(hit(&found, "ΟΔΟΣ.md").overtaken_by.as_deref(), Some("b.md"));
}
