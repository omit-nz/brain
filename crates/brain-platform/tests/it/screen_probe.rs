use std::path::PathBuf;

use brain_platform::screen::{
    AppKind, Engine, FakeProbe, Frontmost, Os, Privacy, Probe, app_kind, site_kind,
};

fn editor() -> Frontmost {
    Frontmost {
        bundle_id: "com.example.editor".into(),
        name: "Editor".into(),
        pid: 7,
    }
}

#[test]
fn the_fake_probe_records_every_call() {
    let mut fake = FakeProbe::default();
    fake.frontmost.push_back(Some(editor()));
    fake.secure_input.borrow_mut().push_back(true);
    fake.idle_secs.borrow_mut().push_back(9);
    fake.screen_locked.borrow_mut().push_back(true);
    fake.privacy.push_back(Privacy::Private);
    fake.web_area.push_back(false);
    fake.window_title.push_back(Some("Notes".into()));
    fake.browser_url
        .push_back(Some("https://example.com".into()));
    fake.password_present.push_back(true);
    fake.window_id.push_back(Some(3));
    fake.document.push_back(Some(PathBuf::from("notes.md")));

    let app = fake.frontmost().unwrap();
    assert_eq!(app, editor());
    assert!(fake.secure_input());
    assert_eq!(fake.idle_secs(), 9);
    assert!(fake.screen_locked());
    assert_eq!(fake.privacy(&app), Privacy::Private);
    assert!(!fake.web_area(&app));
    assert_eq!(fake.window_title(&app).as_deref(), Some("Notes"));
    assert_eq!(
        fake.browser_url(&app).as_deref(),
        Some("https://example.com")
    );
    assert!(fake.password_present(&app));
    assert_eq!(fake.window_id(&app), Some(3));
    assert_eq!(fake.document(&app), Some(PathBuf::from("notes.md")));
    assert_eq!(
        *fake.calls.borrow(),
        [
            "frontmost",
            "secure_input",
            "idle_secs",
            "screen_locked",
            "privacy",
            "web_area",
            "window_title",
            "browser_url",
            "password_present",
            "window_id",
            "document",
        ]
    );

    // With nothing queued, what cannot be told reads as private web content.
    assert_eq!(fake.privacy(&app), Privacy::Unknown);
    assert!(fake.web_area(&app));

    *fake.panics.borrow_mut() = Some("window_title");
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fake.window_title(&app)));
    assert!(first.is_err());
    assert_eq!(fake.window_title(&app), None, "a panic is once");
}

