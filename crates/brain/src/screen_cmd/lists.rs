//! The never list: what the person said never to record, and `again` to take it back. The front
//! app and site are read here, at the moment the command runs, and never printed, so the tray
//! names nothing it did not read itself.

use anyhow::{Result, bail, ensure};
use brain_platform::screen::{AppKind, Os, app_kind, normalise_host, site_kind, split_web_url};
use clap::Args;

use super::Here;
use super::seam::Kind;

/// Which app, site, client or folder: one of them.
#[derive(Args, Debug, Default)]
#[group(multiple = false)]
pub struct Which {
    /// An app, by its id here: a macOS bundle id, a Windows executable or a Linux desktop id.
    #[arg(long, value_name = "ID")]
    pub app: Option<String>,
    /// A site, by its host or an address on it.
    #[arg(long, value_name = "HOST")]
    pub site: Option<String>,
    /// A client, by the id brain's client list gives it.
    #[arg(long, value_name = "ID")]
    pub client: Option<String>,
    /// A folder, by its name, wherever a window's title names it.
    #[arg(long, value_name = "NAME")]
    pub folder: Option<String>,
    /// The app in front now. Prints nothing of it.
    #[arg(long)]
    pub front_app: bool,
    /// The site in the browser in front now. Prints nothing of it.
    #[arg(long)]
    pub front_site: bool,
}

/// A never row: its kind, key, and the names that gate it beside the key.
struct Row {
    kind: Kind,
    key: String,
    names: Vec<String>,
}

fn given(s: &str, what: &str) -> Result<String> {
    let s = s.trim();
    ensure!(!s.is_empty(), "{what} is empty");
    Ok(s.to_string())
}

/// A host from a host or an address.
fn host(s: &str) -> Result<String> {
    let host = match split_web_url(s) {
        Some((host, _)) => host,
        None => normalise_host(s.trim()),
    };
    ensure!(
        !host.is_empty() && !host.contains(['/', ' ']),
        "a site is a host such as example.com, or an address on it"
    );
    Ok(host)
}

fn row(which: &Which, here: &mut Here) -> Result<Row> {
    let plain = |kind, key| Row {
        kind,
        key,
        names: Vec::new(),
    };
    if let Some(app) = &which.app {
        return Ok(plain(Kind::App, given(app, "the app's id")?));
    }
    if let Some(site) = &which.site {
        return Ok(plain(Kind::Site, host(site)?));
    }
    if let Some(folder) = &which.folder {
        return Ok(plain(Kind::Folder, given(folder, "the folder's name")?));
    }
    if let Some(id) = &which.client {
        let directory = (here.directory)()?;
        let Some(client) = directory.client(id.trim()) else {
            bail!("brain's client list names no client with that id; `brain clients` lists them");
        };
        let names = std::iter::once(&client.name)
            .chain(&client.domains)
            .chain(&client.contacts)
            .cloned()
            .collect();
        return Ok(Row {
            kind: Kind::Client,
            key: client.id.clone(),
            names,
        });
    }
    if which.front_app || which.front_site {
        let Some(app) = here.front.app() else {
            bail!("no app is in front");
        };
        if which.front_app {
            return Ok(Row {
                kind: Kind::App,
                key: app.bundle_id,
                names: vec![app.name],
            });
        }
        ensure!(
            matches!(
                app_kind(Os::HERE, &app.bundle_id),
                Some(AppKind::Browser(_))
            ),
            "the app in front is not a browser"
        );
        let url = here.front.url();
        let Some((host, _)) = url.as_deref().and_then(split_web_url) else {
            bail!("the address in front cannot be read");
        };
        return Ok(plain(Kind::Site, host));
    }
    bail!("say which: --app, --site, --client, --folder, --front-app or --front-site")
}

pub fn never(which: &Which, here: &mut Here) -> Result<String> {
    let row = row(which, here)?;
    (here.screen)()?.never(row.kind, &row.key, &row.names)?;
    Ok("not recorded from now on".into())
}

/// Whether the catalogue keeps this off until the person turns it on.
fn off_by_default(kind: Kind, key: &str) -> bool {
    let found = match kind {
        Kind::App => app_kind(Os::HERE, key),
        Kind::Site => site_kind(key, ""),
        Kind::Client | Kind::Folder => None,
    };
    found.is_some_and(|k| !k.on_by_default())
}

/// A client is taken back by its id alone, with no lookup: the directory may have renamed or
/// removed it since its row was written.
pub fn again(which: &Which, here: &mut Here) -> Result<String> {
    let row = match &which.client {
        Some(id) => Row {
            kind: Kind::Client,
            key: given(id, "the client's id")?,
            names: Vec::new(),
        },
        None => row(which, here)?,
    };
    let screen = (here.screen)()?;
    let removed = screen.again(row.kind, &row.key)?;
    let sensitive = off_by_default(row.kind, &row.key);
    if sensitive {
        screen.sensitive_on(row.kind, &row.key)?;
    }
    ensure!(removed || sensitive, "that was not on the never list");
    Ok("recorded again from now on".into())
}

/// The person's own never list: settings, not capture.
pub fn list(here: &Here) -> Result<String> {
    let mut rows = (here.screen)()?.never_list()?;
    if rows.is_empty() {
        return Ok("the never list is empty".into());
    }
    rows.sort_by(|a, b| (a.0.as_str(), &a.1).cmp(&(b.0.as_str(), &b.1)));
    Ok(rows
        .iter()
        .map(|(kind, key)| format!("{} {key}", kind.as_str()))
        .collect::<Vec<_>>()
        .join("\n"))
}
