//! Money as the person and their agent see it. The person turns it on, imports and removes at the
//! keyboard; the agent's `money` tool reads totals and counts only, never a line. What any of it
//! prints about an import is counts, never a figure or a description.

use std::path::Path;

use anyhow::{Context, bail};
use brain_index::scrub::ScrubError;
use brain_index::store::{MONEY_RESTORED, Store};
use brain_money::{Amount, FEWEST, Folded, Mapping, Money, Pending, Switch};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::process::shell_word;
use serde_json::json;

use crate::mcp::REPLY_BYTES;

const TITLE: &str = "brain";
const QUESTION: &str =
    "Let brain keep the transactions from the bank exports you give it, on this computer only?";
const YES: &str = "Keep my money records";
const ASSISTANT_QUESTION: &str = "Let your AI assistant read the totals of your money records: money in and out by month and category, never the lines of your bank export? What it reads goes to the company behind that assistant.";
const ASSISTANT_YES: &str = "Let my assistant read totals";
/// Said of any answer in a window but yes, which writes nothing: what was turned on or off
/// meanwhile stays so.
const UNCHANGED: &str = "money: nothing changed";
/// Said whenever money is on and the assistant is not yet.
const NOT_YET: &str = "Your assistant cannot read money totals until you say yes to that too (brain money assistant on); a session already open may need a restart to see the money tool.";

/// `brain money on`: the window, here and now; only a yes turns money on.
pub fn on(dirs: &Dirs) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    let on = |money: &Money| -> anyhow::Result<String> {
        Ok(if money.assistant()? {
            "money: on".into()
        } else {
            format!("money: on\n{NOT_YET}")
        })
    };
    if money.switch()? == Switch::On {
        let told = answered(dirs);
        return with_notice(not_synced(&money).and_then(|()| on(&money)), told);
    }
    not_synced(&money)?;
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
    if answer != Answer::Yes {
        return Ok(UNCHANGED.into());
    }
    money.set_switch(true)?;
    with_notice(on(&money), answered(dirs))
}

/// Takes back the notice that money waits for a new yes, for a door that has not said it: the
/// person has answered.
fn answered(dirs: &Dirs) -> anyhow::Result<()> {
    Store::open(&dirs.data)?.withdraw(MONEY_RESTORED)
}

/// `said`, and after it, as a failure, that `answered` could not take the notice back.
fn with_notice(said: anyhow::Result<String>, told: anyhow::Result<()>) -> anyhow::Result<String> {
    let Err(why) = told else { return said };
    let said = said.unwrap_or_else(|e| format!("{e:#}"));
    bail!(
        "{said}\nAny notice that money waits for a new yes could not be taken back; run this again \
         to finish: {why:#}"
    )
}

/// Refuses in a synced folder, and where records are held says how to take them out of it.
fn not_synced(money: &Money) -> anyhow::Result<()> {
    let Err(e) = money.must_not_sync() else {
        return Ok(());
    };
    if !money.holds_records()? {
        return Err(e);
    }
    let state = match money.switch()? {
        Switch::On => "still on",
        _ => "off",
    };
    bail!(
        "Money is {state}, and any records you imported are in a synced folder now. First run \
         brain money remove --all, which takes them out of brain's files there, though the sync \
         service may keep older versions of its own. Then move brain: {e}"
    )
}

/// `brain money assistant on`: a window of its own, asked only while money is on; only a yes
/// lets the person's assistant read money's totals.
pub fn assistant_on(dirs: &Dirs) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    if money.switch()? != Switch::On {
        bail!(
            "money is off: your assistant can read its totals only once money is on (brain money on)"
        );
    }
    not_synced(&money)?;
    if money.assistant()? {
        return Ok("money: your assistant can read totals".into());
    }
    anyhow::ensure!(
        dialog::can_ask(),
        "your assistant reads money totals only with your yes in a window, and this computer cannot open one"
    );
    let answer = dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: ASSISTANT_QUESTION,
        yes: ASSISTANT_YES,
    })
    .context("the window did not open")?;
    if answer != Answer::Yes {
        return Ok(UNCHANGED.into());
    }
    money.set_assistant(true)?;
    Ok("money: your assistant can read totals; a session already open may need a restart to see the money tool".into())
}

/// `brain money assistant off`: here and in every daily copy.
pub fn assistant_off(dirs: &Dirs) -> anyhow::Result<String> {
    let money = open_to_change(dirs)?;
    match money.set_assistant(false) {
        Ok(()) => Ok("money: your assistant can no longer read totals".into()),
        // As in `off`: a copy missed is told by the failure's kind, and is off here.
        Err(e) if e.is::<ScrubError>() => Err(e),
        Err(e) => match money.assistant() {
            Ok(true) => bail!(
                "Your assistant can still read money totals, because that could not be turned \
                 off; run this again: {e}"
            ),
            Ok(false) => bail!(
                "Your assistant cannot read money totals, but this off could not be written, so \
                 brain's copies were not looked at; run this again to finish: {e}"
            ),
            Err(_) => Err(e),
        },
    }
}

pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    let money = open_to_change(dirs)?;
    let off = match money.set_switch(false) {
        // The failure's kind, never its words, says how far the off got. A copy missed: it was
        // written here, whatever a yes in another window has made the switch since, so the notice
        // goes before that is said. Else nothing was written and the notice stays, and the switch
        // says what money is.
        Err(e) if e.is::<ScrubError>() => Err(e),
        Err(e) => match money.switch() {
            Ok(Switch::On) => bail!(
                "Money is still on, because it could not be turned off; run this again: {e}"
            ),
            Ok(_) => bail!(
                "Money is off, but this off could not be written, so brain's copies were not \
                 looked at and any notice that money waits for a new yes stays; run this again to \
                 finish: {e}"
            ),
            Err(_) => return Err(e),
        },
        Ok(()) => Ok("money: off; nothing more is imported, your assistant reads no totals, and what was imported stays until you remove it".into()),
    };
    with_notice(off, answered(dirs))
}

