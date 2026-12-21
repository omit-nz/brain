//! What the records add up to: totals by month and category for the person and their agent, the
//! lines for the person alone, and the weekly numbers a dashboard may take later. Plain integers.

use std::collections::BTreeMap;

use anyhow::bail;
use jiff::ToSpan;
use jiff::civil::Date;
use serde::Serialize;

use crate::store::Money;

/// Money in and out, as positive cents, and how many transactions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Flow {
    pub in_cents: i64,
    pub out_cents: i64,
    pub count: i64,
}

impl Flow {
    fn add(&mut self, cents: i64) {
        if cents >= 0 {
            self.in_cents += cents;
        } else {
            self.out_cents += -cents;
        }
        self.count += 1;
    }
}

/// A category's flow; `None` is what no rule placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Category {
    pub category: Option<String>,
    #[serde(flatten)]
    pub flow: Flow,
}

/// A month, `2026-11`, and its flow, with its categories where they were asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Month {
    pub month: String,
    #[serde(flatten)]
    pub flow: Flow,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Category>,
}

/// The week holding a day, Monday to Sunday: its flow, the same by category, and the flow of
/// each of the twelve months up to the week's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Numbers {
    pub monday: String,
    pub week: Flow,
    pub categories: Vec<Category>,
    pub months: Vec<Month>,
}

/// Refuses what is not a month written `2026-11`.
fn month(said: &str) -> anyhow::Result<&str> {
    if said.len() != 7 || crate::read::day("y-m-d", &format!("{said}-01")).is_none() {
        bail!("{said} is not a month; write it as 2026-11");
    }
    Ok(said)
}

fn categories(by: BTreeMap<Option<String>, Flow>) -> Vec<Category> {
    by.into_iter()
        .map(|(category, flow)| Category { category, flow })
        .collect()
}

impl Money {
    /// `(day, account, cents, description)` of the records from `from` to `to`, days inclusive,
    /// oldest first.
    fn between(&self, from: &str, to: &str) -> anyhow::Result<Vec<(String, String, i64, String)>> {
        let mut st = self.conn.prepare(
            "SELECT day, account, cents, description FROM money_transactions
             WHERE day >= ?1 AND day <= ?2 ORDER BY day, account, nth",
        )?;
        let rows = st
            .query_map([from, to], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Each month from `from` to `to` (both `2026-11`, either open) that holds a record, oldest
    /// first, with its categories.
    pub fn months(&self, from: Option<&str>, to: Option<&str>) -> anyhow::Result<Vec<Month>> {
        let from = from.map(month).transpose()?.unwrap_or("0000-00");
        let to = format!("{}-99", to.map(month).transpose()?.unwrap_or("9999-99"));
        let placer = self.placer()?;
        let mut by: BTreeMap<String, (Flow, BTreeMap<Option<String>, Flow>)> = BTreeMap::new();
        for (day, _, cents, description) in self.between(from, &to)? {
            let (flow, cats) = by.entry(day[..7].to_string()).or_default();
            flow.add(cents);
            let category = placer.place(&description).map(String::from);
            cats.entry(category).or_default().add(cents);
        }
        Ok(by
            .into_iter()
            .map(|(month, (flow, cats))| Month {
                month,
                flow,
                categories: categories(cats),
            })
            .collect())
    }

    /// The weekly numbers for a dashboard, for the week holding `today`.
    pub fn numbers(&self, today: Date) -> anyhow::Result<Numbers> {
        let back = i64::from(today.weekday().to_monday_zero_offset());
        let monday = today.checked_sub(back.days())?;
        let sunday = monday.checked_add(6.days())?;
        let placer = self.placer()?;
        let mut week = Flow::default();
        let mut by = BTreeMap::new();
        for (_, _, cents, description) in self.between(&monday.to_string(), &sunday.to_string())? {
            week.add(cents);
            let category = placer.place(&description).map(String::from);
            by.entry(category).or_insert_with(Flow::default).add(cents);
        }
        let first = monday.first_of_month().checked_sub(11.months())?;
        let months = self
            .months(
                Some(&first.to_string()[..7]),
                Some(&monday.to_string()[..7]),
            )?
            .into_iter()
            .map(|m| Month {
                categories: Vec::new(),
                ..m
            })
            .collect();
        Ok(Numbers {
            monday: monday.to_string(),
            week,
            categories: categories(by),
            months,
        })
    }
}
