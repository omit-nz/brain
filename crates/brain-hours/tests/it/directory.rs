use brain_hours::{Client, Hours, Loosen, LoosenKind, SignKind, Switch};
use tempfile::TempDir;

fn hours() -> (TempDir, Hours) {
    let dir = TempDir::new().unwrap();
    let h = Hours::open(dir.path()).unwrap();
    (dir, h)
}

fn client(id: &str, name: &str, no_ai: bool) -> Client {
    Client {
        id: id.into(),
        name: name.into(),
        active: true,
        no_ai,
    }
}

#[test]
fn directory_round_trip() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", false)).unwrap();
    h.client_add(&client("c2", "Bolt & Co", true)).unwrap();
    h.domain_add("c1", "acme.example.test").unwrap();
    h.contact_add("c2", "ana@bolt.example.test").unwrap();
    h.project_add("p1", "c1", "Acme app").unwrap();
    h.sign_add("p1", SignKind::Repo, "git.example.test/acme/app")
        .unwrap();
    h.sign_add("p1", SignKind::Branch, "acme-").unwrap();

    let dir = h.directory().unwrap();
    assert_eq!(dir.clients.len(), 2);
    let acme = dir.client("c1").unwrap();
    assert_eq!(acme.name, "Acme");
    assert_eq!(acme.domains, vec!["acme.example.test"]);
    assert!(dir.client("c2").unwrap().no_ai);
    assert_eq!(
        dir.client("c2").unwrap().contacts,
        vec!["ana@bolt.example.test"]
    );
    assert_eq!(dir.projects.len(), 1);
    let p = &dir.projects[0];
    assert_eq!((p.id.as_str(), p.client_id.as_str()), ("p1", "c1"));
    let mut signs: Vec<_> = p.signs.iter().map(|s| (s.kind, s.value.as_str())).collect();
    signs.sort();
    assert_eq!(
        signs,
        vec![
            (SignKind::Repo, "git.example.test/acme/app"),
            (SignKind::Branch, "acme-"),
        ]
    );
}

#[test]
fn a_sign_on_an_unknown_project_is_refused() {
    let (_d, h) = hours();
    assert!(h.sign_add("nope", SignKind::Word, "acme").is_err());
    assert!(h.domain_add("nope", "acme.example.test").is_err());
}

/// A blank sign or domain would match whatever a segment leaves blank, so the store keeps none.
#[test]
fn a_blank_sign_or_domain_is_refused() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", false)).unwrap();
    h.project_add("p1", "c1", "Acme app").unwrap();
    let before = h.directory().unwrap();
    for kind in SignKind::ALL {
        assert!(h.sign_add("p1", kind, " ").is_err(), "{kind:?}");
    }
    assert!(h.domain_add("c1", " ").is_err());
    assert_eq!(h.directory().unwrap(), before);
}

#[test]
fn add_never_loosens() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", true)).unwrap();
    h.client_add(&client("c1", "Acme Ltd", false)).unwrap();
    let dir = h.directory().unwrap();
    let c = dir.client("c1").unwrap();
    assert!(c.no_ai, "an add over a marked client kept the mark");
    // The name is what the person knows the mark by, and their window asks about it: it stays
    // too.
    assert_eq!(c.name, "Acme");
    h.client_mark("c1", false, 1).unwrap();
    let asked = h.loosen_waiting().unwrap().unwrap();
    assert_eq!(asked.name, "Acme");
    h.loosen_answer(asked.id, true).unwrap();
    h.client_add(&client("c1", "Acme Ltd", false)).unwrap();
    let dir = h.directory().unwrap();
    assert_eq!(dir.client("c1").unwrap().name, "Acme Ltd");
}

#[test]
fn tightening_needs_no_window() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", false)).unwrap();
    assert_eq!(h.client_mark("c1", true, 1).unwrap(), Loosen::Done);
    assert!(h.directory().unwrap().client("c1").unwrap().no_ai);
    h.client_add(&client("c2", "Bolt", false)).unwrap();
    assert_eq!(h.client_remove("c2", 1).unwrap(), Loosen::Done);
    assert!(h.directory().unwrap().client("c2").is_none());
    assert!(h.loosen_waiting().unwrap().is_none());
}

