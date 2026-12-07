use brain_hours::{Client, Hours, SignKind, Switch};
use tempfile::TempDir;

fn hours() -> (TempDir, Hours) {
    let dir = TempDir::new().unwrap();
    let h = Hours::open(dir.path()).unwrap();
    (dir, h)
}

fn client(id: &str, name: &str) -> Client {
    Client {
        id: id.into(),
        name: name.into(),
        active: true,
    }
}

#[test]
fn directory_round_trip() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme")).unwrap();
    h.client_add(&client("c2", "Bolt & Co")).unwrap();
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
    h.client_add(&client("c1", "Acme")).unwrap();
    h.project_add("p1", "c1", "Acme app").unwrap();
    let before = h.directory().unwrap();
    for kind in SignKind::ALL {
        assert!(h.sign_add("p1", kind, " ").is_err(), "{kind:?}");
    }
    assert!(h.domain_add("c1", " ").is_err());
    assert_eq!(h.directory().unwrap(), before);
}

#[test]
fn a_client_is_renamed_by_adding_it_again_and_removed_at_once() {
    let (_d, h) = hours();
    h.client_add(&client("c1", "Acme")).unwrap();
    h.client_add(&client("c1", "Acme Ltd")).unwrap();
    assert_eq!(
        h.directory().unwrap().client("c1").unwrap().name,
        "Acme Ltd"
    );
    h.client_remove("c1").unwrap();
    assert!(h.directory().unwrap().clients.is_empty());
    assert_eq!(
        h.client_remove("c1").unwrap_err().to_string(),
        "no client c1"
    );
}

#[test]
fn hours_db_has_nowhere_to_keep_a_client_from_ai() {
    let (d, _h) = hours();
    let kept: Vec<String> = rusqlite::Connection::open(d.path().join("hours.db"))
        .unwrap()
        .prepare(
            "SELECT name FROM pragma_table_info('clients')
             UNION ALL SELECT name FROM sqlite_schema WHERE type = 'table'
             ORDER BY 1",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        kept,
        [
            "active",
            "client_contacts",
            "client_domains",
            "clients",
            "hour_spans",
            "id",
            "meta",
            "name",
            "project_signs",
            "projects",
            "settings",
            "weeks",
        ]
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
        h.client_add(&client("c1", "Acme"))?;
        h.set_setting("mark", Some("1"))?;
        anyhow::bail!("stopped half way")
    });
    assert!(failed.is_err());
    assert!(h.directory().unwrap().clients.is_empty());
    assert_eq!(h.setting("mark").unwrap(), None);

    let kept = h.transaction(|| {
        h.client_add(&client("c1", "Acme"))?;
        h.set_setting("mark", Some("1"))?;
        Ok(7)
    });
    assert_eq!(kept.unwrap(), 7);
    assert_eq!(h.directory().unwrap().clients.len(), 1);
    assert_eq!(h.setting("mark").unwrap().as_deref(), Some("1"));
}

/// What places hours is counted as it changes, so hours already placed can be read again; what
/// places nothing (a contact, the same thing said twice) is not.
#[test]
fn a_directory_change_is_counted_and_nothing_else_is() {
    let (_d, h) = hours();
    let version = || h.setting("directory_version").unwrap();
    assert_eq!(version().as_deref(), Some("0"));
    let quiet = Client {
        active: false,
        ..client("c1", "Acme Ltd")
    };
    type Write<'a> = Box<dyn Fn() + 'a>;
    let writes: Vec<(&str, bool, Write)> = vec![
        (
            "a client",
            true,
            Box::new(|| h.client_add(&client("c1", "Acme")).unwrap()),
        ),
        (
            "the same client",
            false,
            Box::new(|| h.client_add(&client("c1", "Acme")).unwrap()),
        ),
        (
            "its name",
            true,
            Box::new(|| h.client_add(&client("c1", "Acme Ltd")).unwrap()),
        ),
        (
            "no longer active",
            true,
            Box::new(|| h.client_add(&quiet).unwrap()),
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
            "a removal with its domain and project",
            true,
            Box::new(|| h.client_remove("c1").unwrap()),
        ),
        (
            "another client",
            true,
            Box::new(|| h.client_add(&client("c2", "Borealis")).unwrap()),
        ),
        (
            "its project's client",
            true,
            Box::new(|| {
                h.client_add(&client("c3", "Corvid")).unwrap();
                h.project_add("p2", "c2", "Kiln").unwrap();
                let before = version();
                h.project_add("p2", "c3", "Kiln").unwrap();
                assert_ne!(version(), before, "a project moved to another client");
            }),
        ),
        (
            "a removal",
            true,
            Box::new(|| h.client_remove("c2").unwrap()),
        ),
    ];
    for (what, counted, write) in writes {
        let before = version();
        write();
        assert_eq!(version() != before, counted, "{what}");
    }
}
