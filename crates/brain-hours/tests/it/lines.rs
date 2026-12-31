use std::fs;

use brain_hours::{
    AppType, Client, Decision, Directory, DirectoryClient, Hours, Line, Lines, Project, Rule,
    Segment, Sign, SignKind, Signals, Switch, Typed, classify, client_line, lines, record,
};
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use tempfile::TempDir;

const MIN: i64 = 60_000;

fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

fn at(local: &str) -> Timestamp {
    let zoned: Zoned = format!("{local}[Pacific/Auckland]").parse().unwrap();
    zoned.timestamp()
}

fn ms(local: &str) -> i64 {
    at(local).as_millisecond()
}

/// The lines of one post at 10:30 on 7 December 2026, as the time each quotes and its text.
fn of(body: &str) -> Vec<(String, String)> {
    let posts = [(at("2026-12-07T10:30"), "lane-kiln", body)];
    let time = |l: &Line| {
        let local = Timestamp::from_millisecond(l.at_ms).unwrap().to_zoned(tz());
        local.strftime("%d %H:%M").to_string()
    };
    let found = lines(&posts, "ana", &tz());
    found.iter().map(|l| (time(l), l.text.clone())).collect()
}

fn one(time: &str, text: &str) -> Vec<(String, String)> {
    vec![(time.into(), text.into())]
}

#[test]
fn line_parse_shapes() {
    let plain = "Ana 09:14 wants the Acme invoice out today";
    assert_eq!(of(plain), one("07 09:14", plain));
    assert_eq!(
        of("From the manager, Ana 09:14: ship Bolt first. Then the rest."),
        one("07 09:14", "From the manager, Ana 09:14: ship Bolt first.")
    );
    assert_eq!(
        of("Ana 09:14, at the office: go\nNot this line."),
        one("07 09:14", "Ana 09:14, at the office: go")
    );
    assert_eq!(
        of("Before; Ana's 09:14 ask is explicit; the rest waits"),
        one("07 09:14", "Ana's 09:14 ask is explicit")
    );
    assert_eq!(
        of("Ana’s 09:14 ask stands"),
        one("07 09:14", "Ana’s 09:14 ask stands")
    );
    let via = "Ana 09:14 (via the office): every review hangs on v1.2 of acme.example.test";
    assert_eq!(of(via), one("07 09:14", via));
    assert_eq!(
        of("Old news. Acme goes first (manager, on Ana 09:14). Later things."),
        one("07 09:14", "Acme goes first (manager, on Ana 09:14).")
    );
    assert_eq!(
        of("Ana 09:14: Acme first. Ana 09:20: then Bolt."),
        vec![
            ("07 09:14".to_string(), "Ana 09:14: Acme first.".to_string()),
            ("07 09:20".to_string(), "Ana 09:20: then Bolt.".to_string()),
        ]
    );
    assert_eq!(of("ana 9:05: fine"), one("07 09:05", "ana 9:05: fine"));
    assert_eq!(of("ANA 09:14"), one("07 09:14", "ANA 09:14"));
    // One minute quoted twice in a post is one line.
    assert_eq!(
        of("Ana 09:14: Acme. And again, Ana 09:14: yes."),
        one("07 09:14", "Ana 09:14: Acme. And again, Ana 09:14: yes.")
    );
    for none in [
        "Standup moved to 09:14.",
        "Ben 09:14: do it",
        "Diana 09:14: a name inside another",
        "Ana09:14",
        "Ana 09:145",
        "Ana 09:14am",
        "Ana 29:14",
        "Ana 09:60",
        "Ana 0914",
        "Ana 109:14",
        "Ana 009:14",
        "Ana +9:14",
        "Ana 09:+5",
        "Ana\n09:14",
        "Ana said at 09:14",
    ] {
        assert_eq!(of(none), [], "{none}");
    }
    assert_eq!(
        lines(&[(at("2026-12-07T10:30"), "r", "Ana  09:14")], "", &tz()),
        []
    );
    // The same minute quoted by two posts is a line each.
    let posted = at("2026-12-07T10:30");
    let relayed = [
        (posted, "r1", "Ana 09:14: go"),
        (posted, "r2", "Ana 09:14: go"),
    ];
    let rooms: Vec<String> = lines(&relayed, "ana", &tz())
        .into_iter()
        .map(|l| l.room)
        .collect();
    assert_eq!(rooms, ["r1", "r2"]);
}

