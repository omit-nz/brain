use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::people::{Name, Scope, Source, Verdict, may_record, note_decline};
use brain_index::store::{MIGRATIONS, Store};
use jiff::Timestamp;
use rusqlite::Connection;

const NOON: &str = "2026-11-02T12:00:00Z";
const LATER: &str = "2026-11-03T12:00:00Z";

struct Fixture {
    data: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        let data = tempfile::tempdir().unwrap();
        drop(
            db::open(
                &data.path().join(files::BRAIN),
                MIGRATIONS,
                Durability::Full,
            )
            .unwrap(),
        );
        std::fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
        Fixture { data }
    }

    fn data(&self) -> &Path {
        self.data.path()
    }

    fn store(&self) -> Store {
        Store::open_current(self.data(), Duration::from_secs(5)).unwrap()
    }

    fn sql(&self) -> Connection {
        Connection::open(self.data().join(files::BRAIN)).unwrap()
    }

    fn ask(&self, name: &str, scope: Scope) -> Verdict {
        may_record(&self.store(), &[named(name)], scope)
    }

    fn decline(&self, name: &str, source: Source, evidence: &str, at: &str) {
        note_decline(
            &self.store(),
            &[named(name)],
            Scope::Record,
            source,
            evidence,
            time(at),
        )
        .unwrap();
    }

    fn person(&self, id: &str, name: &str, kind: &str) {
        let c = self.sql();
        c.execute(
            "INSERT INTO people VALUES (?1, ?2, ?3, 'user', ?4)",
            [id, name, kind, NOON],
        )
        .unwrap();
        let folded = named(name).folded().to_owned();
        c.execute(
            "INSERT INTO person_names VALUES (?1, ?2, ?3, ?4, 'user')",
            [&format!("{id}:{folded}"), id, name, &folded],
        )
        .unwrap();
    }

    /// Plants a fact, as a later release or the window would write it.
    fn fact(&self, id: &str, person: &str, scope: &str, source: &str, state: &str, at: &str) {
        self.sql()
            .execute(
                "INSERT INTO person_facts(id, person, scope, source, state, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                [id, person, scope, source, state, at],
            )
            .unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        self.sql()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn times(&self) -> Vec<String> {
        self.sql()
            .prepare("SELECT at FROM person_facts ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

fn named(name: &str) -> Name {
    Name::new(name).unwrap()
}

fn time(at: &str) -> Timestamp {
    at.parse().unwrap()
}

#[test]
fn a_name_folds_case_marks_and_spaces() {
    let folded = named("  Zo\u{eb}   EXAMPLE ");
    assert_eq!(folded.folded(), "zoeexample");
    assert_eq!(named("Zoe\u{308} Example").folded(), "zoeexample");
    assert_eq!(named("STRASSE").folded(), named("Stra\u{df}e").folded());
}

#[test]
fn a_blank_name_is_no_name() {
    assert!(Name::new(" \t ").is_none());
    assert!(Name::new("\u{301}").is_none());
    assert!(Name::new("\u{200b}\u{feff}\u{ad}").is_none());
    assert!(Name::new("\u{3164}\u{2bc}").is_none());
    // A name of symbols only has nothing to match on, so the recorder gets no answer.
    assert!(Name::new("\u{1f642}").is_none());
}

#[test]
fn invisible_marks_do_not_hide_a_name() {
    let plain = named("Ana Example").folded().to_owned();
    for hidden in [
        "\u{200b}",
        "\u{200e}",
        "\u{ad}",
        "\u{feff}",
        "\u{2060}",
        "\u{202e}",
        "\u{61c}",
        "\u{180e}",
        "\u{e0020}",
    ] {
        let pasted = format!("Ana{hidden} Exam{hidden}ple");
        assert_eq!(named(&pasted).folded(), plain, "{hidden:?}");
    }
}

#[test]
fn spellings_a_guest_types_for_one_name_fold_together() {
    for (declared, typed) in [
        ("S\u{f8}ren Example", "Soren Example"),
        ("\u{141}ukasz Example", "Lukasz Example"),
        ("\u{110}or\u{111}e Example", "Dorde Example"),
        ("\u{c6}sa Example", "Aesa Example"),
        ("O\u{2019}Brien Example", "O'Brien Example"),
        ("Jean-Luc Example", "Jean Luc Example"),
        ("Jean\u{2010}Luc Example", "Jean-Luc Example"),
        ("Example, Ana", "Example Ana"),
        ("Ka\u{2bb}ana Example", "Ka'ana Example"),
        ("Ka\u{2bc}ana Example", "Kaana Example"),
        ("Ana\u{3164}Example", "Ana Example"),
        ("Ana\u{115f}Example", "Ana Example"),
        ("Ana\u{ffa0}Example", "Ana Example"),
        ("\u{391}\u{3c3} \u{392}", "\u{391}\u{3c3}\u{392}"),
        ("\u{391}\u{3c2} \u{392}", "\u{391}\u{3c3}\u{392}"),
    ] {
        assert_eq!(named(declared).folded(), named(typed).folded(), "{typed}");
    }
}

#[test]
fn a_decline_holds_against_another_spelling_of_the_name() {
    let f = Fixture::new();
    f.decline("S\u{f8}ren Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("Soren  EXAMPLE", Scope::Record), Verdict::Declined);
}

#[test]
fn every_spelling_of_a_sharp_s_folds_together() {
    let folded = named("STRASSE").folded().to_owned();
    for spelling in ["Stra\u{df}e", "STRA\u{1e9e}E", "stra\u{df}e"] {
        assert_eq!(named(spelling).folded(), folded, "{spelling}");
    }
}

#[test]
fn scopes_and_sources_are_read_from_their_words_only() {
    assert_eq!("record".parse::<Scope>(), Ok(Scope::Record));
    assert_eq!("ai".parse::<Scope>(), Ok(Scope::Ai));
    assert!("Record".parse::<Scope>().is_err());
    for word in ["meet", "whatsapp", "call", "mail", "crm", "told"] {
        assert!(word.parse::<Source>().is_ok(), "{word}");
    }
    assert!("signed".parse::<Source>().is_err());
}

#[test]
fn a_declined_name_is_denied() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("ana  EXAMPLE", Scope::Record), Verdict::Declined);
}

#[test]
fn nobody_known_is_allowed() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("Ben Example", Scope::Record), Verdict::Allow);
    assert_eq!(may_record(&f.store(), &[], Scope::Record), Verdict::Allow);
}

