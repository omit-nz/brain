//! The one door to storage: the Durable Object's SQLite in the Worker, and a rusqlite connection in
//! a test. Statements are plain SQL with their parameters, so both run the same text.

/// A value bound to a statement or read from a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Integer(i64),
    Text(String),
    Blob(Vec<u8>),
}

pub type Row = Vec<Value>;

/// Storage failed. What a statement was about never comes with it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("storage failed: {0}")]
pub struct StoreError(pub String);

pub type Result<T> = std::result::Result<T, StoreError>;

pub trait Sql {
    fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>>;
}
