use std::cell::RefCell;
use std::fs;
use std::path::Path;

use brain_hours::{
    AppType, BLOCK_MS, Client, Decision, Directory, DirectoryClient, Hours, Project, Recorded,
    Rule, Segment, Sign, SignKind, Signals, Switch, Typed, classify, fold, record, remote_form,
    resolve,
};
use brain_platform::clock::{day_after, day_start};
use jiff::tz::TimeZone;
use tempfile::TempDir;

const MIN: i64 = 60_000;

fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

/// 04:00 on Monday 7 December 2026 in Auckland, a day start and a block start.
fn monday() -> i64 {
    day_start("2026-12-07T10:00:00+13:00".parse().unwrap(), &tz()).as_millisecond()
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

fn project(id: &str, client: &str, signs: &[(SignKind, &str)]) -> Project {
    Project {
        id: id.into(),
        client_id: client.into(),
        name: id.into(),
        active: true,
        signs: signs
            .iter()
            .map(|(kind, value)| Sign {
                kind: *kind,
                value: (*value).into(),
            })
            .collect(),
    }
}

/// Acme and Bolt & Co, with nothing but their names.
fn two() -> Directory {
    Directory {
        clients: vec![client("a", "Acme"), client("b", "Bolt & Co")],
        projects: Vec::new(),
    }
}

fn seg(app_type: AppType, title: &str, url: &str, from_min: i64, to_min: i64) -> Segment {
    Segment {
        uid: "s1".into(),
        bundle_id: "test.app".into(),
        title: title.into(),
        url: url.into(),
        started_at_ms: monday() + from_min * MIN,
        ended_at_ms: monday() + to_min * MIN,
        private: false,
        app_type,
    }
}

fn typed_in(folder: &Path, branch: Option<&str>) -> Signals {
    Signals {
        typed: Some(Typed {
            cwd: Some(folder.to_string_lossy().into_owned()),
            branch: branch.map(String::from),
        }),
        ..Signals::default()
    }
}

fn placed(client: &str, project: Option<&str>, rule: Rule) -> Decision {
    Decision {
        client_id: Some(client.into()),
        project_id: project.map(String::from),
        rule: Some(rule),
    }
}

/// A folder that is a repository whose origin is `remote`.
fn repo(at: &Path, remote: &str) {
    fs::create_dir_all(at.join(".git")).unwrap();
    let config = format!(
        "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://other.example.test/x/y\n\
         [remote \"origin\"]\n\turl = {remote}\n\tfetch = +refs/heads/*\n[branch \"main\"]\n"
    );
    fs::write(at.join(".git/config"), config).unwrap();
}

fn hours() -> (TempDir, Hours) {
    let dir = crate::data();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.set_switch(Switch::On).unwrap();
    for (id, name) in [("a", "Acme"), ("b", "Bolt & Co")] {
        h.client_add(&Client {
            id: id.into(),
            name: name.into(),
            active: true,
        })
        .unwrap();
    }
    (dir, h)
}

/// Minutes of the day starting at `day`: per client, then unassigned.
fn minutes(h: &Hours, day: i64) -> (u32, u32, u32) {
    let totals = h.day_totals(day).unwrap();
    let of = |id: &str| {
        let found = totals.clients.iter().find(|c| c.client_id == id);
        found.map_or(0, |c| c.minutes)
    };
    (of("a"), of("b"), totals.unassigned_minutes)
}

fn none(_: i64) -> anyhow::Result<Signals> {
    Ok(Signals::default())
}

#[test]
fn fold_keeps_word_breaks() {
    assert_eq!(fold("Bolt & Co"), " bolt and co ");
    assert_eq!(fold("  Müller-Łódź:  notes_v2 "), " muller lodz notes v2 ");
    assert_eq!(fold("ACME"), " acme ");
    assert_eq!(fold("..."), " ");
    // A sign that decomposes to letters is no letter of the word before it: a trade mark, a
    // service mark, a square Co.
    assert_eq!(fold("Bolt™ x"), " bolt x ");
    assert_eq!(fold("Bolt℠ x"), " bolt x ");
    assert_eq!(fold("Bolt\u{33C7} x"), " bolt x ");
}

#[test]
fn title_word_needs_exactly_one() {
    let mut dir = two();
    dir.projects = vec![project("kiln", "b", &[(SignKind::Word, "Kiln")])];
    let title = |t: &str| classify(&seg(AppType::Other, t, "", 0, 1), &dir, &Signals::default());
    assert_eq!(title("Invoice 12 - ACME"), placed("a", None, Rule::Title));
    assert_eq!(title("bolt and co: notes"), placed("b", None, Rule::Title));
    assert_eq!(title("Kiln plan"), placed("b", Some("kiln"), Rule::Title));
    // A client named twice over, by its name and its project's word, is still one client.
    assert_eq!(
        title("Kiln for Bolt & Co"),
        placed("b", Some("kiln"), Rule::Title)
    );
    assert_eq!(title("Acme and Kiln"), Decision::default());
    // A name inside another word names nobody.
    assert_eq!(title("acmecorp pricing"), Decision::default());
    assert_eq!(title("an untitled window"), Decision::default());
    // A name with no letter in it is in no title, where its fold is in every one.
    let dots = Directory {
        clients: vec![client("dots", "...")],
        projects: Vec::new(),
    };
    let window = seg(AppType::Other, "an untitled window", "", 0, 1);
    assert_eq!(
        classify(&window, &dots, &Signals::default()),
        Decision::default()
    );
}

#[test]
fn a_sign_in_a_name_is_found_in_a_title_that_types_it() {
    let dir = Directory {
        clients: vec![client("y", "(株)山田商事")],
        projects: Vec::new(),
    };
    let window = seg(AppType::Other, "㈱山田商事 - plan", "", 0, 1);
    assert_eq!(
        classify(&window, &dir, &Signals::default()),
        placed("y", None, Rule::Title)
    );
    // And a sign typed against a name is no part of it.
    let window = seg(AppType::Other, "Acme™ - plan", "", 0, 1);
    assert_eq!(
        classify(&window, &two(), &Signals::default()),
        placed("a", None, Rule::Title)
    );
    // A name kept with the sign is found where a title types its letters.
    let marked = Directory {
        clients: vec![client("k", "Kiwi™")],
        projects: Vec::new(),
    };
    let window = seg(AppType::Other, "KiwiTM - plan", "", 0, 1);
    assert_eq!(
        classify(&window, &marked, &Signals::default()),
        placed("k", None, Rule::Title)
    );
}

#[test]
fn an_app_sign_places_last_and_never_a_terminal_or_editor() {
    let mut dir = two();
    dir.projects = vec![project("chat", "b", &[(SignKind::App, "com.example.Chat")])];
    let of = |dir: &Directory, app_type, bundle: &str, title: &str| {
        let s = Segment {
            bundle_id: bundle.into(),
            ..seg(app_type, title, "", 0, 1)
        };
        classify(&s, dir, &Signals::default())
    };
    let chat = "com.example.Chat";
    let bolt = placed("b", Some("chat"), Rule::App);
    assert_eq!(of(&dir, AppType::Other, chat, "inbox"), bolt);
    assert_eq!(
        of(&dir, AppType::Browser, "COM.EXAMPLE.CHAT", "inbox"),
        bolt
    );
    // A title naming a client is the stronger sign.
    let acme = placed("a", None, Rule::Title);
    assert_eq!(of(&dir, AppType::Other, chat, "Acme thread"), acme);
    let other = of(&dir, AppType::Other, "com.example.Chatter", "inbox");
    assert_eq!(other, Decision::default());
    // The app never places terminal or editor time.
    for app_type in [AppType::Terminal, AppType::Editor] {
        assert_eq!(of(&dir, app_type, chat, "inbox"), Decision::default());
    }
    // A segment with no app is in no sign's app, a blank one included.
    let blank = Directory {
        projects: vec![project("blank", "a", &[(SignKind::App, "")])],
        ..two()
    };
    assert_eq!(of(&blank, AppType::Other, "", "inbox"), Decision::default());
    // A browser's address is the stronger sign.
    let mut web = two();
    web.projects = vec![
        project("chat", "b", &[(SignKind::App, chat)]),
        project("site", "a", &[(SignKind::Url, "acme.example.test")]),
    ];
    let page = Segment {
        bundle_id: chat.into(),
        ..seg(
            AppType::Browser,
            "inbox",
            "https://acme.example.test/x",
            0,
            1,
        )
    };
    let by_web = placed("a", Some("site"), Rule::Web);
    assert_eq!(classify(&page, &web, &Signals::default()), by_web);
    // Two clients signing one app decide nothing.
    let talk = project("talk", "a", &[(SignKind::App, "com.example.chat")]);
    dir.projects.push(talk);
    assert_eq!(of(&dir, AppType::Other, chat, "inbox"), Decision::default());
}

/// A page with no host is no site's, whatever a domain or url sign holds.
#[test]
fn a_page_with_no_host_is_no_sites() {
    let hostless = seg(AppType::Browser, "inbox", "https:///x", 0, 1);
    for domain in [".", ":443", "/", "./"] {
        let mut odd = two();
        odd.clients[0].domains = vec![domain.into()];
        let got = classify(&hostless, &odd, &Signals::default());
        assert_eq!(got, Decision::default(), "{domain}");
    }
    let mut slash = two();
    slash.projects = vec![project("slash", "b", &[(SignKind::Url, "/")])];
    let got = classify(&hostless, &slash, &Signals::default());
    assert_eq!(got, Decision::default());
}

#[test]
fn a_client_or_project_switched_off_places_nothing() {
    let mut dir = two();
    dir.clients[0].active = false;
    dir.projects = vec![project("kiln", "b", &[(SignKind::Word, "Kiln")])];
    dir.projects[0].active = false;
    let title = |t: &str| classify(&seg(AppType::Other, t, "", 0, 1), &dir, &Signals::default());
    assert_eq!(title("Acme"), Decision::default());
    assert_eq!(title("Kiln"), Decision::default());
    // A project still on, of a client switched off, and that client's site.
    let mut off = two();
    off.clients[0].active = false;
    off.clients[0].domains = vec!["example.test".into()];
    off.projects = vec![project("app", "a", &[(SignKind::Word, "Glaze")])];
    let page = seg(AppType::Browser, "Glaze", "https://example.test/", 0, 1);
    assert_eq!(
        classify(&page, &off, &Signals::default()),
        Decision::default()
    );
}

#[test]
fn nothing_is_recorded_while_hours_are_off() {
    let (_d, h) = hours();
    h.set_switch(Switch::Off).unwrap();
    let window = seg(AppType::Other, "Acme", "", 0, 4);
    let got = record(&window, "seg", &h.directory().unwrap(), &h, 1, none).unwrap();
    assert_eq!(got, Recorded::default());
}

#[test]
fn web_longest_match_wins() {
    let mut dir = two();
    dir.clients[0].domains = vec!["example.test".into()];
    dir.projects = vec![project(
        "kiln",
        "b",
        &[(SignKind::Url, "git.example.test/bolt")],
    )];
    let page = |url: &str| {
        classify(
            &seg(AppType::Browser, "a page", url, 0, 1),
            &dir,
            &Signals::default(),
        )
    };
    assert_eq!(
        page("https://example.test/pricing"),
        placed("a", None, Rule::Web)
    );
    assert_eq!(
        page("https://Docs.Example.test:443/x?y=1"),
        placed("a", None, Rule::Web)
    );
    assert_eq!(
        page("https://git.example.test/bolt/kiln/pull/3"),
        placed("b", Some("kiln"), Rule::Web)
    );
    // A browser reads a backslash in the path as a slash.
    for url in [
        r"https://git.example.test\bolt",
        r"https://git.example.test/bolt\kiln\pull",
    ] {
        assert_eq!(page(url), placed("b", Some("kiln"), Rule::Web), "{url}");
    }
    // So is one in a rule the person typed.
    let mut typed = dir.clone();
    typed.projects[0].signs[0].value = r"git.example.test\Bolt".into();
    let under = seg(
        AppType::Browser,
        "a page",
        "https://git.example.test/bolt/1",
        0,
        1,
    );
    assert_eq!(
        classify(&under, &typed, &Signals::default()),
        placed("b", Some("kiln"), Rule::Web)
    );
    // Under the same host, a path the sign does not cover goes to the domain's client.
    assert_eq!(
        page("https://git.example.test/boltcutters"),
        placed("a", None, Rule::Web)
    );
    assert_eq!(page("https://notexample.test/"), Decision::default());
    assert_eq!(page("file:///Users/x/example.test"), Decision::default());
    // The web rule comes before the title's words.
    let acme_page = seg(AppType::Browser, "Bolt & Co", "https://example.test/", 0, 1);
    assert_eq!(
        classify(&acme_page, &dir, &Signals::default()),
        placed("a", None, Rule::Web)
    );
}

#[test]
fn an_ipv6_page_is_its_whole_address_with_or_without_a_port() {
    let mut dir = two();
    dir.clients[0].domains = vec!["[::1]".into()];
    dir.projects = vec![project(
        "kiln",
        "b",
        &[(SignKind::Url, "[2001:db8::1]/bolt")],
    )];
    let page = |url: &str| {
        classify(
            &seg(AppType::Browser, "a page", url, 0, 1),
            &dir,
            &Signals::default(),
        )
    };
    assert_eq!(page("http://[::1]/x"), placed("a", None, Rule::Web));
    assert_eq!(page("http://[::1]:8080/x"), placed("a", None, Rule::Web));
    assert_eq!(
        page("http://[2001:db8::1]:8080/bolt/kiln"),
        placed("b", Some("kiln"), Rule::Web)
    );
    assert_eq!(
        page("http://[2001:db8::1]:8080/boltcutters"),
        Decision::default()
    );
    assert_eq!(page("http://[::2]/x"), Decision::default());
}

#[test]
fn an_ipv6_rule_is_its_address_however_it_is_written() {
    let mut dir = two();
    dir.clients[0].domains = vec!["::1".into()];
    dir.projects = vec![project(
        "kiln",
        "b",
        &[
            (SignKind::Url, "[2001:0DB8:0:0:0:0:0:1]:443/bolt"),
            (SignKind::Url, "2001:0db8::2./x"),
        ],
    )];
    let page = |url: &str| {
        classify(
            &seg(AppType::Browser, "a page", url, 0, 1),
            &dir,
            &Signals::default(),
        )
    };
    assert_eq!(page("http://[::1]/x"), placed("a", None, Rule::Web));
    assert_eq!(
        page("https://[2001:db8::1]/bolt/kiln"),
        placed("b", Some("kiln"), Rule::Web)
    );
    assert_eq!(
        page("http://[2001:db8::2]/x/y"),
        placed("b", Some("kiln"), Rule::Web)
    );
}

#[test]
fn two_clients_on_one_sign_place_nothing() {
    let mut dir = two();
    dir.clients[0].domains = vec!["example.test".into()];
    dir.clients[1].domains = vec!["example.test".into()];
    let page = seg(AppType::Browser, "a page", "https://example.test/", 0, 1);
    assert_eq!(
        classify(&page, &dir, &Signals::default()),
        Decision::default()
    );
}

#[test]
fn remote_normal_form() {
    for url in [
        "git@Git.Example.test:Acme/App.git",
        "https://git.example.test/acme/app",
        "https://ana@git.example.test:8443/acme/app.git/",
        "ssh://git@git.example.test:22/acme/app.git",
        "git.example.test/acme/app",
    ] {
        assert_eq!(remote_form(url), "git.example.test/acme/app", "{url}");
    }
}

#[test]
fn repo_resolution_shapes() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    // A folder with a .git folder, asked from inside it.
    let main = root.join("main");
    repo(&main, "git@git.example.test:acme/app.git");
    fs::create_dir_all(main.join("src/deep")).unwrap();
    let got = resolve(&main.join("src/deep")).unwrap();
    assert_eq!(got.top, main);
    assert_eq!(got.remote.as_deref(), Some("git.example.test/acme/app"));
    // A worktree is its main repository.
    let tree = root.join("trees/fix");
    let gitdir = main.join(".git/worktrees/fix");
    fs::create_dir_all(&tree).unwrap();
    fs::create_dir_all(&gitdir).unwrap();
    fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
    let got = resolve(&tree).unwrap();
    assert_eq!(got.top, main);
    assert_eq!(got.remote.as_deref(), Some("git.example.test/acme/app"));
    // A submodule is its own repository.
    let sub = main.join("vendor/lib");
    let modules = main.join(".git/modules/lib");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&modules).unwrap();
    fs::write(
        modules.join("config"),
        "[remote \"origin\"]\n\turl = https://git.example.test/other/lib.git\n",
    )
    .unwrap();
    fs::write(sub.join(".git"), "gitdir: ../../.git/modules/lib\n").unwrap();
    let got = resolve(&sub).unwrap();
    assert_eq!(got.top, sub);
    assert_eq!(got.remote.as_deref(), Some("git.example.test/other/lib"));
    // A repository with no origin has no remote.
    let bare = root.join("local");
    fs::create_dir_all(bare.join(".git")).unwrap();
    fs::write(bare.join(".git/config"), "[core]\n").unwrap();
    let got = resolve(&bare).unwrap();
    assert_eq!((got.top, got.remote), (bare.clone(), None));
    // An origin with no url takes none from the remote written after it.
    let config = "[remote \"origin\"]\n\tfetch = +refs/heads/*\n[remote \"fork\"]\n\turl = x/y\n";
    fs::write(bare.join(".git/config"), config).unwrap();
    assert_eq!(resolve(&bare).unwrap().remote, None);
    // No git, a .git file pointing nowhere, and a folder that is gone: none, and no error.
    let plain = root.join("plain");
    fs::create_dir_all(&plain).unwrap();
    let dangling = root.join("dangling");
    fs::create_dir_all(&dangling).unwrap();
    fs::write(dangling.join(".git"), "gitdir: /nowhere/at/all\n").unwrap();
    for folder in [plain, dangling, root.join("gone/long/ago")] {
        // The temporary folder itself sits in no repository.
        assert_eq!(resolve(&folder), None, "{}", folder.display());
    }
}

