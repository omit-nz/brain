//! A newer note on the question's subject is shown above an older one for a question about now,
//! and the older stays, marked. Ranking needs the cross-encoder, so ONNX Runtime.

use brain_index::store::Store;
use brain_index::{Found, Hit, Link, Query, Scope};
use jiff::civil::{Date, date};
use uuid::Uuid;

use super::{Fixture, now};

const TODAY: Date = date(2026, 11, 28);
const NOW: &str = "what is the kiln firing price";
const OLD: &str = "kiln-price.md";
const NEW: &str = "kiln-price-change.md";

/// The older note answers in the question's own words; the newer one in substance. Both hold
/// every word of the question that names something.
fn pair(f: &Fixture, dir: &str, new_date: Option<&str>) {
    f.put(
        &format!("{dir}{OLD}"),
        "---\ntitle: Kiln firing price\ndate: 2026-11-20\n---\nThe kiln firing price is NZ$40 a load.\n",
    );
    let date = new_date.map_or(String::new(), |d| format!("date: {d}\n"));
    f.put(
        &format!("{dir}{NEW}"),
        &format!(
            "---\ntitle: Power costs\n{date}---\nPower went up, so each kiln firing now costs NZ$55 a load: that is the price from here on.\n"
        ),
    );
    f.put("bread.md", "The sourdough starter is fed every morning.\n");
}

fn query(text: &str) -> Query<'_> {
    Query {
        text,
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: true,
        today: TODAY,
    }
}

fn search(f: &Fixture, q: &Query<'_>) -> Found {
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.search(q, None).unwrap()
}

fn ask(f: &Fixture, text: &str) -> Found {
    search(f, &query(text))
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

fn at(found: &Found, path: &str) -> usize {
    paths(found)
        .iter()
        .position(|p| *p == path)
        .unwrap_or_else(|| panic!("no {path} in {:?}", paths(found)))
}

fn marks(found: &Found) -> Vec<(&str, &str)> {
    found
        .hits
        .iter()
        .filter_map(|h| Some((h.path.as_str(), h.older_than.as_deref()?)))
        .collect()
}

/// The judged order with no rule applied: the older note above the newer.
#[test]
fn the_older_note_is_judged_first() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let found = ask(&f, "what was the kiln firing price in November");
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
}

#[test]
fn a_newer_note_on_the_subject_is_shown_first() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let found = ask(&f, NOW);
    assert!(at(&found, NEW) < at(&found, OLD), "{:?}", paths(&found));
    assert_eq!(hit(&found, OLD).older_than.as_deref(), Some(NEW));
    assert_eq!(hit(&found, NEW).older_than, None);
}

#[test]
fn a_question_naming_a_past_time_keeps_the_judged_order() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let found = ask(&f, "what was the kiln firing price in November");
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

#[test]
fn notes_said_on_one_day_keep_their_order() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-20"));
    let found = ask(&f, NOW);
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

/// The undated note is judged first and the dated one is newer than nothing it can be compared
/// with: neither moves, and the undated one is not marked.
#[test]
fn an_undated_hit_is_never_moved_or_marked() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let old = f.read(OLD).replace("date: 2026-11-20\n", "");
    f.put(OLD, &old);
    let found = ask(&f, NOW);
    assert_eq!(hit(&found, OLD).said, None);
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

