use brain_note::floor::{Caller, Floor, Tier, caller_satisfies, parse, read, strictest};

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
fn a_floor_is_no_lower_when_every_caller_that_meets_it_meets_the_other() {
    use brain_note::floor::no_lower;
    let open = Floor::open();
    let consumer = floor("consumer");
    let commercial = floor("commercial");
    let anthropic = parse("min_tier = \"commercial\"\nproviders = [\"anthropic\"]").unwrap();
    let anthropic_google =
        parse("min_tier = \"commercial\"\nproviders = [\"anthropic\", \"google\"]").unwrap();
    let ana = parse("min_tier = \"commercial\"\npeople = [\"ana\"]").unwrap();
    // Anything is no lower than the open floor; the open floor is no lower than nothing else.
    assert!(no_lower(&open, &open));
    assert!(no_lower(&commercial, &open));
    assert!(!no_lower(&open, &consumer));
    // By tier.
    assert!(no_lower(&commercial, &consumer));
    assert!(!no_lower(&consumer, &commercial));
    assert!(no_lower(&commercial, &commercial));
    // A list narrows: fewer providers or people is stricter, none named is wider.
    assert!(no_lower(&anthropic, &commercial));
    assert!(!no_lower(&commercial, &anthropic));
    assert!(no_lower(&anthropic, &anthropic_google));
    assert!(!no_lower(&anthropic_google, &anthropic));
    assert!(no_lower(&ana, &commercial));
    assert!(!no_lower(&anthropic, &ana));
    // No one passes an empty list, which is the strictest there is.
    let nobody = parse("min_tier = \"commercial\"\nproviders = []").unwrap();
    assert!(no_lower(&nobody, &anthropic));
    assert!(!no_lower(&anthropic, &nobody));
}