#[test]
fn repo_rule_takes_the_newest_typed_session() {
    let dir = TempDir::new().unwrap();
    let (acme, bolt) = (dir.path().join("acme"), dir.path().join("bolt"));
    repo(&acme, "git@git.example.test:acme/app.git");
    repo(&bolt, "https://git.example.test/bolt/kiln");
    let mut directory = two();
    directory.projects = vec![
        project(
            "app",
            "a",
            &[(SignKind::Repo, "https://git.example.test/acme/app.git")],
        ),
        project("kiln", "b", &[(SignKind::Repo, bolt.to_str().unwrap())]),
    ];
    let terminal = seg(AppType::Terminal, "zsh", "", 0, 1);
    let at = |signals: &Signals, seg: &Segment| classify(seg, &directory, signals);
    // By its remote, then by where it is kept, from a folder inside it.
    assert_eq!(
        at(&typed_in(&acme, None), &terminal),
        placed("a", Some("app"), Rule::Repository)
    );
    fs::create_dir_all(bolt.join("src")).unwrap();
    assert_eq!(
        at(&typed_in(&bolt.join("src"), None), &terminal),
        placed("b", Some("kiln"), Rule::Repository)
    );
    // A worktree since deleted is still under where its repository is kept.
    assert_eq!(
        at(
            &typed_in(&bolt.join(".claude/worktrees/gone"), None),
            &terminal
        ),
        placed("b", Some("kiln"), Rule::Repository)
    );
    // A folder beside it that only starts with the same letters is another folder.
    assert_eq!(
        at(&typed_in(&dir.path().join("bolt-two"), None), &terminal),
        Decision::default()
    );
    assert_eq!(
        at(
            &typed_in(&acme, None),
            &seg(AppType::Editor, "main.rs", "", 0, 1)
        ),
        placed("a", Some("app"), Rule::Repository)
    );
    // What was typed into a session says nothing of a browser or any other app in front.
    for app in [AppType::Browser, AppType::Other] {
        let other = seg(app, "a window", "", 0, 1);
        assert_eq!(at(&typed_in(&acme, None), &other), Decision::default());
    }
    assert_eq!(at(&Signals::default(), &terminal), Decision::default());
}

