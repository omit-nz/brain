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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Never {
    pub kind: Kind,
    pub key: String,
    pub names: Vec<String>,
}
