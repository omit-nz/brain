//! Hours per client per day, kept in `hours.db` beside the index: the client directory and the
//! spans of time placed on a client. It holds names, signs and times, never screen text, a
//! title, a URL or an app name. Times are milliseconds since 1970.

mod classify;
mod directory;
mod fold;
mod lines;
mod repo;
mod spans;
mod store;

pub use brain_index::sessions::Typed;
pub use classify::{
    BLOCK_MS, Decision, Recorded, SIGNAL_WINDOW_MS, Segment, Signals, classify, record,
};
pub use directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};
pub use fold::fold;
pub use lines::{Line, Lines, client_line, lines};
pub use repo::{Repo, remote_form, resolve};
pub use spans::{Accuracy, AppType, ClientMinutes, Day, Put, Rule, Source, Span, Stretch, Week};
pub use store::{
    BRAIN_HOURS_MIGRATIONS, FILE, Hours, Restoring, Switch, copy_today, lost, ready, set_aside,
};