#[test]
fn branch_sign_decides_after_repo() {
    let dir = TempDir::new().unwrap();
    let (acme, tools) = (dir.path().join("acme"), dir.path().join("tools"));
    repo(&acme, "git@git.example.test:acme/app.git");
    repo(&tools, "git@git.example.test:me/tools.git");
    let mut directory = two();
    directory.projects = vec![
        project("app", "a", &[(SignKind::Repo, "git.example.test/acme/app")]),
        project("kiln", "b", &[(SignKind::Branch, "bolt/")]),
        project("glaze", "b", &[(SignKind::Branch, "bolt/glaze-")]),
    ];
    let terminal = seg(AppType::Terminal, "zsh", "", 0, 1);
    let at = |signals: &Signals| classify(&terminal, &directory, signals);
    assert_eq!(
        at(&typed_in(&tools, Some("bolt/kiln-door"))),
        placed("b", Some("kiln"), Rule::Branch)
    );
    assert_eq!(
        at(&typed_in(&tools, Some("bolt/glaze-two"))),
        placed("b", Some("glaze"), Rule::Branch)
    );
    assert_eq!(
        at(&typed_in(&acme, Some("bolt/kiln-door"))),
        placed("a", Some("app"), Rule::Repository)
    );
    assert_eq!(at(&typed_in(&tools, Some("main"))), Decision::default());
    // An empty sign is the start of every branch, and of none.
    let mut empty = two();
    empty.projects = vec![project("kiln", "b", &[(SignKind::Branch, "")])];
    assert_eq!(
        classify(&terminal, &empty, &typed_in(&tools, Some("main"))),
        Decision::default()
    );
    let browser = seg(AppType::Browser, "a page", "", 0, 1);
    assert_eq!(
        classify(&browser, &directory, &typed_in(&tools, Some("bolt/x"))),
        Decision::default()
    );
}

