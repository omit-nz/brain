//! The client list hours are placed on, for `brain clients` and the `clients` tool alike: both
//! reach `apply`, so an agent can do with it what the person can.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain_hours::{Client, Hours, SignKind};
use brain_index::db;
use rusqlite::OptionalExtension;
use serde::Deserialize;

/// One change to the list, or a look at it.
pub enum Action {
    Add {
        id: String,
        name: String,
    },
    Domain {
        client: String,
        domain: String,
    },
    Contact {
        client: String,
        contact: String,
    },
    Remove {
        client: String,
    },
    Project {
        id: String,
        client: String,
        name: String,
    },
    Sign {
        project: String,
        kind: String,
        value: String,
    },
    ImportOld {
        file: PathBuf,
    },
    List,
}

/// What a caller below the floor of the client list is told.
pub const CLOSED: &str = "the client list is not open to this tool";

/// The longest name, id or value kept: a client list is read back whole by an agent.
const TEXT_CHARS: usize = 200;

/// What `list` prints at most, so a long list never floods a session.
const LIST_BYTES: usize = 30_000;

fn fits(texts: &[&str]) -> anyhow::Result<()> {
    if texts.iter().any(|t| t.trim().is_empty()) {
        bail!("a name, id or value cannot be empty");
    }
    if texts.iter().any(|t| t.chars().count() > TEXT_CHARS) {
        bail!("a name, id or value is at most {TEXT_CHARS} characters");
    }
    // A line break in a name would read as another client's line in the list, and text a
    // direction mark turns around would read as other words.
    if texts.iter().any(|t| t.chars().any(breaks_line)) {
        bail!("a name, id or value is one line of plain text");
    }
    Ok(())
}

/// A control character, a line or paragraph separator, or a mark that sets the direction text
/// runs in.
fn breaks_line(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{061C}' | '\u{200E}' | '\u{200F}'
        )
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub fn apply(hours: &Hours, action: Action) -> anyhow::Result<String> {
    match &action {
        Action::Add { id, name } => fits(&[id, name])?,
        Action::Domain { client, domain: v } | Action::Contact { client, contact: v } => {
            fits(&[client, v])?
        }
        Action::Remove { client } => fits(&[client])?,
        Action::Project { id, client, name } => fits(&[id, client, name])?,
        Action::Sign {
            project,
            kind,
            value,
        } => fits(&[project, kind, value])?,
        Action::ImportOld { .. } | Action::List => {}
    }
    Ok(match action {
        Action::Add { id, name } => {
            hours.client_add(&Client {
                id: id.clone(),
                name: name.clone(),
                active: true,
            })?;
            format!("clients: {name} ({id}) is on the list")
        }
        Action::Domain { client, domain } => {
            hours.domain_add(&client, &domain)?;
            format!("clients: {domain} is {client}'s")
        }
        Action::Contact { client, contact } => {
            hours.contact_add(&client, &contact)?;
            format!("clients: a contact of {client} is kept, to keep it out of a model")
        }
        // One already off the list may still be in a copy a removal failed, so it goes on.
        Action::Remove { client } => {
            let name = hours.directory()?.client(&client).map(|c| c.name.clone());
            hours.client_remove(&client)?;
            format!("clients: {} is off the list", name.unwrap_or(client))
        }
        Action::Project { id, client, name } => {
            hours.project_add(&id, &client, &name)?;
            format!("clients: project {name} ({id}) is {client}'s")
        }
        Action::Sign {
            project,
            kind,
            value,
        } => {
            let k = SignKind::parse(&kind).with_context(|| {
                let kinds: Vec<_> = SignKind::ALL.iter().map(|k| k.as_str()).collect();
                format!("a sign is one of {}", kinds.join(", "))
            })?;
            hours.sign_add(&project, k, &value)?;
            format!("clients: a {kind} sign of {project} is kept")
        }
        Action::ImportOld { file } => hours.transaction(|| import_old(hours, &file))?,
        Action::List => list(hours)?,
    })
}

/// The row of the old capture's client file that holds its list, as that app names it.
const OLD_LIST: &str = "match-index:5";

