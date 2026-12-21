//! Money as the person and their agent see it. The person turns it on, imports and removes at the
//! keyboard; the agent's `money` tool reads totals and counts only, never a line. What any of it
//! prints about an import is counts, never a figure or a description.

use std::path::Path;

use anyhow::{Context, bail};
use brain_money::{Mapping, Money, Switch};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use serde_json::json;

const TITLE: &str = "brain";
const QUESTION: &str = "Let brain keep the transactions from the bank exports you give it, on this computer only, so your assistant can answer money questions from their totals?";
const YES: &str = "Keep my money records";

/// `brain money on`: the window, here and now; only a yes turns money on.
pub fn on(dirs: &Dirs) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    if money.switch()? == Switch::On {
        return Ok("money: on".into());
    }
    anyhow::ensure!(
        dialog::can_ask(),
        "money turns on only with your yes in a window, and this computer cannot open one"
    );
    let answer = dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: QUESTION,
        yes: YES,
    })
    .context("the window did not open")?;
    let yes = answer == Answer::Yes;
    money.set_switch(if yes { Switch::On } else { Switch::Off })?;
    Ok(if yes { "money: on" } else { "money: still off" }.into())
}

pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    Money::open(&dirs.data)?.set_switch(Switch::Off)?;
    Ok("money: off; nothing more is imported, and what was stays until you remove it".into())
}

/// The columns an import names, by their header text, when a layout is not yet known.
#[derive(Default)]
pub struct Columns {
    pub date: Option<String>,
    pub amount: Option<String>,
    pub description: Vec<String>,
    pub date_format: Option<String>,
}

impl Columns {
    /// A mapping when any column is named, all of them then needed.
    fn mapping(self, account: Option<&str>) -> anyhow::Result<Option<Mapping>> {
        let Columns {
            date,
            amount,
            description,
            date_format,
        } = self;
        let named =
            date.is_some() || amount.is_some() || !description.is_empty() || date_format.is_some();
        if !named {
            return Ok(None);
        }
        if description.is_empty() {
            bail!("name the description's column with --description");
        }
        Ok(Some(Mapping {
            date: date.context("name the date's column with --date")?,
            amount: amount.context("name the signed amount's column with --amount")?,
            description,
            date_format: date_format
                .context("name the date's format with --date-format, as d/m/y")?,
            account: account
                .context("name the account these records go under with --account")?
                .to_string(),
        }))
    }
}

/// `brain money import`: one file, read on this computer; what it says is counts.
pub fn import(
    dirs: &Dirs,
    now_ms: i64,
    file: &Path,
    account: Option<&str>,
    columns: Columns,
) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    let mapping = columns.mapping(account)?;
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let done = money.import(&bytes, mapping, account, now_ms)?;
    let mut said = format!(
        "money: {} rows read, {} added, {} already held, {} refused",
        done.read,
        done.added,
        done.held,
        done.refused.len()
    );
    if !done.refused.is_empty() {
        let lines: Vec<String> = done.refused.iter().map(u64::to_string).collect();
        said.push_str(&format!(" (lines {})", lines.join(", ")));
    }
    Ok(said)
}

/// `brain money remove`: typed by the person, so it is their say; every copy is scrubbed too.
pub fn remove(dirs: &Dirs, account: Option<&str>, all: bool) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    let removed = match (account, all) {
        (Some(account), false) => money.remove(Some(account))?,
        (None, true) => money.remove(None)?,
        _ => bail!("name what to remove: --account <label> or --all"),
    };
    Ok(format!(
        "money: {removed} records removed, here and from brain's daily copies"
    ))
}

/// The `money` tool: totals and counts by month and category, never a line, a description or an
/// account. Nothing while money is off.
pub fn tool(dirs: &Dirs, from: Option<&str>, to: Option<&str>) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    if money.switch()? != Switch::On {
        return Ok("money is off: brain keeps money records only after the person's yes in a window, which they give with brain money on".into());
    }
    let months = money.months(from, to)?;
    Ok(serde_json::to_string(&json!({
        "months": months,
        "cents": "amounts are integer cents; in and out are both positive",
        "lines": "not given to an assistant; the person sees them in a terminal",
    }))?)
}
