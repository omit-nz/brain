//! Hours per client per day, kept in `brain.db` beside the notes: the client directory and the
//! spans of time placed on a client. It holds names, signs and times, never screen text, a
//! title, a URL or an app name. Times are milliseconds since 1970.

mod classify;
mod directory;
mod fold;
mod forget;
mod lines;
mod repo;
mod spans;
mod store;

pub use brain_index::sessions::Typed;
pub use classify::{
    BLOCK_MS, Decision, LONGEST_S, Recorded, SIGNAL_WINDOW_MS, Segment, Signals, classify,
    countable, record, record_decided,
};
pub use directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};
pub use fold::fold;
pub use lines::{Line, Lines, client_line, lines};
pub use repo::{Repo, remote_form, resolve};
pub use spans::{Accuracy, AppType, ClientMinutes, Day, Put, Rule, Source, Span, Stretch, Week};
pub use store::{BRAIN_HOURS_MIGRATIONS, Hours, LEGACY_HOURS_MIGRATIONS, Switch};
