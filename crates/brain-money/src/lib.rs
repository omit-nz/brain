//! Money as a kind: one record per transaction, read from the CSV a person downloads from their
//! bank, kept in the `money` namespace of `brain.db` and never in a note. An amount is an integer
//! count of its currency's minor units, money in positive; no float is used from the file to the
//! totals, and no total sums two currencies. Off until the person's yes; what no rule places
//! stays uncategorised.

mod currency;
mod read;
mod rules;
mod store;
mod totals;

pub use currency::decimals;
pub use read::{
    Amount, DATE_FORMATS, Imported, Mapping, Pending, Unknown, Unreadable, minor_units,
    negative_sides,
};
pub use rules::Rule;
pub use store::{BRAIN_MONEY_MIGRATIONS, Money, Off, Removed, Switch, account_label};
pub use totals::{Category, FEWEST, Flow, Folded, Numbers, Shown, ShownCategory, Totals};