/// A post is anyone's to write and may be megabytes: what a pass holds of it grows with the
/// post, not with the post times its quotes.
#[test]
fn a_long_post_costs_what_it_weighs() {
    // One sentence quoting its minute twice is held once.
    let twice = "Ana 09:14 said Acme, and Ana 09:14 said it again";
    assert_eq!(of(twice), one("07 09:14", twice));
    // A run with no sentence end, longer than any sentence a person is quoted in, quotes nobody.
    assert_eq!(of(&"Ana 09:14 ".repeat(300)), vec![]);
    let long = format!("{} Then, briefly: Ana 09:20 picks Bolt.", "x".repeat(3000));
    assert_eq!(of(&long), vec![]);
    // The sentence after it is read as ever.
    let after = format!("{}\nAna 09:20 picks Bolt.", "Ana 09:14 ".repeat(300));
    assert_eq!(of(&after), one("07 09:20", "Ana 09:20 picks Bolt."));
    // A post at the size limit, all quotes, each of another minute, in sentences a line long.
    let minutes = (0..1440).cycle().take(40_000);
    let full: String = minutes
        .map(|m| {
            format!(
                "Ana {:02}:{:02} and Ana {:02}:{:02} of {m}\n",
                m / 60,
                m % 60,
                m / 60,
                m % 60
            )
        })
        .collect();
    let held: usize = of(&full).iter().map(|(_, text)| text.len()).sum();
    assert!(
        held <= 2 * full.len(),
        "{held} bytes held of {}",
        full.len()
    );
    // A megabyte on one line, all quotes, is read once: looking back from each quote for where
    // its sentence starts takes minutes over it.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(of(&"Ana 09:14 ".repeat(100_000))).unwrap());
    let read = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(read.expect("a megabyte read in 20 s"), vec![]);
    // Sentences over the cap before a long run of space: each is let go at the cap, and the
    // space is not walked again for each.
    let over = format!("Ana 09:14 {};", "x".repeat(1100)).repeat(1800);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tx.send(of(&format!("{over}{}", " ".repeat(2_000_000))))
            .unwrap()
    });
    let read = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(
        read.expect("over-long sentences before space read in 20 s"),
        vec![]
    );
}

/// A sentence of 1,000 bytes quotes its minute however it ends; one byte more quotes nobody.
#[test]
fn a_sentence_at_the_cap_is_read_whatever_ends_it() {
    for (bytes, held) in [(1000, 1), (1001, 0)] {
        let words = |n: usize| format!("Ana 09:14 {}", "x".repeat(n - 10));
        for body in [
            format!("{}\nmore", words(bytes)),
            format!("{};more", words(bytes)),
            format!("{}. more", words(bytes - 1)),
            words(bytes),
            format!("Hi. {}\nmore", words(bytes)),
            format!("  {}\nmore", words(bytes)),
            format!("{}\r\nmore", words(bytes)),
            format!("{} \nmore", words(bytes)),
            format!("{}\t\r\nmore", words(bytes)),
            format!("{} ;more", words(bytes)),
            format!("{} ", words(bytes)),
            format!("{}   ;more", words(bytes)),
        ] {
            assert_eq!(of(&body).len(), held, "{bytes} bytes: {:?}", &body[990..]);
        }
    }
}

#[test]
fn line_minute_is_local_on_the_post_day() {
    let quoted = |posted: &str, body: &str| {
        let found = lines(&[(at(posted), "r", body)], "ana", &tz());
        found[0].at_ms
    };
    let ten_past = "2026-12-07T00:10";
    assert_eq!(quoted(ten_past, "Ana 23:58: go"), ms("2026-12-06T23:58"));
    // A clock a little ahead of the one that posted is still today.
    assert_eq!(quoted(ten_past, "Ana 00:12: go"), ms("2026-12-07T00:12"));
    assert_eq!(quoted(ten_past, "Ana 00:15: go"), ms("2026-12-07T00:15"));
    assert_eq!(quoted(ten_past, "Ana 00:16: go"), ms("2026-12-06T00:16"));
    // 02:30 on the day the clocks went forward at 02:00 is taken an hour on.
    assert_eq!(
        quoted("2026-09-27T04:00", "Ana 02:30: go"),
        ms("2026-09-27T03:30")
    );
}

