//! What the records add up to, by calendar month or ISO week and by currency: never summed across
//! currencies, a transfer between the person's own accounts left out of money in and out, and a
//! refund netted against the spending of its category. Plain integers in minor units.

use std::collections::BTreeMap;

use anyhow::bail;
use jiff::ToSpan;
use jiff::civil::Date;
use serde::Serialize;

use crate::rules::Placed;
use crate::store::Money;

/// The fewest transactions a bucket or a side may hold to be shown to an assistant on its own;
/// what that does not stop is listed under the floor of 3 in the money spec.
pub const FEWEST: i64 = 3;

/// Money in and out, both positive, in minor units, how many transactions, and how many of them
/// each side stands for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Flow {
    pub money_in: i64,
    pub money_out: i64,
    pub count: i64,
    pub count_in: i64,
    pub count_out: i64,
}

impl Flow {
    /// One transaction, or a category's net of `count` of them: the side the net falls on
    /// stands for all of them.
    pub fn of(amount: i64, count: i64) -> Flow {
        Flow {
            money_in: amount.max(0),
            money_out: (-amount).max(0),
            count,
            count_in: if amount > 0 { count } else { 0 },
            count_out: if amount < 0 { count } else { 0 },
        }
    }

    pub fn add(&mut self, other: Flow) {
        self.money_in += other.money_in;
        self.money_out += other.money_out;
        self.count += other.count;
        self.count_in += other.count_in;
        self.count_out += other.count_out;
    }

    /// Each side that is not zero stands for at least `FEWEST` transactions.
    fn sides_hold(&self) -> bool {
        !(1..FEWEST).contains(&self.count_in) && !(1..FEWEST).contains(&self.count_out)
    }

    /// As an assistant is shown it: both sides, or the net alone.
    fn shown(&self, split: bool) -> Shown {
        Shown {
            money_in: split.then_some(self.money_in),
            money_out: split.then_some(self.money_out),
            net: (!split).then_some(self.money_in - self.money_out),
            count: self.count,
        }
    }
}

/// A flow as an assistant sees it: money in and out, or only their net where a side would
/// stand for fewer than `FEWEST` transactions, and the count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Shown {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money_in: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money_out: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<i64>,
    pub count: i64,
}

/// A category as an assistant sees it; `None` is what no rule placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShownCategory {
    pub category: Option<String>,
    #[serde(flatten)]
    pub shown: Shown,
}

/// A month in one currency as an assistant sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folded {
    pub period: String,
    pub currency: String,
    #[serde(flatten)]
    pub shown: Shown,
    pub transfers: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<ShownCategory>,
    /// The categories folded together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<Shown>,
}

/// A category's flow; `None` is what no rule placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Category {
    pub category: Option<String>,
    #[serde(flatten)]
    pub flow: Flow,
}

/// One period, `2026-11` or `2026-W49`, in one currency: its flow, how many transfers were left
/// out of it, and its categories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub period: String,
    pub currency: String,
    #[serde(flatten)]
    pub flow: Flow,
    pub transfers: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Category>,
}

impl Totals {
    /// As an assistant may see it: a bucket or a side of fewer than `FEWEST` transactions is not
    /// shown on its own, and `None` when the period holds fewer. A
    /// category of fewer is folded into `other`, and while `other` holds fewer the next smallest
    /// joins it. Where a side of the period or of any bucket that is not zero stands for fewer,
    /// the period and every bucket give the net alone, since a side shown anywhere else would
    /// give that one by subtraction. What this does not stop is listed under the floor of 3 in
    /// the money spec.
    pub fn folded(self) -> Option<Folded> {
        if self.flow.count < FEWEST {
            return None;
        }
        let mut by_count = self.categories;
        by_count.sort_by_key(|c| c.flow.count);
        let (mut kept, mut other) = (Vec::new(), Flow::default());
        for c in by_count {
            if c.flow.count < FEWEST || (1..FEWEST).contains(&other.count) {
                other.add(c.flow);
            } else {
                kept.push(c);
            }
        }
        kept.sort_by(|a, b| a.category.cmp(&b.category));
        let other = (other.count > 0).then_some(other);
        let split = self.flow.sides_hold()
            && kept.iter().all(|c| c.flow.sides_hold())
            && other.is_none_or(|o| o.sides_hold());
        Some(Folded {
            period: self.period,
            currency: self.currency,
            shown: self.flow.shown(split),
            transfers: self.transfers,
            categories: kept
                .into_iter()
                .map(|c| ShownCategory {
                    category: c.category,
                    shown: c.flow.shown(split),
                })
                .collect(),
            other: other.map(|o| o.shown(split)),
        })
    }
}

