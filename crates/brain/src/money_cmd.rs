//! Money as the person and their agent see it. The person turns it on, imports and removes at the
//! keyboard; the agent's `money` tool reads totals and counts only, never a line. What any of it
//! prints about an import is counts, never a figure or a description.

use std::path::Path;

use anyhow::{Context, bail};
use brain_money::{Amount, FEWEST, Mapping, Money, Pending, Switch};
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
    pub date_format: Option<String>,
    pub amount: Option<String>,
    /// The amount's column prints spending positive, as a card export does.
    pub spend_positive: bool,
    pub debit: Option<String>,
    pub credit: Option<String>,
    pub description: Vec<String>,
    pub id: Option<String>,
    pub currency: Option<String>,
    /// `Status=Pending`: the column and the word by which the bank marks a row pending.
    pub pending: Option<String>,
}

impl Columns {
    /// A mapping when any column is named, all it needs then named too.
    fn mapping(self) -> anyhow::Result<Option<Mapping>> {
        let c = self;
        let named = c.date.is_some()
            || c.date_format.is_some()
            || c.amount.is_some()
            || c.debit.is_some()
            || c.credit.is_some()
            || !c.description.is_empty()
            || c.id.is_some()
            || c.currency.is_some()
            || c.pending.is_some()
            || c.spend_positive;
        if !named {
            return Ok(None);
        }
        if c.description.is_empty() {
            bail!("name the description's column with --description");
        }
        let amount = match (c.amount, c.debit, c.credit) {
            (Some(a), None, None) if c.spend_positive => Amount::SpendPositive(a),
            (Some(a), None, None) => Amount::Signed(a),
            (None, Some(debit), Some(credit)) if !c.spend_positive => {
                Amount::Split { debit, credit }
            }
            _ => bail!("name the amount's column with --amount, or --debit and --credit"),
        };
        let pending = match c.pending {
            Some(said) => match said.split_once('=') {
                Some((column, word)) => Some(Pending {
                    column: column.trim().to_string(),
                    word: word.to_string(),
                }),
                None => bail!("name the pending mark as its column and word, as Status=Pending"),
            },
            None => None,
        };
        Ok(Some(Mapping {
            date: c.date.context("name the date's column with --date")?,
            date_format: c
                .date_format
                .context("name the date's format with --date-format, as d/m/y")?,
            amount,
            description: c.description,
            id: c.id,
            currency: c
                .currency
                .context("name the file's currency with --currency, as NZD")?,
            pending,
        }))
    }
}

/// `brain money import`: one file into one account, read on this computer; what it says is the
/// account, the currency and counts.
pub fn import(
    dirs: &Dirs,
    now_ms: i64,
    file: &Path,
    account: &str,
    columns: Columns,
) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    let mapping = columns.mapping()?;
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let done = money.import(&bytes, mapping, account, now_ms)?;
    let mut said = format!(
        "money: {} in {}: {} rows read, {} added, {} already held, {} pending left out, {} refused",
        done.account,
        done.currency,
        done.read,
        done.added,
        done.held,
        done.pending,
        done.refused.len()
    );
    if !done.refused.is_empty() {
        let lines: Vec<String> = done.refused.iter().map(u64::to_string).collect();
        said.push_str(&format!(" (lines {})", lines.join(", ")));
    }
    if done.both_ways {
        said.push_str(&format!(
            "\nEvery date in this file would also read with the month first, which the file \
             cannot tell: check one against your bank. brain reads the day before the month, \
             or the year first, only, so a file with the month first cannot be imported yet; \
             if this one is, undo this import with brain money remove --account {}.",
            done.account
        ));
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
    let mut said = format!(
        "money: {} records removed, here and from brain's daily copies",
        removed.records
    );
    if removed.records > 0 {
        if !removed.log_emptied {
            said.push_str(
                "\nbrain's live log still holds their old pages while another brain process \
                 reads it; the next removal, or that process letting go, empties it.",
            );
        }
        said.push_str(
            "\nWhat an assistant said about a total is not removed: with transcripts on, it \
             stays in that session's record until you take it out with brain transcripts delete.",
        );
    }
    Ok(said)
}

/// The `money` tool: totals and counts by whole month, currency and category, folded so no
/// figure stands for fewer than `FEWEST` transactions; never a line, a description or an account.
/// Nothing while money is off.
pub fn tool(dirs: &Dirs, from: Option<&str>, to: Option<&str>) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    if money.switch()? != Switch::On {
        return Ok(
            "money is off: brain keeps money records only after the person's yes in a window"
                .into(),
        );
    }
    let (mut months, mut left_out) = (Vec::new(), Vec::new());
    for totals in money.months(from, to)? {
        let named = format!("{} {}", totals.period, totals.currency);
        match totals.folded() {
            Some(folded) => months.push(folded),
            None => left_out.push(named),
        }
    }
    Ok(serde_json::to_string(&json!({
        "months": months,
        "left_out": left_out,
        "amounts": "integer minor units of each currency, in and out both positive; never summed across currencies; a transfer between the person's own accounts counts as money in and out until a rule of theirs marks it; transfers counts the marked ones; a refund nets against its category",
        "folded": format!("a month of fewer than {FEWEST} transactions in a currency is left out and named in left_out, and categories of fewer are folded into other; where money in or out of the month or a bucket would stand for fewer than {FEWEST}, the month and every bucket give only the net (in less out) and the count"),
        "lines": "not given to an assistant; the person sees them in a terminal",
    }))?)
}