#[test]
fn private_is_not_counted() {
    let (_d, h) = hours();
    let mut private = seg(AppType::Other, "Acme", "", 0, 10);
    private.private = true;
    assert_eq!(
        classify(&private, &h.directory().unwrap(), &Signals::default()),
        Decision::default()
    );
    let got = record(&private, "seg", &h.directory().unwrap(), &h, 1, none).unwrap();
    assert_eq!(got, Recorded::default());
    let day = h.day_totals(monday()).unwrap();
    assert_eq!((day.active_minutes, day.clients.len()), (0, 0));
}

#[test]
fn undecided_is_unassigned() {
    let (_d, h) = hours();
    let window = seg(AppType::Other, "an untitled window", "", 0, 4);
    let got = record(&window, "seg", &h.directory().unwrap(), &h, 1, none).unwrap();
    assert_eq!(
        got,
        Recorded {
            pieces: 1,
            placed: 0
        }
    );
    assert_eq!(minutes(&h, monday()), (0, 0, 4));
}

#[test]
fn long_segment_takes_each_block_signal() {
    let dir = TempDir::new().unwrap();
    let (acme, bolt) = (dir.path().join("acme"), dir.path().join("bolt"));
    let (_d, h) = hours();
    h.project_add("app", "a", "App").unwrap();
    h.project_add("kiln", "b", "Kiln").unwrap();
    h.sign_add("app", SignKind::Repo, acme.to_str().unwrap())
        .unwrap();
    h.sign_add("kiln", SignKind::Repo, bolt.to_str().unwrap())
        .unwrap();
    // Minute 2 to minute 14: three pieces, cut at minutes 5 and 10.
    let terminal = seg(AppType::Terminal, "zsh", "", 2, 14);
    let asked = RefCell::new(Vec::new());
    let signals = |at_ms: i64| {
        asked.borrow_mut().push((at_ms - monday()) / MIN);
        // Typed into Acme's until minute 7, then into Bolt's.
        let folder = if at_ms <= monday() + 7 * MIN {
            &acme
        } else {
            &bolt
        };
        Ok(typed_in(folder, None))
    };
    let got = record(&terminal, "seg", &h.directory().unwrap(), &h, 1, signals).unwrap();
    assert_eq!(
        got,
        Recorded {
            pieces: 3,
            placed: 3
        }
    );
    assert_eq!(*asked.borrow(), [5, 10, 14]);
    assert_eq!(minutes(&h, monday()), (3, 9, 0));
    // The same segment again replaces its pieces, and one read with nothing to go by leaves them.
    let bolts = |_| Ok(typed_in(&bolt, None));
    record(&terminal, "seg", &h.directory().unwrap(), &h, 2, bolts).unwrap();
    assert_eq!(minutes(&h, monday()), (0, 12, 0));
    let got = record(&terminal, "seg", &h.directory().unwrap(), &h, 3, none).unwrap();
    assert_eq!(
        got,
        Recorded {
            pieces: 3,
            placed: 3
        }
    );
    assert_eq!(minutes(&h, monday()), (0, 12, 0));
    assert_eq!(BLOCK_MS, 5 * MIN);
}