#[test]
fn loosening_waits_for_an_answer() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", true)).unwrap();
    assert_eq!(h.client_mark("c1", false, 5).unwrap(), Loosen::Asked);
    // Asking again while the first waits adds nothing.
    assert_eq!(h.client_mark("c1", false, 6).unwrap(), Loosen::Asked);
    assert!(h.directory().unwrap().client("c1").unwrap().no_ai);
    let req = h.loosen_waiting().unwrap().unwrap();
    assert_eq!(
        (req.client_id.as_str(), req.name.as_str(), req.kind),
        ("c1", "Acme", LoosenKind::Unmark)
    );

    h.loosen_answer(req.id, false).unwrap();
    assert!(h.directory().unwrap().client("c1").unwrap().no_ai);
    assert!(h.loosen_waiting().unwrap().is_none());

    assert_eq!(h.client_remove("c1", 7).unwrap(), Loosen::Asked);
    let req = h.loosen_waiting().unwrap().unwrap();
    assert_eq!(req.kind, LoosenKind::Remove);
    h.loosen_answer(req.id, true).unwrap();
    assert!(h.directory().unwrap().client("c1").is_none());

    h.client_add(&client("c2", "Bolt", true)).unwrap();
    h.client_mark("c2", false, 8).unwrap();
    let req = h.loosen_waiting().unwrap().unwrap();
    h.loosen_answer(req.id, true).unwrap();
    assert!(!h.directory().unwrap().client("c2").unwrap().no_ai);
}

/// A client removed while its removal's window is open: the yes finds nothing left to do.
#[test]
fn a_yes_after_its_client_went_is_no_error() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", true)).unwrap();
    h.client_mark("c1", false, 5).unwrap();
    h.client_remove("c1", 6).unwrap();
    let unmark = h.loosen_waiting().unwrap().unwrap();
    h.loosen_answer(unmark.id, true).unwrap();
    let remove = h.loosen_waiting().unwrap().unwrap();
    assert_eq!(remove.kind, LoosenKind::Remove);
    assert_eq!(h.client_remove("c1", 7).unwrap(), Loosen::Done);
    h.loosen_answer(remove.id, true).unwrap();
    assert!(h.directory().unwrap().client("c1").is_none());
}

#[test]
fn a_yes_to_a_client_marked_again_since_unmarks_only_what_was_asked() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme", true)).unwrap();
    h.client_mark("c1", false, 5).unwrap();
    let req = h.loosen_waiting().unwrap().unwrap();
    h.client_remove("c1", 6).unwrap();
    h.loosen_answer(req.id, true).unwrap();
    // The removal is still its own question.
    assert!(h.directory().unwrap().client("c1").is_some());
    assert_eq!(
        h.loosen_waiting().unwrap().unwrap().kind,
        LoosenKind::Remove
    );
}

#[test]
fn hours_db_is_owner_only() {
    let (d, _h) = hours();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.path().join("hours.db"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "hours.db is {mode:o}");
    }
    #[cfg(not(unix))]
    assert!(d.path().join("hours.db").is_file());
}

#[test]
fn the_switch_starts_unasked_and_keeps_its_answer() {
    let (d, h) = hours();
    assert_eq!(h.switch().unwrap(), Switch::Unasked);
    assert!(!h.is_on().unwrap());
    h.set_switch(Switch::Off).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::Off);
    h.set_switch(Switch::On).unwrap();
    drop(h);
    let h = Hours::open(d.path()).unwrap();
    assert!(h.is_on().unwrap());
    h.set_switch(Switch::Unasked).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::Unasked);
}

#[test]
fn a_failed_transaction_keeps_nothing() {
    let (_d, h) = hours();
    let failed: anyhow::Result<()> = h.transaction(|| {
        h.client_add(&client("c1", "Acme", false))?;
        h.set_setting("mark", Some("1"))?;
        anyhow::bail!("stopped half way")
    });
    assert!(failed.is_err());
    assert!(h.directory().unwrap().clients.is_empty());
    assert_eq!(h.setting("mark").unwrap(), None);

    let kept = h.transaction(|| {
        h.client_add(&client("c1", "Acme", false))?;
        h.set_setting("mark", Some("1"))?;
        Ok(7)
    });
    assert_eq!(kept.unwrap(), 7);
    assert_eq!(h.directory().unwrap().clients.len(), 1);
    assert_eq!(h.setting("mark").unwrap().as_deref(), Some("1"));
}

