//! Money as a kind: one record per transaction, read from the CSV a person downloads from their
//! bank, kept in the `money` namespace of `brain.db` and never in a note. Amounts are integer
//! cents, money in positive; no float is used from the file to the totals. Off until the person's
//! yes; what no rule places stays uncategorised.

mod read;
mod rules;
mod store;
mod totals;

pub use read::{DATE_FORMATS, Imported, Mapping, Unknown, cents};
pub use rules::Rule;
pub use store::{BRAIN_MONEY_MIGRATIONS, Money, Off, Switch};
pub use totals::{Category, Flow, Month, Numbers};
