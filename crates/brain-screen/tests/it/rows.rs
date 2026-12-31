//! Made-up never rows and clients, and what a title is held as by them.

use brain_hours::{Directory, DirectoryClient, Project, Sign, SignKind};
use brain_screen::{Gated, Kind, Never, Rules, Unreadable};

use crate::store::{Opened, open, raw};

/// Made-up clients: one the person said never to read, one they did not.
pub fn directory() -> Directory {
    let client = |id: &str, name: &str, domain: &str, contact: &str| DirectoryClient {
        id: id.into(),
        name: name.into(),
        active: true,
        domains: vec![domain.into()],
        contacts: vec![contact.into()],
    };
    let mut directory = Directory {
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
        projects: vec![Project {
            id: "refit".into(),
            client_id: "tui".into(),
            name: "Refit".into(),
            active: false,
            signs: [
                (SignKind::Word, "harbour refit"),
                (SignKind::Word, "roofing"),
                (SignKind::Word, "Node.js"),
                (SignKind::Word, "gutters -"),
                (SignKind::Branch, "north wing"),
            ]
            .map(|(kind, value)| Sign {
                kind,
                value: value.into(),
            })
            .into(),
        }],
    };
    // A contact whose host is none of the client's domains.
    directory.clients[0]
        .contacts
        .push("jo@mailhost.example".into());
    directory
}

/// The rules these never rows give, written into a real store before they are read.
pub fn load(never: &[Never], directory: &anyhow::Result<Directory>) -> Result<Rules, Unreadable> {
    // One store a test: opening one takes seconds on a busy machine.
    thread_local!(static OPENED: Opened = open());
    OPENED.with(|o| {
        raw(o).execute_batch("DELETE FROM never;").unwrap();
        for row in never {
            o.store.set_never(row).unwrap();
        }
        Rules::load(&o.store, directory)
    })
}

pub fn rules(never: &[Never]) -> Rules {
    load(never, &Ok(directory())).expect("the rules load")
}

/// A never client row that keeps `names`.
pub fn client(key: &str, names: &[&str]) -> Never {
    Never {
        kind: Kind::Client,
        key: key.into(),
        names: names.iter().map(|n| n.to_string()).collect(),
    }
}

/// What a window with this title is gated as, by these never rows.
pub fn titled(never: &[Never], title: &str) -> Option<Gated> {
    rules(never).title(title)
}