/// What places hours is counted as it changes, so hours already placed can be read again; what
/// places nothing (a contact, a mark, the same thing said twice) is not.
#[test]
fn a_directory_change_is_counted_and_nothing_else_is() {
    let (_d, h) = hours();
    let version = || h.setting("directory_version").unwrap();
    assert_eq!(version().as_deref(), Some("0"));
    let quiet = Client {
        active: false,
        ..client("c1", "Acme Ltd", false)
    };
    type Write<'a> = Box<dyn Fn() + 'a>;
    let writes: Vec<(&str, bool, Write)> = vec![
        (
            "a client",
            true,
            Box::new(|| h.client_add(&client("c1", "Acme", false)).unwrap()),
        ),
        (
            "the same client",
            false,
            Box::new(|| h.client_add(&client("c1", "Acme", false)).unwrap()),
        ),
        (
            "its name",
            true,
            Box::new(|| h.client_add(&client("c1", "Acme Ltd", false)).unwrap()),
        ),
        (
            "no longer active",
            true,
            Box::new(|| h.client_add(&quiet).unwrap()),
        ),
        (
            "a mark",
            false,
            Box::new(|| assert_eq!(h.client_mark("c1", true, 1).unwrap(), Loosen::Done)),
        ),
        (
            "a contact",
            false,
            Box::new(|| h.contact_add("c1", "ana@acme.example.test").unwrap()),
        ),
        (
            "a domain",
            true,
            Box::new(|| h.domain_add("c1", "acme.example.test").unwrap()),
        ),
        (
            "the same domain",
            false,
            Box::new(|| h.domain_add("c1", "acme.example.test").unwrap()),
        ),
        (
            "a project",
            true,
            Box::new(|| h.project_add("p1", "c1", "App").unwrap()),
        ),
        (
            "the same project",
            false,
            Box::new(|| h.project_add("p1", "c1", "App").unwrap()),
        ),
        (
            "its name",
            true,
            Box::new(|| h.project_add("p1", "c1", "The app").unwrap()),
        ),
        (
            "a sign",
            true,
            Box::new(|| h.sign_add("p1", SignKind::Word, "kiln").unwrap()),
        ),
        (
            "the same sign",
            false,
            Box::new(|| h.sign_add("p1", SignKind::Word, "kiln").unwrap()),
        ),
        (
            "a removal asked for",
            false,
            Box::new(|| assert_eq!(h.client_remove("c1", 2).unwrap(), Loosen::Asked)),
        ),
        (
            "a no",
            false,
            Box::new(|| {
                let req = h.loosen_waiting().unwrap().unwrap();
                h.loosen_answer(req.id, false).unwrap();
            }),
        ),
        (
            "a yes",
            true,
            Box::new(|| {
                h.client_remove("c1", 3).unwrap();
                let req = h.loosen_waiting().unwrap().unwrap();
                h.loosen_answer(req.id, true).unwrap();
            }),
        ),
        (
            "another client",
            true,
            Box::new(|| h.client_add(&client("c2", "Borealis", false)).unwrap()),
        ),
        (
            "its project's client",
            true,
            Box::new(|| {
                h.client_add(&client("c3", "Corvid", false)).unwrap();
                h.project_add("p2", "c2", "Kiln").unwrap();
                let before = version();
                h.project_add("p2", "c3", "Kiln").unwrap();
                assert_ne!(version(), before, "a project moved to another client");
            }),
        ),
        (
            "a removal",
            true,
            Box::new(|| assert_eq!(h.client_remove("c2", 4).unwrap(), Loosen::Done)),
        ),
    ];
    for (what, counted, write) in writes {
        let before = version();
        write();
        assert_eq!(version() != before, counted, "{what}");
    }
}