#[test]
fn every_person_of_a_name_is_checked() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.person("b", "Ana Example", "person");
    f.fact("1", "b", "record", "meet", "declined", NOON);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
    // And every name asked about.
    let both = [named("Ben Example"), named("Ana Example")];
    assert_eq!(
        may_record(&f.store(), &both, Scope::Record),
        Verdict::Declined
    );
}

#[test]
fn a_yes_for_one_ana_never_lifts_anothers_no() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.person("b", "Ana Example", "person");
    f.fact("1", "a", "record", "meet", "declined", NOON);
    f.fact("2", "b", "record", "told", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn any_sources_latest_decline_denies() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "record", "meet", "declined", NOON);
    f.fact("2", "a", "record", "crm", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_sources_later_yes_retracts_only_its_own_no() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "record", "crm", "declined", NOON);
    f.fact("2", "a", "record", "crm", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
}

#[test]
fn a_newer_told_grant_lifts_older_declines() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "record", "meet", "declined", NOON);
    f.fact("2", "a", "record", "told", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
    f.fact(
        "3",
        "a",
        "record",
        "call",
        "declined",
        "2026-11-04T12:00:00Z",
    );
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_decline_beats_a_grant_at_the_same_instant() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    // The grants carry the higher ids, so only the state can decide.
    f.fact("1", "a", "record", "meet", "declined", NOON);
    f.fact("2", "a", "record", "told", "granted", NOON);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
    f.person("b", "Ben Example", "person");
    f.fact("3", "b", "record", "meet", "declined", NOON);
    f.fact("4", "b", "record", "meet", "granted", NOON);
    assert_eq!(f.ask("Ben Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_grant_from_an_unknown_source_counts_for_nothing() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "record", "signed", "declined", NOON);
    f.fact("2", "a", "record", "signed", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_decline_with_an_unknown_scope_denies() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "voice", "meet", "declined", NOON);
    f.fact("2", "a", "record", "told", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
    assert_eq!(f.ask("Ana Example", Scope::Ai), Verdict::Declined);
}

#[test]
fn a_yes_in_an_unknown_scope_denies_nothing() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "voice", "told", "granted", NOON);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
}

#[test]
fn a_record_decline_does_not_deny_ai() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("Ana Example", Scope::Ai), Verdict::Allow);
}