#[test]
fn span_split_at_day_boundary() {
    let (_d, h) = hours();
    let next = day_after(jiff::Timestamp::from_millisecond(monday()).unwrap(), &tz());
    let next = next.as_millisecond();
    // 03:58 to 04:03 the next morning, the title naming Acme.
    let window = Segment {
        started_at_ms: next - 2 * MIN,
        ended_at_ms: next + 3 * MIN,
        ..seg(AppType::Other, "Acme", "", 0, 1)
    };
    let got = record(&window, "seg", &h.directory().unwrap(), &h, 1, none).unwrap();
    assert_eq!(
        got,
        Recorded {
            pieces: 2,
            placed: 2
        }
    );
    assert_eq!(minutes(&h, monday()), (2, 0, 0));
    assert_eq!(minutes(&h, next), (3, 0, 0));
}

#[test]
fn signals_error_writes_nothing() {
    let (_d, h) = hours();
    let window = seg(AppType::Other, "Acme", "", 2, 14);
    let failing = |at_ms: i64| {
        anyhow::ensure!(at_ms <= monday() + 5 * MIN, "the session store is locked");
        Ok(Signals::default())
    };
    let err = record(&window, "seg", &h.directory().unwrap(), &h, 1, failing).unwrap_err();
    assert!(err.to_string().contains("locked"), "{err:#}");
    // The piece read before the failure stands; the one that failed is not written unassigned.
    let day = h.day_totals(monday()).unwrap();
    assert_eq!((minutes(&h, monday()), day.active_minutes), ((3, 0, 0), 3));
}

