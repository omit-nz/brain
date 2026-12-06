//! The client list hours are placed on, for `brain clients` and the `clients` tool alike: both
//! reach `apply`, so an agent can add and tighten exactly as the person can, and loosen as little.

use anyhow::{Context, bail};
use brain_hours::{Client, Hours, Loosen, LoosenKind, SignKind};
use brain_platform::dialog;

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
    Ok(())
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
        Action::List => {}
    }
    Ok(match action {
        Action::Add { id, name, no_ai } => {
            hours.client_add(&Client {
                id: id.clone(),
                name: name.clone(),
                active: true,
                no_ai,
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
