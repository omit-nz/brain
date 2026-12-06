//! Misses: what a session reports brain missed, buried or showed wrong. Kept in the activity store,
//! never in a note, and folded into a search test set as cases `scripts/eval-search.py` asks.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use brain_index::Index;
use brain_index::activity::{Activity, Miss};
use brain_note::Vault;
use jiff::tz::TimeZone;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, clap::ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Not shown, or not in the first five.
    Missing,
    /// Shown as current, but replaced.
    Stale,
    /// Shown, and untrue.
    Wrong,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Missing => "missing",
            Kind::Stale => "stale",
            Kind::Wrong => "wrong",
        }
    }
}

/// The vault path of the indexed note `given` names: an id, a vault path, or an absolute path
/// inside the vault. Anything else, a link say, names none.
pub fn note(vault: &Vault, index: &Index, given: &str) -> anyhow::Result<Option<String>> {
    let absolute = Path::new(given).is_absolute().then_some(given);
    let inside = absolute
        .and_then(|p| std::fs::canonicalize(p).ok())
        .and_then(|p| {
            let root = std::fs::canonicalize(&vault.root).ok()?;
            let rel = p.strip_prefix(root).ok()?;
            let parts: Option<Vec<&str>> = rel.iter().map(|c| c.to_str()).collect();
            Some(parts?.join("/"))
        });
    Ok(index
        .lookup(inside.as_deref().unwrap_or(given))?
        .map(|n| n.path))
}

/// Every report as a case, oldest first, numbered after the highest id in `held` (a cases file's
/// text), leaving out those `held` has already.
pub fn cases(
    activity: &Activity,
    vault: &Vault,
    index: &Index,
    held: &str,
) -> anyhow::Result<Vec<Value>> {
    let store = activity.store_id()?;
    let old: Vec<Value> = held
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let mut id = old
        .iter()
        .filter_map(|c| c["id"].as_u64())
        .max()
        .unwrap_or(0);
    let folded: HashSet<&str> = old.iter().filter_map(|c| c["report"].as_str()).collect();
    let mut out = Vec::new();
    for m in activity.misses()?.iter().rev() {
        let report = format!("{store}/{}", m.id);
        if folded.contains(report.as_str()) {
            continue;
        }
        id += 1;
        let expect = note(vault, index, &m.source)?;
        let shown = match &m.shown {
            Some(shown) => note(vault, index, shown)?,
            None => None,
        };
        out.push(case(m, id, report, expect, shown));
    }
    Ok(out)
}

fn case(m: &Miss, id: u64, report: String, expect: Option<String>, shown: Option<String>) -> Value {
    let mut case = json!({
        "id": id,
        "added": m.at.to_zoned(TimeZone::system()).date().to_string(),
        "from": format!("report_miss, {}", m.door.as_str()),
        "report": report,
        "question": m.query,
        "expect": Vec::from_iter(&expect),
        "must_not_present_as_current": Vec::from_iter(shown),
        "kind": m.kind,
        "expected": m.expected,
        "truth": m.truth,
        "source": m.source,
        "confirmed": false,
    });
    if expect.is_none() {
        case["status"] = "its source is no note brain holds".into();
    }
    case
}

/// Appends `cases` to the file at `path`, one JSON line each.
pub fn append(path: &Path, held: &str, cases: &[Value]) -> anyhow::Result<()> {
    let mut text = String::new();
    if !held.is_empty() && !held.ends_with('\n') {
        text.push('\n');
    }
    for case in cases {
        text.push_str(&serde_json::to_string(case)?);
        text.push('\n');
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}
