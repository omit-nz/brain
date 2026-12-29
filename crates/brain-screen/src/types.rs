/// What a never row, or a sensitive entry turned on, names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// An app, by its id on this OS.
    App,
    /// A site and every subdomain, by its domain.
    Site,
    /// A client, by its id in brain hours' directory.
    Client,
    /// A folder, by its name.
    Folder,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Kind::App => "app",
            Kind::Site => "site",
            Kind::Client => "client",
            Kind::Folder => "folder",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Kind> {
        [Kind::App, Kind::Site, Kind::Client, Kind::Folder]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// Something the person never wants read. `names` is what a client row keeps of the client as it
/// was written (its names, domains and contacts); other kinds keep none.
#[derive(Clone, PartialEq, Eq)]
pub struct Never {
    pub kind: Kind,
    pub key: String,
    pub names: Vec<String>,
}

/// A segment as the capture saw it; the store scrubs its title and address before writing them.
/// `started_at` is in seconds since 1970, as every time the store takes.
#[derive(Clone)]
pub struct NewSegment {
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at: i64,
    pub private: bool,
    pub stretch_id: Option<i64>,
}

// By hand, so that no `{:?}` puts a title, an address or a name in a log.
impl std::fmt::Debug for Never {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Never")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for NewSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewSegment")
            .field("started_at", &self.started_at)
            .field("private", &self.private)
            .finish_non_exhaustive()
    }
}