#[test]
fn a_newer_hit_already_on_top_marks_nothing() {
    let f = Fixture::new();
    f.put(
        OLD,
        "---\ntitle: Power costs\ndate: 2026-11-20\n---\nPower went up, so each kiln firing now costs NZ$40 a load: that is the price from here on.\n",
    );
    f.put(
        NEW,
        "---\ntitle: Kiln firing price\ndate: 2026-11-27\n---\nThe kiln firing price is NZ$55 a load.\n",
    );
    let found = ask(&f, NOW);
    assert!(at(&found, NEW) < at(&found, OLD), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

#[test]
fn a_declared_mark_wins_over_older_than() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let id = "01a20000-0000-7000-8000-000000000001";
    let old = f
        .read(OLD)
        .replacen("---\n", &format!("---\nid: {id}\n"), 1);
    f.put(OLD, &old);
    f.put(
        "fix.md",
        &format!("---\ndate: 2026-11-21\ncorrects: {id}\n---\nA load costs NZ$45, not NZ$40.\n"),
    );
    let found = ask(&f, NOW);
    let older = hit(&found, OLD);
    assert_eq!(older.overtaken_by.as_deref(), Some("fix.md"));
    assert_eq!(older.older_than, None);
    assert!(
        at(&found, "fix.md") < at(&found, OLD),
        "{:?}",
        paths(&found)
    );
}

/// A post in room `room` posted on `day`, saying `text`.
fn post(f: &Fixture, room: &str, day: &str, text: &str) -> String {
    let path = format!("rooms/{room}/{}T100000Z-kiln.md", day.replace('-', ""));
    f.put(
        &path,
        &format!(
            "---\nroom: {room}\nauthor: a\nposted: {day}T10:00:00Z\ntitle: kiln\n---\n{text}\n"
        ),
    );
    path
}

#[test]
fn a_newer_post_never_buries_a_note() {
    let f = Fixture::new();
    f.put(
        OLD,
        "---\ntitle: Kiln firing price\ndate: 2026-11-20\n---\nThe kiln firing price is NZ$40 a load.\n",
    );
    let new = post(
        &f,
        "a",
        "2026-11-27",
        "Power went up, so each kiln firing now costs NZ$55 a load: that is the price from here on.",
    );
    let found = ask(&f, NOW);
    assert!(at(&found, OLD) < at(&found, &new), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

#[test]
fn a_newer_post_goes_above_an_older_post() {
    let f = Fixture::new();
    let old = post(
        &f,
        "a",
        "2026-11-20",
        "The kiln firing price is NZ$40 a load.",
    );
    let new = post(
        &f,
        "b",
        "2026-11-27",
        "Power went up, so each kiln firing now costs NZ$55 a load: that is the price from here on.",
    );
    let found = ask(&f, NOW);
    assert!(at(&found, &new) < at(&found, &old), "{:?}", paths(&found));
    assert_eq!(hit(&found, &old).older_than.as_deref(), Some(new.as_str()));
}

#[test]
fn an_unjudged_search_is_left_alone() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let found = search(
        &f,
        &Query {
            rerank: false,
            ..query(NOW)
        },
    );
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

/// `n` notes holding `words`, so none of those words is rare.
fn fillers(f: &Fixture, dir: &str, n: usize, words: &str) {
    for i in 0..n {
        f.put(
            &format!("{dir}filler-{i}.md"),
            &format!("Filler {i}: {words}.\n"),
        );
    }
}

#[test]
fn a_common_word_forms_no_group() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    fillers(&f, "", 6, "kiln firing price");
    let found = ask(&f, NOW);
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(marks(&found), []);
}

#[test]
fn a_word_in_a_title_holds_the_note() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    f.put(
        NEW,
        "---\ntitle: Kiln firing price\ndate: 2026-11-27\n---\nPower went up, so each firing now costs NZ$55 a load: that is the price from here on.\n",
    );
    fillers(&f, "", 6, "firing price");
    let found = ask(&f, NOW);
    assert!(at(&found, NEW) < at(&found, OLD), "{:?}", paths(&found));
    assert_eq!(hit(&found, OLD).older_than.as_deref(), Some(NEW));
}

#[test]
fn a_possessive_names_its_subject() {
    let f = Fixture::new();
    f.put(
        OLD,
        "---\ntitle: Acme's firing price\ndate: 2026-11-20\n---\nAcme's firing price is NZ$40 a load.\n",
    );
    f.put(
        NEW,
        "---\ntitle: Power costs\ndate: 2026-11-27\n---\nPower went up, so a firing at Acme now costs NZ$55 a load: that is the price from here on.\n",
    );
    fillers(&f, "", 6, "firing price");
    let found = ask(&f, "what is Acme's firing price");
    assert!(at(&found, NEW) < at(&found, OLD), "{:?}", paths(&found));
    assert_eq!(hit(&found, OLD).older_than.as_deref(), Some(NEW));
}

/// A word eight notes of 509 hold is rare enough in the whole vault, and common in a shared
/// folder of eight.
#[test]
fn the_count_is_over_the_searched_view() {
    let f = Fixture::new();
    pair(&f, "shared/", Some("2026-11-27"));
    fillers(&f, "shared/", 6, "kiln firing price");
    fillers(&f, "other/", 500, "sourdough");
    let mut idx = f.index();
    f.pass(&mut idx);
    let (old, new) = (format!("shared/{OLD}"), format!("shared/{NEW}"));
    let mine = idx.search(&query(NOW), None).unwrap();
    assert_eq!(hit(&mine, &old).older_than.as_deref(), Some(new.as_str()));
    f.share(Some("shared"));
    let shared = idx
        .search(
            &Query {
                scope: Scope::SharedOnly,
                ..query(NOW)
            },
            None,
        )
        .unwrap();
    assert!(
        at(&shared, &old) < at(&shared, &new),
        "{:?}",
        paths(&shared)
    );
    assert_eq!(marks(&shared), []);
}

/// A newer note holding the question's rarest word but not its next is about something else:
/// it does not jump the notes on the subject.
#[test]
fn a_newer_note_sharing_only_the_rarest_word_is_left_in_place() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    f.put(
        "price-list.md",
        "---\ntitle: Kiln price list\ndate: 2026-11-28\n---\nThe kiln price for each load is NZ$40, listed on the shed door with the glaze prices.\n",
    );
    fillers(&f, "firing-", 3, "firing schedule");
    fillers(&f, "price-", 6, "price");
    let found = ask(&f, NOW);
    at(&found, "price-list.md");
    assert_eq!(hit(&found, OLD).older_than.as_deref(), Some(NEW));
    assert_eq!(hit(&found, "price-list.md").older_than, None);
}