#[test]
fn a_segment_that_ends_where_it_starts_writes_nothing() {
    let (_d, h) = hours();
    let window = seg(AppType::Other, "Acme", "", 3, 3);
    let got = record(&window, "seg", &h.directory().unwrap(), &h, 1, none).unwrap();
    assert_eq!(got, Recorded::default());
}

#[test]
fn each_sign_is_read_on_its_own() {
    let dir = Directory {
        clients: vec![client("y", "(株)山田商事")],
        projects: Vec::new(),
    };
    let window = seg(AppType::Other, "㈱山田商事™ - plan", "", 0, 1);
    assert_eq!(
        classify(&window, &dir, &Signals::default()),
        placed("y", None, Rule::Title)
    );
}

#[test]
fn a_name_loses_no_sign_but_a_trade_mark() {
    let dir = Directory {
        clients: vec![client("k", "Kiwi™"), client("n", "№5")],
        projects: Vec::new(),
    };
    let window = seg(AppType::Other, "Kiwi - plan", "", 0, 1);
    assert_eq!(
        classify(&window, &dir, &Signals::default()),
        placed("k", None, Rule::Title)
    );
    let window = seg(AppType::Other, "Invoice 5", "", 0, 1);
    assert_eq!(
        classify(&window, &dir, &Signals::default()),
        Decision::default()
    );
}

