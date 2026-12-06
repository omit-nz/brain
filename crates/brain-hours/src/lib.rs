//! Hours per client per day, kept in `hours.db` beside the index: the client directory and the
//! spans of time placed on a client. It holds names, signs and times, never screen text, a
//! title, a URL or an app name. Times are milliseconds since 1970.

mod directory;
mod store;

pub use directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};
pub use store::{FILE, Hours, Loosen, LoosenKind, LoosenRequest, Switch};