fn unjudged(f: &Fixture, text: &str) -> Found {
    unjudged_in(f, text, Scope::Mine)
}

fn unjudged_in(f: &Fixture, text: &str, scope: Scope) -> Found {
    search(
        f,
        &Query {
            rerank: false,
            scope,
            ..query(text)
        },
    )
}

fn record(f: &Fixture, path: &str) -> Uuid {
    f.record_of(path).unwrap().parse().unwrap()
}

/// Indexes the vault and has brain propose `newer` replaces `older`.
fn proposed(f: &Fixture, newer: &str, older: &str) -> Store {
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut s = Store::open(f.data.path()).unwrap();
    s.write_proposals(&[(record(f, newer), record(f, older))], &[], 0, now())
        .unwrap();
    s
}

#[test]
fn a_proposed_pair_marks_older_than_never_overtaken_by() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    assert!(at(&unjudged(&f, NOW), OLD) < at(&unjudged(&f, NOW), NEW));
    proposed(&f, NEW, OLD);
    let found = unjudged(&f, NOW);
    assert_eq!(at(&found, NEW) + 1, at(&found, OLD), "{:?}", paths(&found));
    let older = hit(&found, OLD);
    assert_eq!(older.older_than.as_deref(), Some(NEW));
    assert_eq!(older.overtaken_by, None);
    assert_eq!(hit(&found, NEW).older_than, None);
}

#[test]
fn a_proposed_newer_note_not_found_is_added_above() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    f.put(
        NEW,
        "---\ntitle: Power costs\ndate: 2026-11-27\n---\nPower went up: each load is NZ$55 now.\n",
    );
    assert!(!paths(&unjudged(&f, NOW)).contains(&NEW));
    proposed(&f, NEW, OLD);
    let found = unjudged(&f, NOW);
    assert_eq!(at(&found, NEW) + 1, at(&found, OLD), "{:?}", paths(&found));
    assert!(hit(&found, NEW).added);
    assert_eq!(hit(&found, OLD).older_than.as_deref(), Some(NEW));
}

#[test]
fn a_proposal_waits_on_a_question_about_the_past() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    proposed(&f, NEW, OLD);
    for text in [
        "what was the kiln firing price in November",
        "latest change to the kiln firing price",
    ] {
        let found = unjudged(&f, text);
        assert_eq!(hit(&found, OLD).older_than, None, "{text}");
    }
    let found = unjudged(&f, "what was the kiln firing price in November");
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
}

#[test]
fn a_proposal_accepted_shows_overtaken_by_only() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let mut s = proposed(&f, NEW, OLD);
    s.link(&record(&f, NEW), Link::Supersedes, &record(&f, OLD), now())
        .unwrap();
    let found = unjudged(&f, NOW);
    let older = hit(&found, OLD);
    assert_eq!(older.overtaken_by.as_deref(), Some(NEW));
    assert_eq!(older.older_than, None);
    assert!(at(&found, NEW) < at(&found, OLD), "{:?}", paths(&found));
}