#[test]
fn a_circled_or_raised_digit_beside_a_name_does_not_hide_it() {
    for title in [
        "\u{2460}Acme - plan",
        "Acme\u{b9} - plan",
        "1\u{fe0f}\u{20e3}Acme - plan",
        "Acme1\u{fe0f}\u{20e3} - plan",
        "Acme1\u{20dd} - plan",
        "\u{2776}Acme - plan",
        "\u{2780}Acme - plan",
    ] {
        let window = seg(AppType::Other, title, "", 0, 1);
        assert_eq!(
            classify(&window, &two(), &Signals::default()),
            placed("a", None, Rule::Title),
            "{title}"
        );
    }
}

#[test]
fn past_four_signs_they_are_read_all_one_way() {
    let dir = Directory {
        clients: vec![client("y", "(株)山田商事")],
        projects: Vec::new(),
    };
    let yamada = || placed("y", None, Rule::Title);
    for (title, want) in [
        // All as spaces.
        (
            "(株)山田商事\u{2122}\u{2120}\u{2460}\u{2461}\u{2462}",
            yamada(),
        ),
        // All as letters.
        (
            "\u{3231}山田商事 \u{2460}\u{2461}\u{2462}\u{2463}\u{2464}",
            yamada(),
        ),
        // Four signs are still read each on its own.
        ("\u{3231}山田商事\u{2122} \u{2460}\u{2461}", yamada()),
        // Found only with one sign read as letters and another as a space.
        (
            "\u{3231}山田商事\u{2122} \u{2460}\u{2461}\u{2462}",
            Decision::default(),
        ),
    ] {
        let window = seg(AppType::Other, title, "", 0, 1);
        let got = classify(&window, &dir, &Signals::default());
        assert_eq!(got, want, "{title}");
    }
}