/// The week holding a day, by ISO 8601 and the calendar alone: its totals by currency and
/// category, and the totals of each of the twelve months up to the day's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Numbers {
    pub week: String,
    pub monday: String,
    pub totals: Vec<Totals>,
    pub months: Vec<Totals>,
}

/// Refuses what is not a month written `2026-11`.
fn month(said: &str) -> anyhow::Result<&str> {
    if said.len() != 7 || crate::read::day("y-m-d", &format!("{said}-01")).is_none() {
        bail!("{said} is not a whole month; write it as 2026-11");
    }
    Ok(said)
}

/// `2026-W49`, the ISO week a calendar day is in.
fn iso_week(day: Date) -> String {
    let week = day.iso_week_date();
    format!("{}-W{:02}", week.year(), week.week())
}

/// A period's running sums: uncategorised by each transaction's sign, each category by its net.
#[derive(Default)]
struct Sums {
    uncategorised: Flow,
    nets: BTreeMap<String, (i64, i64)>,
    transfers: i64,
}

impl Money {
    /// The totals of each period and currency from `from` to `to`, days inclusive, oldest first;
    /// `period` names the period a day is in. What it reads is of one moment inside the
    /// transaction its public callers open.
    fn totals(
        &self,
        from: &str,
        to: &str,
        period: fn(Date) -> String,
    ) -> anyhow::Result<Vec<Totals>> {
        let placer = self.placer()?;
        let mut st = self.conn.prepare(
            "SELECT day, currency, amount, description FROM money_transactions
             WHERE day >= ?1 AND day <= ?2",
        )?;
        let mut rows = st.query([from, to])?;
        let mut by: BTreeMap<(String, String), Sums> = BTreeMap::new();
        while let Some(r) = rows.next()? {
            let day: Date = r.get::<_, String>(0)?.parse()?;
            let (amount, description): (i64, String) = (r.get(2)?, r.get(3)?);
            // A row of nothing moves no figure, so it is no transaction a floor could count on.
            if amount == 0 {
                continue;
            }
            let sums = by.entry((period(day), r.get(1)?)).or_default();
            match placer.place(&description) {
                Placed::Transfer => sums.transfers += 1,
                Placed::Uncategorised => sums.uncategorised.add(Flow::of(amount, 1)),
                Placed::Category(c) => {
                    let (net, count) = sums.nets.entry(c.to_string()).or_default();
                    (*net, *count) = (*net + amount, *count + 1);
                }
            }
        }
        Ok(by
            .into_iter()
            .map(|((period, currency), sums)| {
                let cat = |category, flow| Category { category, flow };
                let mut categories = Vec::new();
                if sums.uncategorised.count > 0 {
                    categories.push(cat(None, sums.uncategorised));
                }
                for (category, (net, count)) in sums.nets {
                    categories.push(cat(Some(category), Flow::of(net, count)));
                }
                let mut flow = Flow::default();
                categories.iter().for_each(|c| flow.add(c.flow));
                Totals {
                    period,
                    currency,
                    flow,
                    transfers: sums.transfers,
                    categories,
                }
            })
            .collect())
    }

    /// Each whole month from `from` to `to` (both `2026-11`, either open) that holds a record,
    /// by currency, with its categories.
    pub fn months(&self, from: Option<&str>, to: Option<&str>) -> anyhow::Result<Vec<Totals>> {
        let _one_moment = self.conn.unchecked_transaction()?;
        self.months_in(from, to)
    }

    fn months_in(&self, from: Option<&str>, to: Option<&str>) -> anyhow::Result<Vec<Totals>> {
        let from = from.map(month).transpose()?.unwrap_or("0000-00");
        let to = to.map(month).transpose()?.unwrap_or("9999-99");
        if from > to {
            bail!("from {from} is later than to {to}: give the earlier month as from");
        }
        self.totals(from, &format!("{to}-99"), |day| {
            day.to_string()[..7].to_string()
        })
    }

    /// The weekly numbers for a dashboard, for the week holding `today`, a calendar day.
    pub fn numbers(&self, today: Date) -> anyhow::Result<Numbers> {
        let _one_moment = self.conn.unchecked_transaction()?;
        let back = i64::from(today.weekday().to_monday_zero_offset());
        let monday = today.checked_sub(back.days())?;
        let sunday = monday.checked_add(6.days())?;
        let totals = self.totals(&monday.to_string(), &sunday.to_string(), iso_week)?;
        // The months end with today's, not the Monday's: a week that began in the month before
        // would leave this one out.
        let first = today.first_of_month().checked_sub(11.months())?;
        let months = self
            .months_in(Some(&first.to_string()[..7]), Some(&today.to_string()[..7]))?
            .into_iter()
            .map(|m| Totals {
                categories: Vec::new(),
                ..m
            })
            .collect();
        Ok(Numbers {
            week: iso_week(today),
            monday: monday.to_string(),
            totals,
            months,
        })
    }
}