#[test]
fn a_client_line_is_a_whole_body() {
    assert_eq!(client_line("client: acme-1\n"), Some("acme-1"));
    assert_eq!(client_line("client: Bolt & Co"), Some("Bolt & Co"));
    assert_eq!(client_line("client: none"), Some("none"));
    for not in [
        "client:",
        "client: ",
        "Client: acme-1",
        "client:acme-1",
        "client: acme-1\nand more",
        "the client: acme-1",
    ] {
        assert_eq!(client_line(not), None, "{not}");
    }
}

fn line(minute: i64, room: &str, text: &str) -> Line {
    Line {
        at_ms: minute * MIN,
        room: room.into(),
        text: text.into(),
    }
}

fn texts(found: &(Vec<Line>, Vec<(String, String)>)) -> Vec<&str> {
    found.0.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn newest_minute_in_window_decides() {
    let all = Lines::new(
        vec![
            line(100, "r1", "older"),
            line(104, "r1", "newest"),
            line(104, "r2", "newest too"),
            line(107, "r1", "not yet said"),
        ],
        Vec::new(),
    );
    assert_eq!(texts(&all.at(106 * MIN)), ["newest", "newest too"]);
    assert_eq!(texts(&all.at(104 * MIN)), ["newest", "newest too"]);
    assert_eq!(texts(&all.at(104 * MIN - 1)), ["older"]);
}

#[test]
fn line_older_than_window_decides_nothing() {
    let all = Lines::new(vec![line(100, "r1", "said")], Vec::new());
    assert_eq!(texts(&all.at(110 * MIN)), ["said"]);
    assert!(texts(&all.at(110 * MIN + 1)).is_empty());
    assert!(texts(&all.at(99 * MIN)).is_empty());
}

#[test]
fn newest_client_line_before_the_minute_wins() {
    let clients = vec![
        ("r1".to_string(), 50 * MIN, "acme".to_string()),
        ("r1".to_string(), 100 * MIN + 59_998, "bolt".to_string()),
        ("r1".to_string(), 101 * MIN, "later".to_string()),
        (
            "r2".to_string(),
            100 * MIN + 59_999,
            "other-room".to_string(),
        ),
    ];
    let all = Lines::new(vec![line(100, "r1", "said")], clients.clone());
    assert_eq!(
        all.at(105 * MIN).1,
        [("r1".to_string(), "bolt".to_string())]
    );
    // One posted in the last millisecond of the minute is by then.
    let last = vec![("r1".to_string(), 100 * MIN + 59_999, "acme".to_string())];
    let all = Lines::new(vec![line(100, "r1", "said")], last);
    assert_eq!(
        all.at(105 * MIN).1,
        [("r1".to_string(), "acme".to_string())]
    );
    // A room with no client line by then names none.
    let all = Lines::new(vec![line(40, "r1", "said")], clients);
    assert!(all.at(45 * MIN).1.is_empty());
}

fn client(id: &str, name: &str) -> DirectoryClient {
    DirectoryClient {
        id: id.into(),
        name: name.into(),
        active: true,
        domains: Vec::new(),
        contacts: Vec::new(),
    }
}

/// Acme and Bolt & Co, and Bolt's project Kiln by its word.
fn directory() -> Directory {
    Directory {
        clients: vec![client("a", "Acme"), client("b", "Bolt & Co")],
        projects: vec![Project {
            id: "kiln".into(),
            client_id: "b".into(),
            name: "Kiln".into(),
            active: true,
            signs: vec![Sign {
                kind: SignKind::Word,
                value: "kiln".into(),
            }],
        }],
    }
}

fn terminal() -> Segment {
    Segment {
        uid: "s1".into(),
        bundle_id: "test.terminal".into(),
        title: "zsh".into(),
        url: String::new(),
        started_at_ms: 100 * MIN,
        ended_at_ms: 101 * MIN,
        private: false,
        app_type: AppType::Terminal,
    }
}

/// What a terminal is placed on with these lines and room clients.
fn decided(lines: &[Line], rooms: &[(&str, &str)]) -> Decision {
    let signals = Signals {
        lines: lines.to_vec(),
        room_clients: rooms
            .iter()
            .map(|(room, value)| (room.to_string(), value.to_string()))
            .collect(),
        typed: None,
    };
    classify(&terminal(), &directory(), &signals)
}

fn by_line(client: &str, project: Option<&str>) -> Decision {
    Decision {
        client_id: Some(client.into()),
        project_id: project.map(String::from),
        rule: Some(Rule::Line),
    }
}

#[test]
fn a_line_naming_one_client_decides() {
    let said = [line(100, "r1", "Ana 09:14: the Acme invoice goes out")];
    assert_eq!(decided(&said, &[]), by_line("a", None));
    let said = [line(100, "r1", "Ana 09:14: fire the kiln")];
    assert_eq!(decided(&said, &[]), by_line("b", Some("kiln")));
    // Its words come before its room's client.
    assert_eq!(decided(&said, &[("r1", "a")]), by_line("b", Some("kiln")));
    assert_eq!(decided(&[], &[("r1", "a")]), Decision::default());
}

#[test]
fn line_naming_two_clients_falls_to_room_client() {
    let said = [line(100, "r1", "Ana 09:14: Acme before Bolt & Co")];
    assert_eq!(decided(&said, &[("r1", "b")]), by_line("b", None));
    assert_eq!(decided(&said, &[]), Decision::default());
}

#[test]
fn room_client_line_decides() {
    let said = [line(100, "lane-kiln", "Ana 09:14: yes, ship it")];
    assert_eq!(decided(&said, &[("lane-kiln", "a")]), by_line("a", None));
    assert_eq!(decided(&said, &[("another", "a")]), Decision::default());
}

#[test]
fn client_none_clears() {
    let said = [line(100, "r1", "Ana 09:14: yes, ship it")];
    assert_eq!(decided(&said, &[("r1", "none")]), Decision::default());
    // Even with a client of that name.
    let mut dir = directory();
    dir.clients.push(client("n", "None"));
    let signals = Signals {
        lines: said.to_vec(),
        room_clients: vec![("r1".into(), "none".into())],
        typed: None,
    };
    assert_eq!(classify(&terminal(), &dir, &signals), Decision::default());
}

#[test]
fn unknown_client_id_leaves_it_unplaced() {
    let said = [line(100, "r1", "Ana 09:14: yes, ship it")];
    assert_eq!(decided(&said, &[("r1", "zeta-9")]), Decision::default());
    // Nor does a client no longer worked for, by its id or its name.
    let mut dir = directory();
    dir.clients[0].active = false;
    for value in ["a", "Acme"] {
        let signals = Signals {
            lines: said.to_vec(),
            room_clients: vec![("r1".into(), value.into())],
            typed: None,
        };
        assert_eq!(classify(&terminal(), &dir, &signals), Decision::default());
    }
}

#[test]
fn client_line_by_name_folded() {
    let said = [line(100, "r1", "Ana 09:14: yes, ship it")];
    for value in ["Bolt & Co", "bolt and co", "BOLT &  CO."] {
        assert_eq!(
            decided(&said, &[("r1", value)]),
            by_line("b", None),
            "{value}"
        );
    }
    // An id is taken as written, before any name.
    let mut dir = directory();
    dir.clients.push(client("depot", "Bolt Yard"));
    dir.clients.push(client("z", "Depot"));
    let signals = Signals {
        lines: said.to_vec(),
        room_clients: vec![("r1".into(), "depot".into())],
        typed: None,
    };
    assert_eq!(
        classify(&terminal(), &dir, &signals),
        by_line("depot", None)
    );
}

#[test]
fn a_client_line_reads_a_sign_and_its_letters_as_one() {
    let said = [line(100, "r1", "Ana 09:14: yes, ship it")];
    for (name, value) in [
        ("(株)山田商事", "㈱山田商事"),
        ("㈱山田商事", "(株)山田商事"),
        ("Kiwi", "Kiwi™"),
        ("Kiwi™", "Kiwi"),
    ] {
        let mut dir = directory();
        dir.clients.push(client("y", name));
        let signals = Signals {
            lines: said.to_vec(),
            room_clients: vec![("r1".into(), value.into())],
            typed: None,
        };
        assert_eq!(
            classify(&terminal(), &dir, &signals),
            by_line("y", None),
            "{name} {value}"
        );
    }
}

#[test]
fn a_client_line_is_not_a_name_of_punctuation_alone() {
    let said = [line(100, "r1", "Ana 09:14: yes, ship it")];
    let mut dir = directory();
    dir.clients.push(client("p", "!!!"));
    let signals = Signals {
        lines: said.to_vec(),
        room_clients: vec![("r1".into(), "Somewhere else".into())],
        typed: None,
    };
    assert_eq!(classify(&terminal(), &dir, &signals), Decision::default());
}

#[test]
fn a_name_typed_beside_a_sign_is_found_in_a_line() {
    let signals = Signals {
        lines: vec![line(100, "r1", "Ana 09:14: Acme™ says ship it")],
        room_clients: Vec::new(),
        typed: None,
    };
    assert_eq!(
        classify(&terminal(), &directory(), &signals),
        by_line("a", None)
    );
}

#[test]
fn relayed_line_in_two_rooms_decides_only_if_they_agree() {
    let relayed = [
        line(100, "r1", "Ana 09:14: yes, ship it"),
        line(100, "r2", "Relayed, Ana 09:14: yes, ship it"),
    ];
    let both = [("r1", "a"), ("r2", "a")];
    assert_eq!(decided(&relayed, &both), by_line("a", None));
    let split = [("r1", "a"), ("r2", "b")];
    assert_eq!(decided(&relayed, &split), Decision::default());
    // A room that names no client says nothing either way.
    assert_eq!(decided(&relayed, &[("r1", "a")]), by_line("a", None));
}

#[test]
fn line_rule_skips_browser_segments() {
    let signals = Signals {
        lines: vec![line(100, "r1", "Ana 09:14: the Acme invoice")],
        room_clients: Vec::new(),
        typed: None,
    };
    for app in [AppType::Browser, AppType::Other] {
        let window = Segment {
            app_type: app,
            ..terminal()
        };
        assert_eq!(
            classify(&window, &directory(), &signals),
            Decision::default()
        );
    }
    let editor = Segment {
        app_type: AppType::Editor,
        ..terminal()
    };
    assert_eq!(
        classify(&editor, &directory(), &signals),
        by_line("a", None)
    );
}

#[test]
fn a_line_decides_before_the_repository() {
    let dir = TempDir::new().unwrap();
    let mut directory = directory();
    directory.projects[0].signs.push(Sign {
        kind: SignKind::Repo,
        value: dir.path().to_string_lossy().into_owned(),
    });
    let mut signals = Signals {
        lines: vec![line(100, "r1", "Ana 09:14: the Acme invoice")],
        room_clients: Vec::new(),
        typed: Some(Typed {
            cwd: Some(dir.path().to_string_lossy().into_owned()),
            branch: None,
        }),
    };
    assert_eq!(
        classify(&terminal(), &directory, &signals),
        by_line("a", None)
    );
    signals.lines.clear();
    let got = classify(&terminal(), &directory, &signals);
    assert_eq!(got.rule, Some(Rule::Repository));
}

#[test]
fn line_text_never_reaches_brain_db() {
    let dir = crate::data();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.set_switch(Switch::On).unwrap();
    h.client_add(&Client {
        id: "a".into(),
        name: "Acme".into(),
        active: true,
    })
    .unwrap();
    let canary = "plover-quartz-seven";
    let signals = |_: i64| {
        Ok(Signals {
            lines: vec![line(
                100,
                "room-plover",
                &format!("Ana 09:14: Acme, {canary}"),
            )],
            room_clients: vec![("room-plover".into(), "a".into())],
            typed: None,
        })
    };
    let got = record(&terminal(), "seg", &h.directory().unwrap(), &h, 1, signals).unwrap();
    assert_eq!(got.placed, 1);
    drop(h);
    for entry in fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        let bytes = fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for needle in [canary, "room-plover", "Ana 09:14"] {
            assert!(!text.contains(needle), "{needle} in {}", path.display());
        }
    }
}
