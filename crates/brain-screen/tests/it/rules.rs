use brain_platform::screen::{AppKind, Os, app_kind, site_kind};
use brain_screen::{Gated, Kind, Rules, read};

use crate::{Store, browser, directory, editor, never, on, probe};

/// Sensitive apps of each kind, by their id on each OS.
const SENSITIVE: &[(AppKind, Os, &str)] = &[
    (AppKind::Mail, Os::Mac, "com.apple.mail"),
    (AppKind::Mail, Os::Windows, "OUTLOOK.EXE"),
    (AppKind::Mail, Os::Linux, "thunderbird"),
    (AppKind::PersonalChat, Os::Mac, "net.whatsapp.WhatsApp"),
    (AppKind::PersonalChat, Os::Windows, "Signal.exe"),
    (AppKind::PersonalChat, Os::Linux, "org.telegram.desktop"),
    (AppKind::Health, Os::Mac, "com.horosproject.horos"),
    (AppKind::Health, Os::Windows, "RadiAntViewer.exe"),
    (AppKind::Health, Os::Linux, "dev.Cogitri.Health"),
    (AppKind::Finance, Os::Mac, "org.gnucash.Gnucash"),
    (AppKind::Finance, Os::Windows, "QBW.EXE"),
    (AppKind::Finance, Os::Linux, "org.kde.kmymoney"),
    (AppKind::Password, Os::Mac, "com.1password.1password"),
    (AppKind::Password, Os::Windows, "Bitwarden.exe"),
    (AppKind::Password, Os::Linux, "org.keepassxc.KeePassXC"),
];

#[test]
fn sensitive_kinds_are_off_by_default_on_every_os() {
    let rules = Rules::load(&Store::default(), &Ok(directory()));
    for (kind, os, id) in SENSITIVE {
        assert_eq!(app_kind(*os, id), Some(*kind), "{os:?} {id}");
        assert!(!kind.on_by_default(), "{kind:?}");
        if *os == Os::HERE {
            let got = read(&mut probe(id), &on(), &rules);
            assert_eq!(got, Err(Gated::Sensitive), "{id}");
        }
    }

    // One site of each sensitive kind, in a browser, is off until turned on.
    for (kind, url) in [
        (AppKind::Password, "https://vault.bitwarden.com/#/login"),
        (AppKind::Finance, "https://www.paypal.com/myaccount/summary"),
        (AppKind::Health, "https://www.nhs.uk/nhs-app/"),
        (AppKind::Mail, "https://outlook.live.com/mail/0/"),
        (AppKind::PersonalChat, "https://web.whatsapp.com/"),
    ] {
        let (host, path) = url.split_once("://").unwrap().1.split_once('/').unwrap();
        assert_eq!(site_kind(host, path), Some(kind), "{url}");
        assert!(!kind.on_by_default(), "{kind:?}");
        let mut p = probe(browser());
        p.browser_url = [Some(url.into())].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Sensitive), "{url}");
    }

    // A client the directory renamed, then dropped, stays gated by the names its row kept.
    let mut row = never(Kind::Client, "gone");
    row.names = vec![
        "Ruru Cartage".into(),
        "rurucartage.example".into(),
        "desk@rurucartage.example".into(),
    ];
    let store = Store {
        never: vec![row],
        ..Store::default()
    };
    let rules = Rules::load(&store, &Ok(directory()));
    for title in [
        "Ruru Cartage - invoice.md",
        "ssh desk@rurucartage.example",
        "rurucartage.example - Files",
    ] {
        let mut p = probe(editor());
        p.window_title = [Some(title.into())].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Client), "{title}");
    }
}
