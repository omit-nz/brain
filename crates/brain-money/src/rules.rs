//! Categories: words the person names place a transaction whose description holds them together,
//! tried in the order they were added; the first wins, and what none places stays uncategorised.

use anyhow::bail;
use rusqlite::params;

use crate::store::Money;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rule {
    pub position: i64,
    pub words: String,
    pub category: String,
}

/// The words of `text`, lower case, with punctuation and spacing gone.
fn folded(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The rules, folded, in the order they are tried.
pub(crate) struct Placer(Vec<(Vec<String>, String)>);

impl Placer {
    /// The category of the first rule whose words stand together in `description`, if any.
    pub(crate) fn place(&self, description: &str) -> Option<&str> {
        let words = folded(description);
        self.0
            .iter()
            .find(|(rule, _)| words.windows(rule.len()).any(|w| w == rule.as_slice()))
            .map(|(_, category)| category.as_str())
    }
}

impl Money {
    /// Adds a rule after every other: one already there places first.
    pub fn rule_add(&self, words: &str, category: &str) -> anyhow::Result<Rule> {
        let (words, category) = (words.trim(), category.trim());
        if folded(words).is_empty() {
            bail!("a rule needs a word to look for");
        }
        if category.is_empty() {
            bail!("a rule needs a category");
        }
        self.conn.execute(
            "INSERT INTO money_rules(words, category) VALUES (?1, ?2)",
            params![words, category],
        )?;
        Ok(Rule {
            position: self.conn.last_insert_rowid(),
            words: words.to_string(),
            category: category.to_string(),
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
                .collect(),
        ))
    }
}
