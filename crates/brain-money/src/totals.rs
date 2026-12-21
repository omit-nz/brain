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

/// The fewest transactions a figure an assistant is shown may stand for.
pub const FEWEST: i64 = 3;

/// Money in and out, both positive, in minor units, and how many transactions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Flow {
    pub money_in: i64,
    pub money_out: i64,
    pub count: i64,
}

impl Flow {
    /// One transaction, or a category's net of `count` of them.
    fn of(amount: i64, count: i64) -> Flow {
        Flow {
            money_in: amount.max(0),
            money_out: (-amount).max(0),
            count,
        }
    }

    fn add(&mut self, other: Flow) {
        self.money_in += other.money_in;
        self.money_out += other.money_out;
        self.count += other.count;
    }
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
    /// The categories folded together for an assistant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<Flow>,
}

impl Totals {
    /// As an assistant may see it, so that no difference of figures it is shown stands for
    /// fewer than `FEWEST` transactions: `None` when the period holds fewer. A category of fewer
    /// is folded into `other`, and while `other` holds fewer the next smallest joins it.
    pub fn folded(mut self) -> Option<Totals> {
        if self.flow.count < FEWEST {
            return None;
        }
        let mut by_count = std::mem::take(&mut self.categories);
        by_count.sort_by_key(|c| c.flow.count);
        let mut other = Flow::default();
        for c in by_count {
            if c.flow.count < FEWEST || (1..FEWEST).contains(&other.count) {
                other.add(c.flow);
            } else {
                self.categories.push(c);
            }
        }
        self.categories.sort_by(|a, b| a.category.cmp(&b.category));
        self.other = (other.count > 0).then_some(other);
        Some(self)
    }
}

/// The week holding a day, by ISO 8601 and the calendar alone: its totals by currency and
/// category, and the totals of each of the twelve months up to the week's own.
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
    /// `period` names the period a day is in.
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
                    other: None,
                }
            })
            .collect())
    }

    /// Each whole month from `from` to `to` (both `2026-11`, either open) that holds a record,
    /// by currency, with its categories.
    pub fn months(&self, from: Option<&str>, to: Option<&str>) -> anyhow::Result<Vec<Totals>> {
        let from = from.map(month).transpose()?.unwrap_or("0000-00");
        let to = format!("{}-99", to.map(month).transpose()?.unwrap_or("9999-99"));
        self.totals(from, &to, |day| day.to_string()[..7].to_string())
    }

    /// The weekly numbers for a dashboard, for the week holding `today`, a calendar day.
    pub fn numbers(&self, today: Date) -> anyhow::Result<Numbers> {
        let back = i64::from(today.weekday().to_monday_zero_offset());
        let monday = today.checked_sub(back.days())?;
        let sunday = monday.checked_add(6.days())?;
        let totals = self.totals(&monday.to_string(), &sunday.to_string(), iso_week)?;
        let first = monday.first_of_month().checked_sub(11.months())?;
        let months = self
            .months(
                Some(&first.to_string()[..7]),
                Some(&monday.to_string()[..7]),
            )?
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
