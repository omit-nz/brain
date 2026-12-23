mod gate;
mod gated;
mod names;
mod rules;
mod scrub;
mod store;
mod stretch;

use std::io;
use std::sync::Mutex;

use brain_hours::{Directory, DirectoryClient};
use brain_index::{db, files};
use brain_platform::dirs::Dirs;
use brain_platform::screen::{FakeProbe, Frontmost, Os, Privacy};
use brain_screen::{Context, Keys, Kind, MIGRATIONS, Never, Rules, Store, Unreadable};
use zeroize::Zeroizing;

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
        window_title: [Some("Plan - Made Up".into()), Some("Plan - Made Up".into())].into(),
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

/// Never rows and sensitive entries turned on, which [`Rows::load`] writes into a real store
/// before the rules read it; either list can be made unreadable.
#[derive(Default)]
pub struct Rows {
    pub never: Vec<Never>,
    pub on: Vec<(Kind, String)>,
    pub never_fails: bool,
    pub on_fails: bool,
    /// Never rows written past the store's checks, as `(kind, key)`.
    pub raw: Vec<(&'static str, String)>,
}

/// A key store that keeps its one key in memory.
#[derive(Default)]
struct MemoryKeys(Mutex<Option<Vec<u8>>>);

impl Keys for MemoryKeys {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(self.0.lock().unwrap().clone().map(Zeroizing::new))
    }

    fn store(&self, key: &[u8]) -> io::Result<()> {
        *self.0.lock().unwrap() = Some(key.to_vec());
        Ok(())
    }
}

impl Rows {
    pub fn load(&self, directory: &anyhow::Result<Directory>) -> Result<Rules, Unreadable> {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let keys = MemoryKeys::default();
        let store = Store::open(&dirs, &keys).unwrap();
        for row in &self.never {
            store.set_never(row).unwrap();
        }
        let key = keys.0.lock().unwrap().clone().unwrap();
        let raw = db::open_keyed(&dirs.data.join(files::SCREEN), MIGRATIONS, &key).unwrap();
        for (kind, key) in &self.on {
            let kind = if *kind == Kind::App { "app" } else { "site" };
            let add = "INSERT INTO sensitive_on (kind, key) VALUES (?1, ?2)";
            raw.execute(add, [kind, key]).unwrap();
        }
        for (kind, key) in &self.raw {
            let add = "INSERT INTO never (kind, key) VALUES (?1, ?2)";
            raw.execute(add, [kind, key.as_str()]).unwrap();
        }
        if self.never_fails {
            let bad = "INSERT INTO never (kind, key, names) VALUES ('client', 'x', 'not json')";
            raw.execute(bad, []).unwrap();
        }
        if self.on_fails {
            raw.execute_batch(
                "PRAGMA ignore_check_constraints = ON;
                 INSERT INTO sensitive_on (kind, key) VALUES ('nothing', 'x');",
            )
            .unwrap();
        }
        Rules::load(&store, directory)
    }
}

pub fn never(kind: Kind, key: &str) -> Never {
    Never {
        kind,
        key: key.into(),
        names: Vec::new(),
    }
}

pub fn rules(rows: &Rows) -> Result<Rules, Unreadable> {
    rows.load(&Ok(directory()))
}