/// The old capture's client list, of which only what a client list here keeps is read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldList {
    #[serde(default)]
    emails: Vec<OldEmail>,
    #[serde(default)]
    domains: Vec<OldDomain>,
    companies: Vec<OldCompany>,
    #[serde(default)]
    contacts: Vec<OldContact>,
    /// The clients the old app kept from AI, read for their sites and people, some of which are
    /// listed nowhere else; one release called it `nda`.
    #[serde(alias = "nda", deserialize_with = "Option::deserialize")]
    no_ai: Option<Vec<OldNoAi>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldEmail {
    email: String,
    name: Option<String>,
    company_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldDomain {
    domain: String,
    company_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldCompany {
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldContact {
    company_id: Option<String>,
    phone: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldNoAi {
    company_id: String,
    #[serde(default)]
    domains: Vec<String>,
    #[serde(default)]
    contact_names: Vec<String>,
    #[serde(default)]
    contact_emails: Vec<String>,
}

/// Adds the clients in the old capture's client file that the list does not hold, each under
/// the id it had, with its sites and its people. A client already here keeps its name, and gains
/// the sites and people the file has for it.
fn import_old(hours: &Hours, file: &Path) -> anyhow::Result<String> {
    let conn = db::open_read_only(file)?
        .with_context(|| format!("there is no file at {}", file.display()))?;
    let unreadable = || {
        format!(
            "{} holds no client list this brain can read",
            file.display()
        )
    };
    let row = "SELECT json FROM entries WHERE key = ?1";
    let json: Option<String> = conn
        .query_row(row, [OLD_LIST], |r| r.get(0))
        .optional()
        .with_context(unreadable)?;
    let list: OldList =
        serde_json::from_str(&json.with_context(unreadable)?).with_context(unreadable)?;
    // The old app writes `null` when its server sent it no such list.
    let kept = list.no_ai.as_deref().unwrap_or_default();

    let before = hours.directory()?;
    let (mut added, mut unnamed) = (0, 0);
    for c in list
        .companies
        .iter()
        .filter(|c| before.client(&c.id).is_none())
    {
        if fits(&[&c.id, &c.name]).is_err() {
            unnamed += 1;
            continue;
        }
        hours.client_add(&Client {
            id: c.id.clone(),
            name: c.name.clone(),
            active: true,
        })?;
        added += 1;
    }

    let now = hours.directory()?;
    let here = |id: &str, value: &str| now.client(id).is_some() && fits(&[value]).is_ok();
    let sites = list.domains.iter().map(|d| (&d.company_id, &d.domain));
    let kept_sites = kept
        .iter()
        .flat_map(|k| k.domains.iter().map(|d| (&k.company_id, d)));
    for (id, domain) in sites.chain(kept_sites).filter(|(id, d)| here(id, d)) {
        hours.domain_add(id, domain)?;
    }
    let mut people: Vec<(&String, &String)> = Vec::new();
    for e in &list.emails {
        let Some(id) = &e.company_id else { continue };
        people.push((id, &e.email));
        people.extend(e.name.iter().map(|name| (id, name)));
    }
    for c in &list.contacts {
        if let (Some(id), Some(phone)) = (&c.company_id, &c.phone) {
            people.push((id, phone));
        }
    }
    for k in kept {
        let theirs = k.contact_names.iter().chain(&k.contact_emails);
        people.extend(theirs.map(|contact| (&k.company_id, contact)));
    }
    for (id, contact) in people.into_iter().filter(|(id, c)| here(id, c)) {
        hours.contact_add(id, contact)?;
    }

    let mut said = match added {
        0 => "clients: nothing new in the old list".to_string(),
        n => format!("clients: {n} added from the old list"),
    };
    if unnamed > 0 {
        said.push_str(&format!("; {unnamed} left out for its name"));
    }
    Ok(said)
}

fn list(hours: &Hours) -> anyhow::Result<String> {
    let dir = hours.directory()?;
    if dir.clients.is_empty() {
        return Ok("clients: none yet".into());
    }
    let mut lines = Vec::new();
    for c in &dir.clients {
        let mut line = format!("{}  {}", c.id, c.name);
        if !c.domains.is_empty() {
            line.push_str(&format!("  {}", c.domains.join(" ")));
        }
        if !c.contacts.is_empty() {
            line.push_str(&format!("  {} contacts", c.contacts.len()));
        }
        lines.push(line);
        for p in dir.projects.iter().filter(|p| p.client_id == c.id) {
            let signs: Vec<_> = p
                .signs
                .iter()
                .map(|s| format!("{} {}", s.kind.as_str(), s.value))
                .collect();
            lines.push(format!("  {}  {}  {}", p.id, p.name, signs.join(", ")));
        }
    }
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if out.len() + line.len() + 1 > LIST_BYTES {
            out.push_str(&format!("{} more lines not shown", lines.len() - i));
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        crate::usage::make(dir.path());
        let hours = Hours::open(dir.path()).unwrap();
        for n in 0..400 {
            let add = Action::Add {
                id: format!("c{n}"),
                name: "n".repeat(190),
            };
            apply(&hours, add).unwrap();
        }
        let said = apply(&hours, Action::List).unwrap();
        assert!(said.len() <= LIST_BYTES, "{} bytes", said.len());
        assert!(
            said.ends_with("more lines not shown"),
            "{}",
            &said[said.len() - 60..]
        );
    }

    #[test]
    fn a_long_or_empty_text_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        crate::usage::make(dir.path());
        let hours = Hours::open(dir.path()).unwrap();
        let add = |name: String| Action::Add {
            id: "c1".into(),
            name,
        };
        assert!(apply(&hours, add("n".repeat(201))).is_err());
        assert!(apply(&hours, add(" ".into())).is_err());
        assert!(apply(&hours, add("n".repeat(200))).is_ok());
    }
}
