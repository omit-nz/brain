//! Hours per client per day, kept in `hours.db` beside the index: the client directory and the
//! spans of time placed on a client. It holds names, signs and times, never screen text, a
//! title, a URL or an app name. Times are milliseconds since 1970.

mod directory;
mod spans;
mod store;

pub use directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};
pub use spans::{AppType, ClientMinutes, Day, Put, Rule, Source, Span};
pub use store::{FILE, Hours, Loosen, LoosenKind, LoosenRequest, Switch};
