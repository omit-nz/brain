//! What reading a screen needs and that is not the store: the probe trait with its fake, the
//! accessibility walk, the app and domain catalogue, and the macOS probe. Pure code lives here
//! beside the platform calls because the probe's own types and the macOS module depend on it.

mod catalogue;
mod probe;
mod walk;

use serde::{Deserialize, Serialize};

pub use catalogue::*;
pub use probe::{FakeProbe, Frontmost, Privacy, Probe};
pub use walk::{
    AxNode, SKIPPED, Search, WalkBudget, WindowText, find, split_web_url, url_on_domain, walk,
};

/// What kind of page a link on screen points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Profile,
    Company,
}
