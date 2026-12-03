//! The relay's storage is plain SQL behind this trait: SQLite in the tests, a Durable Object's
//! `SqlStorage` in the Worker.

#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Text(String),
    Int(i64),
    Blob(Vec<u8>),
    Null,
}

pub trait Sql {
    fn run(&self, sql: &str, params: &[Param]) -> anyhow::Result<Vec<Vec<Param>>>;
}

pub(crate) fn int(p: &Param) -> i64 {
    match p {
        Param::Int(i) => *i,
        _ => 0,
    }
}

pub(crate) fn blob(p: &Param) -> &[u8] {
    match p {
        Param::Blob(b) => b,
        _ => &[],
    }
}

pub(crate) fn opt_blob(p: &Param) -> Option<&[u8]> {
    match p {
        Param::Blob(b) => Some(b),
        _ => None,
    }
}

pub(crate) fn opt_int(p: &Param) -> Option<i64> {
    match p {
        Param::Int(i) => Some(*i),
        _ => None,
    }
}

/// One Durable Object holds one workspace, so no table is keyed by workspace.
pub(crate) const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS entries(
        receipt INTEGER PRIMARY KEY AUTOINCREMENT, author BLOB NOT NULL, seq INTEGER NOT NULL,
        hash BLOB NOT NULL, kind INTEGER NOT NULL, size INTEGER NOT NULL,
        received_at INTEGER NOT NULL, UNIQUE(author, seq))",
    "CREATE TABLE IF NOT EXISTS parts(
        receipt INTEGER NOT NULL, idx INTEGER NOT NULL, bytes BLOB NOT NULL,
        PRIMARY KEY(receipt, idx))",
    "CREATE TABLE IF NOT EXISTS revoked(computer BLOB PRIMARY KEY)",
    "CREATE TABLE IF NOT EXISTS joins(
        n INTEGER PRIMARY KEY AUTOINCREMENT, computer BLOB NOT NULL, commitment BLOB NOT NULL,
        committed_at INTEGER NOT NULL, challenge BLOB, challenged_at INTEGER, reveal BLOB,
        done BLOB, refused INTEGER NOT NULL DEFAULT 0)",
];