#[test]
fn an_ai_decline_denies_ai_and_not_the_record_and_is_its_own_fact() {
    let f = Fixture::new();
    let said = |scope| {
        note_decline(
            &f.store(),
            &[named("Ana Example")],
            scope,
            Source::Meet,
            "room",
            time(NOON),
        )
        .unwrap()
    };
    said(Scope::Ai);
    assert_eq!(f.ask("Ana Example", Scope::Ai), Verdict::Declined);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
    // The same words about the record are a different no, not a repeat.
    said(Scope::Record);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn self_is_never_denied() {
    let f = Fixture::new();
    f.person("me", "Sam Example", "self");
    f.fact("1", "me", "record", "meet", "declined", NOON);
    assert_eq!(f.ask("Sam Example", Scope::Record), Verdict::Allow);
}

#[test]
fn a_decline_in_the_users_own_name_is_a_new_person() {
    let f = Fixture::new();
    f.person("me", "Sam Example", "self");
    f.decline("Sam Example", Source::Meet, "room", NOON);
    assert_eq!(f.count("people"), 2);
    assert_eq!(f.ask("Sam Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_decline_marks_every_person_of_the_name() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.person("b", "Ana Example", "person");
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.count("people"), 2);
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn an_unreadable_row_is_no_answer() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    let store = f.store();
    f.sql().execute_batch("DROP TABLE person_facts").unwrap();
    assert_eq!(
        may_record(&store, &[named("Ana Example")], Scope::Record),
        Verdict::Unreadable
    );
}

#[test]
fn an_unreadable_row_after_a_no_is_still_no_answer() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.person("b", "Ben Example", "person");
    f.fact("1", "a", "record", "meet", "declined", NOON);
    // A row of a kind SQLite lets in and this release cannot read.
    f.sql()
        .execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at)
             VALUES ('2', 'b', X'00', 'meet', 'declined', ?1)",
            [NOON],
        )
        .unwrap();
    let both = [named("Ana Example"), named("Ben Example")];
    assert_eq!(
        may_record(&f.store(), &both, Scope::Record),
        Verdict::Unreadable
    );
}

#[test]
fn may_record_writes_nothing() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    let path = f.data().join(files::BRAIN);
    let before = std::fs::read(&path).unwrap();
    f.ask("Ana Example", Scope::Record);
    f.ask("Ben Example", Scope::Record);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_repeat_decline_is_a_noop() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    f.decline("Ana Example", Source::Meet, "room", LATER);
    assert_eq!(f.count("person_facts"), 1);
    f.decline("Ana Example", Source::Meet, "another room", LATER);
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn rooms_alternating_write_one_no_each() {
    let f = Fixture::new();
    for at in [NOON, LATER, "2026-11-04T12:00:00Z"] {
        f.decline("Ana Example", Source::Meet, "room-a", at);
        f.decline("Ana Example", Source::Meet, "room-b", at);
    }
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn a_fact_dated_ahead_does_not_make_a_repeat_new() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact(
        "zz",
        "a",
        "record",
        "told",
        "declined",
        "2999-01-01T00:00:00Z",
    );
    for at in [NOON, LATER, "2026-11-04T12:00:00Z"] {
        f.decline("Ana Example", Source::Meet, "room", at);
    }
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn a_decline_after_a_lifting_grant_lands() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    let person: String = f
        .sql()
        .query_row("SELECT id FROM people", [], |r| r.get(0))
        .unwrap();
    f.fact("lift", &person, "record", "told", "granted", LATER);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
    // The same guest in the same room says no again.
    f.decline("Ana Example", Source::Meet, "room", "2026-11-04T12:00:00Z");
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_decline_after_the_same_sources_retraction_lands() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Crm, "list", NOON);
    let person: String = f
        .sql()
        .query_row("SELECT id FROM people", [], |r| r.get(0))
        .unwrap();
    // The source takes its no back, naming the same list.
    f.sql()
        .execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at, evidence_key)
             VALUES ('back', ?1, 'record', 'crm', 'granted', ?2, 'list')",
            [&person, LATER],
        )
        .unwrap();
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Allow);
    f.decline("Ana Example", Source::Crm, "list", "2026-11-04T12:00:00Z");
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn another_sources_decline_with_the_same_words_is_its_own() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.sql()
        .execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at, evidence_key)
             VALUES ('1', 'a', 'record', 'told', 'declined', ?1, 'room')",
            [NOON],
        )
        .unwrap();
    f.decline("Ana Example", Source::Meet, "room", LATER);
    assert_eq!(f.count("person_facts"), 2);
}

