//! The client directory as the classifier reads it: one snapshot, taken once per pass.

/// A client as the person or a program adds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub no_ai: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SignKind {
    /// A repository's remote, or a path prefix of its top folder.
    Repo,
    /// A site's host and path prefix.
    Url,
    /// A word in a window title.
    Word,
    /// A branch name prefix.
    Branch,
    /// An app's bundle id, whole.
    App,
}

impl SignKind {
    pub const ALL: [SignKind; 5] = [
        SignKind::Repo,
        SignKind::Url,
        SignKind::Word,
        SignKind::Branch,
        SignKind::App,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SignKind::Repo => "repo",
            SignKind::Url => "url",
            SignKind::Word => "word",
            SignKind::Branch => "branch",
            SignKind::App => "app",
        }
    }

    pub fn parse(s: &str) -> Option<SignKind> {
        SignKind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sign {
    pub kind: SignKind,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub client_id: String,
    pub name: String,
    pub active: bool,
    pub signs: Vec<Sign>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryClient {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub no_ai: bool,
    pub domains: Vec<String>,
    pub contacts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directory {
    pub clients: Vec<DirectoryClient>,
    pub projects: Vec<Project>,
}

impl Directory {
    pub fn client(&self, id: &str) -> Option<&DirectoryClient> {
        self.clients.iter().find(|c| c.id == id)
    }
}
