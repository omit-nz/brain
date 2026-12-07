//! The client list hours are placed on, for `brain clients` and the `clients` tool alike: both
//! reach `apply`, so an agent can add and tighten exactly as the person can, and loosen as little.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain_hours::{Client, Hours, Loosen, LoosenKind, SignKind};
use brain_index::db;
use brain_platform::dialog;
use rusqlite::OptionalExtension;
use serde::Deserialize;

/// One change to the list, or a look at it.
pub enum Action {
    Add {
        id: String,
        name: String,
        no_ai: bool,
    },
    Domain {
        client: String,
        domain: String,
    },
    Contact {
        client: String,
        contact: String,
    },
    Mark {
        client: String,
    },
    Unmark {
        client: String,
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
    // A line break in a name would read as another client's line in the list and as brain's own
    // words in a window, and so would text a direction mark turns around.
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

pub fn apply(hours: &Hours, action: Action, now_ms: i64) -> anyhow::Result<String> {
    match &action {
        Action::Add { id, name, .. } => fits(&[id, name])?,
        Action::Domain { client, domain: v } | Action::Contact { client, contact: v } => {
            fits(&[client, v])?
        }
        Action::Mark { client } | Action::Unmark { client } | Action::Remove { client } => {
            fits(&[client])?
        }
        Action::Project { id, client, name } => fits(&[id, client, name])?,
        Action::Sign {
            project,
            kind,
            value,
        } => fits(&[project, kind, value])?,
        Action::ImportOld { .. } | Action::List => {}
    }
    Ok(match action {
        Action::Add { id, name, no_ai } => {
            hours.client_add(&Client {
                id: id.clone(),
                name: name.clone(),
                active: true,
                no_ai,
            })?;
            let dir = hours.directory()?;
            match dir
                .client(&id)
                .map(|c| &c.name)
                .filter(|kept| **kept != name)
            {
                None => format!("clients: {name} ({id}) is on the list"),
                Some(kept) => format!(
                    "clients: {kept} ({id}) is on the list; it is marked no-ai, so it keeps its name"
                ),
            }
        }
        Action::Domain { client, domain } => {
            hours.domain_add(&client, &domain)?;
            format!("clients: {domain} is {client}'s")
        }
        Action::Contact { client, contact } => {
            hours.contact_add(&client, &contact)?;
            format!("clients: a contact of {client} is kept, to keep it out of a model")
        }
        Action::Mark { client } => {
            hours.client_mark(&client, true, now_ms)?;
            format!("clients: {client} is marked no-ai")
        }
        Action::Unmark { client } => loosen(hours, &client, "unmark", |h| {
            h.client_mark(&client, false, now_ms)
        })?,
        Action::Remove { client } => loosen(hours, &client, "remove", |h| {
            h.client_remove(&client, now_ms)
        })?,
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

/// Carries out a change that loosens a mark only through the person's window: on a computer
/// with no window it is refused, not left waiting.
fn loosen(
    hours: &Hours,
    client: &str,
    verb: &str,
    act: impl FnOnce(&Hours) -> anyhow::Result<Loosen>,
) -> anyhow::Result<String> {
    let dir = hours.directory()?;
    let c = dir
        .client(client)
        .with_context(|| format!("no client {client}"))?;
    if c.no_ai && !dialog::can_ask() {
        bail!(
            "{} is marked no-ai, and only the person's yes in a window may {verb} it; this computer cannot open one",
            c.name
        );
    }
    let name = c.name.clone();
    Ok(match act(hours)? {
        Loosen::Done if verb == "remove" => format!("clients: {name} is off the list"),
        Loosen::Done => format!("clients: {name} is not marked no-ai"),
        Loosen::Asked => format!(
            "clients: {name} is marked no-ai, so a window asks the person before brain does it"
        ),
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
    #[serde(default)]
    companies: Vec<OldCompany>,
    #[serde(default)]
    contacts: Vec<OldContact>,
    /// The clients kept from AI, with their sites and people; one release called it `nda`.
    #[serde(alias = "nda")]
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
    ai_context_cap: Option<String>,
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
/// the id it had, with its sites, its people and its no-ai mark. A client already here keeps its
/// name and its mark, and gains a mark the old list gives it: nothing is loosened. A file that
/// does not say which clients are kept from AI adds nothing.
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
    let Some(kept) = &list.no_ai else {
        bail!(
            "{} does not say which clients are kept from AI, so nothing is added: the list cannot be checked",
            file.display()
        );
    };
    let capped = list
        .companies
        .iter()
        .filter(|c| c.ai_context_cap.as_deref() == Some("none"));
    let marked: BTreeSet<&str> = capped
        .map(|c| c.id.as_str())
        .chain(kept.iter().map(|k| k.company_id.as_str()))
        .collect();

    let before = hours.directory()?;
    let (mut added, mut added_marked, mut unnamed) = (0, 0, 0);
    for c in list
        .companies
        .iter()
        .filter(|c| before.client(&c.id).is_none())
    {
        if fits(&[&c.id, &c.name]).is_err() {
            unnamed += 1;
            continue;
        }
        let no_ai = marked.contains(c.id.as_str());
        hours.client_add(&Client {
            id: c.id.clone(),
            name: c.name.clone(),
            active: true,
            no_ai,
        })?;
        added += 1;
        added_marked += usize::from(no_ai);
    }
    let mut more_marked = 0;
    for c in before
        .clients
        .iter()
        .filter(|c| !c.no_ai && marked.contains(c.id.as_str()))
    {
        hours.client_mark(&c.id, true, 0)?;
        more_marked += 1;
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
        n => format!("clients: {n} added from the old list, {added_marked} of them marked no-ai"),
    };
    if more_marked > 0 {
        said.push_str(&format!("; {more_marked} more marked no-ai"));
    }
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
    let waiting = hours.loosen_all_waiting()?;
    let mut lines = Vec::new();
    for c in &dir.clients {
        let mut line = format!("{}  {}", c.id, c.name);
        if c.no_ai {
            line.push_str("  no-ai");
        }
        for r in waiting.iter().filter(|r| r.client_id == c.id) {
            line.push_str(match r.kind {
                LoosenKind::Unmark => "  unmark waits for your yes",
                LoosenKind::Remove => "  removal waits for your yes",
            });
        }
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
        let hours = Hours::open(dir.path()).unwrap();
        for n in 0..400 {
            let add = Action::Add {
                id: format!("c{n}"),
                name: "n".repeat(190),
                no_ai: false,
            };
            apply(&hours, add, 0).unwrap();
        }
        let said = apply(&hours, Action::List, 0).unwrap();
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
        let hours = Hours::open(dir.path()).unwrap();
        let add = |name: String| Action::Add {
            id: "c1".into(),
            name,
            no_ai: false,
        };
        assert!(apply(&hours, add("n".repeat(201)), 0).is_err());
        assert!(apply(&hours, add(" ".into()), 0).is_err());
        assert!(apply(&hours, add("n".repeat(200)), 0).is_ok());
    }
}
