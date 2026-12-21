use brain_platform::screen::{AppKind, Os, app_kind};
use brain_screen::{Gated, Kind, Rules, read};

use crate::{Store, directory, editor, never, on, probe};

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
