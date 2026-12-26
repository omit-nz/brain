//! `brain filters`: what each filter keeps back from a model, told to the person at a terminal.

use brain_index::{Index, KeptBack, Unjudged};
use brain_note::{Audience, Vault};
use brain_platform::dirs::Dirs;
use serde_json::json;

use crate::callers::{self, Asker};
use crate::config::Config;
use crate::out::terminal;

pub fn run(dirs: &Dirs, as_json: bool, asking: Option<&str>) -> anyhow::Result<()> {
    // Before anything is read, so a refusal holds nothing of the vault.
    anyhow::ensure!(
        matches!(
            callers::resolve(&dirs.data, asking, callers::at_terminal()),
            Asker::Person
        ),
        "only you at a terminal are told what your filters keep back: run `brain filters` in one \
         yourself"
    );
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let kept = Index::open(&dirs.data)?.kept_back(&vault)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&as_value(&kept))?);
    } else {
        println!("{}", terminal(&lines(&kept).join("\n")));
    }
    Ok(())
}

fn holds_from(audience: Audience) -> &'static str {
    match audience {
        Audience::Model => "AI models",
    }
}

fn why(unjudged: Unjudged) -> &'static str {
    match unjudged {
        Unjudged::NoVerdict => "brain keeps no verdict for it until a pass reads it",
        Unjudged::BadList => "the record of what matched it cannot be read",
        Unjudged::UnknownFilter => "a filter this brain does not know matched it",
        Unjudged::TooLarge => "larger than a note may be",
        Unjudged::NotUtf8 => "not UTF-8 text",
        Unjudged::Unreadable => "cannot be read",
        Unjudged::Link => "a link, which brain does not follow",
    }
}

fn as_value(kept: &KeptBack) -> serde_json::Value {
    let filters: Vec<_> = (kept.by_filter.iter())
        .map(|(filter, paths)| {
            json!({
                "name": filter.name,
                "holds_from": holds_from(filter.from),
                "new_note": filter.new_note,
                "count": paths.len(),
                "paths": paths,
            })
        })
        .collect();
    let files: Vec<_> = (kept.unjudged.iter())
        .map(|(path, unjudged)| json!({ "path": path, "why": why(*unjudged) }))
        .collect();
    json!({
        "filters": filters,
        "unjudged": { "count": files.len(), "files": files },
    })
}

fn lines(kept: &KeptBack) -> Vec<String> {
    // A file name may hold a line break, which would pass for a line of brain's own.
    let named = |path: &str| path.replace(['\n', '\r'], " ");
    let mut lines = Vec::new();
    for (filter, paths) in &kept.by_filter {
        lines.push(filter.name.to_string());
        lines.push(format!(
            "  holds from: {} (not every way in reads it yet)",
            holds_from(filter.from)
        ));
        lines.push(format!("  new notes: {}", filter.new_note));
        lines.push(format!("  kept back: {}", paths.len()));
        lines.extend(paths.iter().map(|path| format!("    {}", named(path))));
    }
    lines.push(format!(
        "could not be judged, so kept back: {}",
        kept.unjudged.len()
    ));
    for (path, unjudged) in &kept.unjudged {
        lines.push(format!("    {}  ({})", named(path), why(*unjudged)));
    }
    lines
}