/// The store, for a change that waits for another brain process. A test that holds it sets a
/// short wait; release builds never do.
fn open_to_change(dirs: &Dirs) -> anyhow::Result<Money> {
    let money = Money::open(&dirs.data)?;
    if let Some(wait) = crate::daemon::test_ms("BRAIN_TEST_BUSY_MS") {
        money.set_busy(wait)?;
    }
    Ok(money)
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
    // Money off is said before the flags are looked at or the file is read; the import looks
    // again in its own change.
    if money.switch()? != Switch::On {
        return Err(brain_money::Off.into());
    }
    not_synced(&money)?;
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
    if let Some(negative) = brain_money::negative_sides(done.negative_side) {
        said.push_str(&format!("\n{negative}"));
    }
    if done.both_ways {
        said.push_str(&format!(
            "\nEvery date in this file would also read with the month first, which the file \
             cannot tell: check one against your bank. brain reads the day before the month, \
             or the year first, only, so a file with the month first cannot be imported yet. \
             If this one is, brain money remove --account={} takes it out, and with it \
             everything held for that account, so import its other files again after.",
            shell_word(&done.account)
        ));
    }
    Ok(said)
}

/// `brain money remove`: typed by the person, so it is their say; every copy is scrubbed too.
pub fn remove(dirs: &Dirs, account: Option<&str>, all: bool) -> anyhow::Result<String> {
    let money = open_to_change(dirs)?;
    let removed = match (account, all) {
        (Some(account), false) => money.remove(Some(account))?,
        (None, true) => money.remove(None)?,
        _ => bail!("name what to remove: --account <label> or --all"),
    };
    let mut said = format!(
        "money: {} records removed, here and from brain's daily copies",
        removed.records
    );
    if !removed.log_emptied {
        said.push_str(
            "\nOld pages of removed records may still be in brain's files while another brain \
             process reads them; run this again in a minute.",
        );
    }
    said.push_str(
        "\nWhat an assistant said about a total is not removed: with transcripts on, it \
         stays in that session's record until you take it out with brain transcripts delete \
         --from <day> --to <day>, which says what it would take until --apply.",
    );
    Ok(said)
}

/// The `money` tool: totals and counts by whole month, currency and category, folded so a bucket
/// or a side of fewer than `FEWEST` transactions is not shown on its own (what that does not stop
/// is listed under the floor of 3 in the money spec); never a line, a description or an account.
/// It keeps to `REPLY_BYTES`, older months left out first. Nothing while money is off.
pub fn tool(dirs: &Dirs, from: Option<&str>, to: Option<&str>) -> anyhow::Result<String> {
    let money = Money::open(&dirs.data)?;
    if money.switch()? != Switch::On {
        return Ok(
            "money is off: brain keeps money records only after the person's yes in a window"
                .into(),
        );
    }
    if !money.assistant()? {
        return Ok("money's totals are not for an assistant: the person has not said yes to that in a window".into());
    }
    let reply = |months: &[Folded], left_out: &[String], too_long: &[&str], older: usize| {
        let mut said = json!({
            "months": months,
            "left_out": left_out,
            "amounts": "integer minor units of each currency, in and out both positive; never summed across currencies; a transfer between the person's own accounts counts as money in and out until a rule of theirs marks it; transfers counts the marked ones; a refund nets against its category",
            "folded": format!("a month of fewer than {FEWEST} transactions in a currency is left out and named in left_out, and categories of fewer are folded into other; where money in or out of the month or a bucket would stand for fewer than {FEWEST}, the month and every bucket give only the net (in less out) and the count"),
            "lines": "never given to an assistant; brain shows no transaction lines yet; they are in the person's own bank export",
        });
        if older > 0 {
            let (months, them) = if older == 1 {
                ("month", "it")
            } else {
                ("months", "them")
            };
            said["older"] = format!(
                "{older} older {months} did not fit in this reply: ask for {them} with from and to"
            )
            .into();
        }
        if !too_long.is_empty() {
            let named = too_long.join(", ");
            said["too_long"] = format!("too long for one reply, so not given: {named}; ask for other months with from and to").into();
        }
        serde_json::to_string(&said)
    };
    // The newest months that fit, each whole in every currency it holds.
    let empty = REPLY_BYTES - reply(&[], &[], &[""], usize::MAX)?.len();
    let mut room = empty;
    let (mut months, mut left_out, mut too_long, mut older) = (vec![], vec![], vec![], 0);
    let totals = money.months(from, to)?;
    for month in totals.chunk_by(|a, b| a.period == b.period).rev() {
        let (mut shown, mut small) = (Vec::new(), Vec::new());
        for t in month {
            match t.clone().folded() {
                Some(folded) => shown.push(folded),
                None => small.push(format!("{} {}", t.period, t.currency)),
            }
        }
        // Each list's brackets stand for the comma before it.
        let size = serde_json::to_string(&(&shown, &small))?.len();
        // One that no reply has room for is named instead, and takes the room of its name.
        let name = month[0].period.as_str();
        let too_big = size > empty;
        let size = if too_big { name.len() + 2 } else { size };
        if older > 0 || size > room {
            older += 1;
            continue;
        }
        room -= size;
        if too_big {
            too_long.push(name);
            continue;
        }
        months.splice(0..0, shown);
        left_out.splice(0..0, small);
    }
    Ok(reply(&months, &left_out, &too_long, older)?)
}
