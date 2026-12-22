mod capture;
mod forget;
mod gate;
mod rules;
mod scrub;
mod store;
mod stretch;

use brain_hours::{Directory, DirectoryClient};
use brain_platform::screen::{FakeProbe, Frontmost, Os, Privacy};
use brain_screen::{Context, Kind, Lists, Never, Rules, Unreadable};

/// The id an app has on the OS the tests run on.
pub fn here(mac: &'static str, windows: &'static str, linux: &'static str) -> &'static str {
    match Os::HERE {
        Os::Mac => mac,
        Os::Windows => windows,
        Os::Linux => linux,
    }
}

pub fn editor() -> &'static str {
    here("com.microsoft.VSCode", "Code.exe", "code")
}

pub fn browser() -> &'static str {
    here("com.google.Chrome", "chrome.exe", "google-chrome")
}

pub fn mail() -> &'static str {
    here("com.apple.mail", "HxOutlook.exe", "org.gnome.Geary")
}

pub const UNCATALOGUED: &str = "nz.example.madeup";

pub fn app(id: &str) -> Frontmost {
    Frontmost {
        bundle_id: id.into(),
        name: "Made Up".into(),
        pid: 7,
    }
}

pub fn on() -> Context {
    Context {
        on: true,
        paused_until: None,
        tray_held: true,
        other_capturer: false,
    }
}

/// A probe whose window passes every gate: the same app and window at the start and the end of
/// the read, a plain title, a normal window, and an address when the app is a browser.
pub fn probe(id: &str) -> FakeProbe {
    FakeProbe {
        frontmost: [Some(app(id)), Some(app(id))].into(),
        window_id: [Some(11), Some(11)].into(),
        window_title: [Some("Plan - Made Up".into())].into(),
        privacy: [Privacy::Normal].into(),
        web_area: [false].into(),
        browser_url: [Some("https://docs.made-up-wiki.example/plan?x=1".into())].into(),
        ..FakeProbe::default()
    }
}

/// Made-up clients: one the person said never to read, one they did not.
pub fn directory() -> Directory {
    let client = |id: &str, name: &str, domain: &str, contact: &str| DirectoryClient {
        id: id.into(),
        name: name.into(),
        active: true,
        domains: vec![domain.into()],
        contacts: vec![contact.into()],
    };
    Directory {
        clients: vec![
            client(
                "tui",
                "Tui Glassworks",
                "tuiglass.example",
                "accounts@tuiglass.example",
            ),
            client(
                "kea",
                "Kea Joinery",
                "keajoinery.example",
                "office@keajoinery.example",
            ),
        ],
        projects: Vec::new(),
    }
}

/// The store's lists as the rules read them, each of which can fail to read.
#[derive(Default)]
pub struct Fake {
    pub never: Vec<Never>,
    pub on: Vec<(Kind, String)>,
    pub never_fails: bool,
    pub on_fails: bool,
}

impl Lists for Fake {
    fn never(&self) -> anyhow::Result<Vec<Never>> {
        anyhow::ensure!(!self.never_fails, "never list unreadable");
        Ok(self.never.clone())
    }

    fn sensitive_on(&self) -> anyhow::Result<Vec<(Kind, String)>> {
        anyhow::ensure!(!self.on_fails, "catalogue unreadable");
        Ok(self.on.clone())
    }
}

pub fn never(kind: Kind, key: &str) -> Never {
    Never {
        kind,
        key: key.into(),
        names: Vec::new(),
    }
}

pub fn rules(store: &Fake) -> Result<Rules, Unreadable> {
    Rules::load(store, &Ok(directory()))
}
