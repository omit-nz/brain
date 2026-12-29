//! Rules the person sets: words a description holds together place it in a category, or mark it
//! a transfer between their own accounts. Tried in the order they were added; the first wins, and
//! what none places stays uncategorised. Nothing is guessed.

use anyhow::bail;
use rusqlite::params;

use crate::store::Money;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rule {
    pub position: i64,
    pub words: String,
    /// `None` marks a transfer between the person's own accounts.
    pub category: Option<String>,
}

/// Where a rule puts a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed<'a> {
    Category(&'a str),
    Transfer,
    Uncategorised,
}

/// The words of `text`, lower case, with punctuation and spacing gone.
fn folded(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The rules, folded, in the order they are tried. One with no words places nothing and is not
/// among them.
pub(crate) struct Placer(Vec<(Vec<String>, Option<String>)>);

impl Placer {
    /// What the first rule whose words stand together in `description` says.
    pub(crate) fn place(&self, description: &str) -> Placed<'_> {
        let words = folded(description);
        let first = self
            .0
            .iter()
            .find(|(rule, _)| words.windows(rule.len()).any(|w| w == rule.as_slice()));
        match first {
            Some((_, Some(category))) => Placed::Category(category),
            Some((_, None)) => Placed::Transfer,
            None => Placed::Uncategorised,
        }
    }
}

impl Money {
    /// Adds a rule after every other: one already there places first. `None` marks what it
    /// places as a transfer between the person's own accounts.
    pub fn rule_add(&self, words: &str, category: Option<&str>) -> anyhow::Result<Rule> {
        let (words, category) = (words.trim(), category.map(str::trim));
        if folded(words).is_empty() {
            bail!("a rule needs a word to look for");
        }
        if category == Some("") {
            bail!("a rule needs a category");
        }
        self.conn.execute(
            "INSERT INTO money_rules(words, category) VALUES (?1, ?2)",
            params![words, category],
        )?;
        Ok(Rule {
            position: self.conn.last_insert_rowid(),
            words: words.to_string(),
            category: category.map(String::from),
        })
    }

    pub fn rules(&self) -> anyhow::Result<Vec<Rule>> {
        let mut st = self
            .conn
            .prepare("SELECT position, words, category FROM money_rules ORDER BY position")?;
        let rules = st
            .query_map([], |r| {
                Ok(Rule {
                    position: r.get(0)?,
                    words: r.get(1)?,
                    category: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rules)
    }

    pub(crate) fn placer(&self) -> anyhow::Result<Placer> {
        Ok(Placer(
            self.rules()?
                .into_iter()
                .map(|r| (folded(&r.words), r.category))
                .filter(|(words, _)| !words.is_empty())
                .collect(),
        ))
    }
}