/// #120's subject rule marks the pair until the person says one does not replace the other,
/// either way round.
#[test]
fn a_refused_pair_is_not_marked_by_the_subject_rule() {
    for (newer, older) in [(NEW, OLD), (OLD, NEW)] {
        let f = Fixture::new();
        pair(&f, "", Some("2026-11-27"));
        assert_eq!(hit(&ask(&f, NOW), OLD).older_than.as_deref(), Some(NEW));
        let mut s = Store::open(f.data.path()).unwrap();
        s.refuse(&record(&f, newer), &record(&f, older), now())
            .unwrap();
        let found = ask(&f, NOW);
        assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
        assert_eq!(marks(&found), [], "refused {newer} over {older}");
    }
}

#[test]
fn a_proposal_to_a_private_note_is_not_shown_shared() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    f.put(
        &format!("shared/{OLD}"),
        "---\ntitle: Kiln firing price\ndate: 2026-11-20\n---\nThe kiln firing price is NZ$40 a load.\n",
    );
    let old = format!("shared/{OLD}");
    proposed(&f, NEW, &old);
    f.share(Some("shared"));
    let found = unjudged_in(&f, NOW, Scope::SharedOnly);
    assert_eq!(hit(&found, &old).older_than, None);
    assert!(!paths(&found).contains(&NEW), "{:?}", paths(&found));
}

/// Each proposal is placed in turn, the one just placed looked at next, so a chain of them
/// reads newest first whatever order the rows come in.
#[test]
fn a_chain_of_proposals_orders_newest_first() {
    let f = Fixture::new();
    let note = |path: &str, date: &str, body: &str| {
        f.put(path, &format!("---\ntitle: Kiln\ndate: {date}\n---\n{body}\n"));
    };
    note(
        "c.md",
        "2026-11-20",
        "The kiln firing price is NZ$40 a load, the kiln firing price for every firing.",
    );
    note("a.md", "2026-11-27", "The kiln firing price is NZ$60 a load.");
    note("b.md", "2026-11-24", "Kiln loads are NZ$50 each.");
    let mut s = proposed(&f, "a.md", "b.md");
    s.write_proposals(&[(record(&f, "b.md"), record(&f, "c.md"))], &[], 0, now())
        .unwrap();
    for _ in 0..8 {
        let found = unjudged(&f, NOW);
        let order: Vec<&str> = paths(&found)
            .into_iter()
            .filter(|p| ["a.md", "b.md", "c.md"].contains(p))
            .collect();
        assert_eq!(order, ["a.md", "b.md", "c.md"]);
        assert_eq!(marks(&found), [("b.md", "a.md"), ("c.md", "b.md")]);
    }
}

#[test]
fn a_proposed_newer_already_above_stays_above() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    // The judged order has OLD above NEW, so a proposal of OLD over NEW finds its newer above.
    proposed(&f, OLD, NEW);
    let found = unjudged(&f, NOW);
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
    assert_eq!(hit(&found, NEW).older_than.as_deref(), Some(OLD));
}

#[test]
fn a_proposal_below_the_limit_adds_nothing() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    f.put(
        NEW,
        "---\ntitle: Power costs\ndate: 2026-11-27\n---\nPower went up: each load is NZ$55 now.\n",
    );
    f.put(
        "first.md",
        "The kiln firing price, the kiln firing price, the kiln firing price: what it is.\n",
    );
    proposed(&f, NEW, OLD);
    let found = search(
        &f,
        &Query {
            rerank: false,
            limit: 1,
            ..query(NOW)
        },
    );
    assert!(!paths(&found).contains(&NEW), "{:?}", paths(&found));
}

#[test]
fn a_refused_pair_drops_its_proposal_either_way() {
    let f = Fixture::new();
    pair(&f, "", Some("2026-11-27"));
    let mut s = proposed(&f, NEW, OLD);
    s.refuse(&record(&f, OLD), &record(&f, NEW), now()).unwrap();
    let found = unjudged(&f, NOW);
    assert_eq!(hit(&found, OLD).older_than, None);
    assert!(at(&found, OLD) < at(&found, NEW), "{:?}", paths(&found));
}