#[test]
fn a_decline_is_never_dated_before_what_is_held() {
    let f = Fixture::new();
    f.person("a", "Ana Example", "person");
    f.fact("1", "a", "record", "told", "granted", LATER);
    // A clock behind the one that wrote the grant.
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.times(), [LATER, LATER]);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
}

#[test]
fn a_time_is_kept_to_the_second() {
    let f = Fixture::new();
    f.decline(
        "Ana Example",
        Source::Meet,
        "room",
        "2026-11-02T12:00:00.75Z",
    );
    assert_eq!(f.times(), [NOON]);
}

#[test]
fn a_decline_waits_out_another_writer() {
    let f = Fixture::new();
    let other = f.sql();
    other
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO meta(key, value) VALUES ('held', '1');")
        .unwrap();
    std::thread::scope(|s| {
        let writer = s.spawn(|| f.decline("Ana Example", Source::Meet, "room", NOON));
        std::thread::sleep(Duration::from_millis(200));
        other.execute_batch("COMMIT").unwrap();
        writer.join().unwrap();
    });
    assert_eq!(f.count("person_facts"), 1);
}

#[test]
fn a_list_of_names_is_all_written_or_none() {
    let f = Fixture::new();
    let names = [named("Ana Example"), named("Lee Example")];
    let held = f.sql();
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let busy = Store::open_current(f.data(), Duration::from_millis(50)).unwrap();
    let said = |store: &Store| {
        note_decline(
            store,
            &names,
            Scope::Record,
            Source::Meet,
            "room",
            time(NOON),
        )
    };
    assert!(said(&busy).is_err());
    held.execute_batch("ROLLBACK").unwrap();
    assert_eq!(f.count("people"), 0);
    said(&f.store()).unwrap();
    assert_eq!((f.count("people"), f.count("person_facts")), (2, 2));
}

#[test]
fn two_writers_lose_no_decline_and_make_one_person() {
    let f = Fixture::new();
    std::thread::scope(|s| {
        for room in ["one", "two"] {
            let f = &f;
            s.spawn(move || {
                for n in 0..20 {
                    f.decline("Ana Example", Source::Meet, &format!("{room}{n}"), NOON);
                }
            });
        }
    });
    assert_eq!(f.count("people"), 1);
    assert_eq!(f.count("person_facts"), 40);
}

#[test]
fn a_guest_who_types_another_name_is_not_blocked() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("Ana Example", Scope::Record), Verdict::Declined);
    assert_eq!(f.ask("Anna Example", Scope::Record), Verdict::Allow);
    assert_eq!(f.ask("A Example", Scope::Record), Verdict::Allow);
}

#[test]
fn word_order_is_not_folded() {
    let f = Fixture::new();
    f.decline("Ana Example", Source::Meet, "room", NOON);
    assert_eq!(f.ask("Example Ana", Scope::Record), Verdict::Allow);
}
