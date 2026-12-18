//! A rusqlite `Sql` over a connection the caller passes in, and an in memory blob map, so the
//! relay's logic runs without a Worker. Not part of the Worker.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::handle::Blob;
use crate::sql::{Result, Row, Sql, Value};

pub struct SqliteSql<'a>(pub &'a Connection);

impl Sql for SqliteSql<'_> {
    fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        let _ = (sql, args);
        todo!("Task 5")
    }
}

/// R2 as a map of key to bytes.
#[derive(Debug, Default)]
pub struct MemoryBlobs {
    pub objects: HashMap<String, Vec<u8>>,
}

impl MemoryBlobs {
    /// Puts a blob, refusing bytes whose SHA-256 is not the one the blob names.
    pub fn put(&mut self, blob: &Blob) -> Result<()> {
        let _ = blob;
        todo!("Task 5")
    }

    pub fn get(&self, key: &str) -> Option<&[u8]> {
        let _ = key;
        todo!("Task 5")
    }
}