#[test]
fn the_catalogue_turns_every_sensitive_kind_off() {
    use AppKind::{Finance, Health, Mail, Password, PersonalChat, System};
    let apps = [
        (Password, Os::Mac, "com.1password.1password"),
        (Password, Os::Windows, "KeePassXC.exe"),
        (Password, Os::Linux, "org.keepassxc.KeePassXC"),
        (Finance, Os::Mac, "com.infinitekind.MoneydanceOSX"),
        (Finance, Os::Windows, "gnucash.exe"),
        (Finance, Os::Linux, "org.gnucash.GnuCash"),
        (Finance, Os::Mac, "com.intuit.QuickBooks"),
        (Finance, Os::Mac, "com.iggsoftware.banktivity"),
        (Finance, Os::Mac, "com.intuit.QuickBooks2021"),
        (Finance, Os::Mac, "com.quicken.Quicken2"),
        (Finance, Os::Mac, "com.iggsoftware.banktivity8"),
        (Password, Os::Mac, "com.agilebits.onepassword8"),
        (Finance, Os::Windows, "QBW.EXE"),
        (Finance, Os::Windows, "mmex.exe"),
        (Finance, Os::Linux, "fr.free.Homebank"),
        (Finance, Os::Linux, "org.kde.skrooge"),
        (Health, Os::Mac, "com.horosproject.horos"),
        (Health, Os::Windows, "RadiAntViewer.exe"),
        (Health, Os::Linux, "dev.Cogitri.Health"),
        (Mail, Os::Mac, "com.apple.mail"),
        (Mail, Os::Windows, "OUTLOOK.EXE"),
        (Mail, Os::Linux, "org.mozilla.thunderbird"),
        (PersonalChat, Os::Mac, "net.whatsapp.WhatsApp"),
        (PersonalChat, Os::Windows, "Signal.exe"),
        (PersonalChat, Os::Linux, "org.telegram.desktop"),
        (System, Os::Mac, "com.apple.systempreferences"),
        (System, Os::Windows, "SystemSettings.exe"),
        (System, Os::Linux, "org.gnome.Settings"),
    ];
    for (kind, os, id) in apps {
        assert_eq!(app_kind(os, id), Some(kind), "{os:?} {id}");
        assert!(!kind.on_by_default(), "{kind:?}");
        assert_eq!(app_kind(os, &id.to_uppercase()), Some(kind), "{os:?} {id}");
    }
    let sites = [
        (Password, "vault.bitwarden.com", ""),
        (Finance, "www.commbank.com.au", ""),
        (Finance, "secure.chase.com", ""),
        (Finance, "app.ynab.com", ""),
        (Health, "www.nhs.uk", ""),
        (Mail, "mail.google.com", "mail/u/0"),
        (Mail, "www.icloud.com", "mail"),
        (PersonalChat, "web.whatsapp.com", ""),
        (PersonalChat, "www.facebook.com", "messages/t/1"),
        (Mail, "www.icloud.com", "\\mail"),
        (PersonalChat, "www.facebook.com", "\\messages\\t"),
    ];
    for (kind, host, path) in sites {
        assert_eq!(site_kind(host, path), Some(kind), "{host}/{path}");
    }
    assert_eq!(site_kind("www.icloud.com", "mailbox"), None);
    assert_eq!(site_kind("notchase.com", ""), None);
    assert_eq!(site_kind("example.com", ""), None);

    // The kinds something reads; every other catalogued app is Other, and on.
    for (kind, id) in [
        (AppKind::Editor, "com.microsoft.VSCode"),
        (AppKind::Terminal, "com.apple.Terminal"),
        (AppKind::Other, "us.zoom.xos"),
        (AppKind::Browser(Engine::Other), "org.mozilla.firefox"),
    ] {
        assert_eq!(app_kind(Os::Mac, id), Some(kind), "{id}");
        assert!(kind.on_by_default(), "{kind:?}");
    }

    // A family is its prefix and no shorter.
    assert_eq!(app_kind(Os::Mac, "com.intuit.Quick"), None);
    assert_eq!(app_kind(Os::Mac, "com.intuit.turbotax"), None);

    // A browser's family is the browser and what follows it after a dot: its channels and its
    // web apps, not another of its maker's apps that shares the start of its id. Opera names
    // its channels with no dot.
    let chromium = Some(AppKind::Browser(Engine::Chromium));
    for id in [
        "com.google.Chrome",
        "org.chromium.Chromium",
        "com.microsoft.edgemac",
        "com.brave.Browser",
        "com.vivaldi.Vivaldi",
        "com.operasoftware.Opera",
        "com.google.Chrome.dev",
        "com.google.Chrome.app.abcdefghijklmnop",
        "org.chromium.Chromium.app.abcdefghijklmnop",
        "com.microsoft.edgemac.Beta",
        "com.brave.Browser.nightly",
        "com.vivaldi.Vivaldi.snapshot",
        "com.operasoftware.OperaGX",
        "com.operasoftware.OperaDeveloper",
        "company.thebrowser.Browser",
        "company.thebrowser.dia",
    ] {
        assert_eq!(app_kind(Os::Mac, id), chromium, "{id}");
    }
    // So Opera's family is wider than its browsers: any app of its maker whose id starts so is
    // read as a Chromium browser, which gates it until it answers as one.
    let not_a_browser = "com.operasoftware.OperaExampleTool";
    assert_eq!(app_kind(Os::Mac, not_a_browser), chromium);
    for id in [
        "com.google.chromeremotedesktop.me2me-host",
        "com.microsoft.edgemacHelper",
        "com.brave.BrowserVPN",
    ] {
        assert_eq!(app_kind(Os::Mac, id), None, "{id}");
    }

    // The previews and the Firefox forks have no known private signal, so each must be known as
    // a browser to gate. Thunderbird shares its maker's prefix and stays mail.
    let other = Some(AppKind::Browser(Engine::Other));
    for id in [
        "org.mozilla.nightly",
        "org.torproject.torbrowser",
        "org.torproject.torbrowseralpha",
        "com.apple.SafariTechnologyPreview",
        "com.apple.Safari.WebApp.00000000-0000-0000-0000-000000000000",
        "com.kagi.kagimacOS.RC",
        "net.librewolf.librewolf",
        "org.mozilla.librewolf",
        "io.gitlab.librewolf-community.librewolf",
        "net.mullvad.mullvadbrowser",
        "net.waterfox.waterfox",
    ] {
        assert_eq!(app_kind(Os::Mac, id), other, "{id}");
    }
    // A chat app's channels are off by default as the app itself is.
    for id in [
        "org.whispersystems.signal-desktop-beta",
        "com.hnc.DiscordCanary",
        "com.hnc.DiscordPTB",
        "com.hnc.DiscordDevelopment",
        "com.tdesktop.Telegram",
    ] {
        let kind = app_kind(Os::Mac, id);
        assert_eq!(kind, Some(AppKind::PersonalChat), "{id}");
    }
    let mail = app_kind(Os::Mac, "org.mozilla.thunderbird");
    assert_eq!(mail, Some(AppKind::Mail));

    // An id belongs to its own OS, and an app that is not sensitive is on.
    assert_eq!(app_kind(Os::Windows, "com.apple.mail"), None);
    for (os, id) in [
        (Os::Mac, "com.microsoft.edgemac"),
        (Os::Windows, "msedge.exe"),
        (Os::Linux, "brave-browser"),
    ] {
        let kind = app_kind(os, id).unwrap();
        assert_eq!(kind, AppKind::Browser(Engine::Chromium), "{id}");
        assert!(kind.on_by_default());
    }
}

#[test]
fn a_label_with_no_ascii_form_leaves_its_parent_domain_to_match() {
    use brain_platform::screen::{domain_rule_matches, normalise_host};
    assert_eq!(
        normalise_host("Ä\u{fffd}.rūrū.example"),
        "ä\u{fffd}.xn--rr-guab.example"
    );
    assert!(domain_rule_matches(
        "rūrū.example",
        "Ä\u{fffd}.rūrū.example"
    ));
    for dot in ['\u{3002}', '\u{ff0e}', '\u{ff61}'] {
        let host = format!("\u{fffd}{dot}bank.example");
        assert!(domain_rule_matches("bank.example", &host), "{host}");
    }
}
