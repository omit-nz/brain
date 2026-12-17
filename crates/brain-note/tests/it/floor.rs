use brain_note::floor::{
    Caller, Floor, Tier, caller_satisfies, floors_enabled_with, no_lower, parse, read, strictest,
};

fn caller(tier: Tier, provider: &str, person: Option<&str>) -> Caller {
    Caller {
        tier,
        provider: provider.into(),
        person: person.map(Into::into),
    }
}

fn floor(tier: &str) -> Floor {
    parse(&format!("min_tier = \"{tier}\"")).unwrap()
}

#[test]
fn truth_table() {
    let consumer = caller(Tier::Consumer, "google", None);
    let commercial = caller(Tier::Commercial, "anthropic", None);
    let owner = caller(Tier::Owner, "anthropic", None);
    let callers = [None, Some(&consumer), Some(&commercial), Some(&owner)];
    let open = Floor::open();
    // Every caller meets the open floor, an unknown one too.
    assert!(callers.iter().all(|c| caller_satisfies(&open, *c)));
    // rows: floor; columns: unknown, consumer, commercial, owner.
    let table = [
        ("consumer", [false, true, true, true]),
        ("commercial", [false, false, true, true]),
        ("owner", [false, false, false, true]),
    ];
    for (tier, want) in table {
        let got: Vec<bool> = callers
            .iter()
            .map(|c| caller_satisfies(&floor(tier), *c))
            .collect();
        assert_eq!(got, want, "floor {tier}");
    }
}

#[test]
fn providers_and_people_filter() {
    let f =
        parse("min_tier = \"consumer\"\nproviders = [\"anthropic\"]\npeople = [\"ana\"]").unwrap();
    assert!(caller_satisfies(
        &f,
        Some(&caller(Tier::Consumer, "anthropic", Some("ana")))
    ));
    assert!(!caller_satisfies(
        &f,
        Some(&caller(Tier::Consumer, "google", Some("ana")))
    ));
    assert!(!caller_satisfies(
        &f,
        Some(&caller(Tier::Consumer, "anthropic", Some("bo")))
    ));
    assert!(!caller_satisfies(
        &f,
        Some(&caller(Tier::Consumer, "anthropic", None))
    ));
    let none = parse("min_tier = \"consumer\"\nproviders = []").unwrap();
    assert!(!caller_satisfies(
        &none,
        Some(&caller(Tier::Owner, "anthropic", None))
    ));
}

#[test]
fn a_subfolder_can_tighten_and_never_loosen() {
    let commercial = caller(Tier::Commercial, "anthropic", None);
    let consumer = caller(Tier::Consumer, "anthropic", None);
    let loose_under_strict = strictest(&floor("commercial"), &floor("consumer"));
    assert!(!caller_satisfies(&loose_under_strict, Some(&consumer)));
    assert!(caller_satisfies(&loose_under_strict, Some(&commercial)));
    let tighter = strictest(&floor("consumer"), &floor("owner"));
    assert!(!caller_satisfies(&tighter, Some(&commercial)));
    // An open parent adds nothing; provider lists intersect.
    assert_eq!(
        strictest(&Floor::open(), &floor("consumer")).tier,
        Some(Tier::Consumer)
    );
    let a = parse("min_tier = \"consumer\"\nproviders = [\"x\", \"y\"]").unwrap();
    let b = parse("min_tier = \"consumer\"\nproviders = [\"y\", \"z\"]").unwrap();
    assert_eq!(strictest(&a, &b).providers, Some(vec!["y".to_string()]));
}

#[test]
fn every_bad_floor_file_reads_as_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let bad = [
        "min_tier = \"commercial\"\nsurprise = 1",
        "min_tier = \"gold\"",
        "this is not toml [",
        "providers = [\"a\"]",
    ];
    for text in bad {
        std::fs::write(dir.path().join(".brain-floor.toml"), text).unwrap();
        assert_eq!(read(dir.path()), Floor::owner_only(), "{text}");
    }
    std::fs::remove_file(dir.path().join(".brain-floor.toml")).unwrap();
    assert_eq!(read(dir.path()), Floor::open());
    #[cfg(unix)]
    {
        let real = dir.path().join("real.toml");
        std::fs::write(&real, "min_tier = \"consumer\"").unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join(".brain-floor.toml")).unwrap();
        assert_eq!(read(dir.path()), Floor::owner_only());
    }
}

#[test]
fn the_floors_gate_opens_only_in_a_debug_build_with_the_variable_set() {
    // A debug build turns on for BRAIN_FLOORS_ON=1 and for nothing else.
    assert!(floors_enabled_with(Some("1"), true));
    assert!(!floors_enabled_with(None, true));
    for other in ["", "0", "true", "yes", "1 "] {
        assert!(!floors_enabled_with(Some(other), true), "{other:?}");
    }
    // A release build ignores the variable whatever it holds.
    for value in [None, Some("1"), Some("0")] {
        assert!(!floors_enabled_with(value, false), "{value:?}");
    }
}

/// What is written where `dest` holds is read by no one who could not read what `post` holds.
#[test]
fn a_floor_is_no_lower_only_with_the_tier_and_both_lists_as_narrow() {
    let with = |tier: &str, providers: Option<&[&str]>, people: Option<&[&str]>| {
        let own = |l: &[&str]| l.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        Floor {
            providers: providers.map(own),
            people: people.map(own),
            ..floor(tier)
        }
    };
    let post = with("commercial", Some(&["anthropic", "google"]), Some(&["ana"]));
    let same = post.clone();
    assert!(no_lower(&same, &post));
    let narrower = with("owner", Some(&["google"]), Some(&["ana"]));
    assert!(no_lower(&narrower, &post));
    let lower_tier = with("consumer", Some(&["anthropic"]), Some(&["ana"]));
    assert!(!no_lower(&lower_tier, &post));
    let any_provider = with("commercial", None, Some(&["ana"]));
    assert!(!no_lower(&any_provider, &post));
    let one_more_provider = with("commercial", Some(&["anthropic", "openai"]), Some(&["ana"]));
    assert!(!no_lower(&one_more_provider, &post));
    let any_person = with("commercial", Some(&["anthropic"]), None);
    assert!(!no_lower(&any_person, &post));
    let another_person = with("commercial", Some(&["anthropic"]), Some(&["bo"]));
    assert!(!no_lower(&another_person, &post));
    // Nothing is lower than an open post, and an open destination is lower than any floor.
    assert!(no_lower(&Floor::open(), &Floor::open()));
    assert!(!no_lower(&Floor::open(), &floor("consumer")));
}
