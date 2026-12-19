//! A rusqlite `Sql` over a connection the caller passes in, and an in memory blob map, so the
//! relay's logic runs without a Worker. Not part of the Worker.

use std::collections::HashMap;

use rusqlite::types::Value as Held;
use rusqlite::{Connection, params_from_iter};

use crate::handle::Blob;
use crate::sql::{Result, Row, Sql, StoreError, Value};

pub struct SqliteSql<'a>(pub &'a Connection);

impl Sql for SqliteSql<'_> {
    fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        run(self.0, sql, args).map_err(|e| StoreError(e.to_string()))
    }
}

fn run(conn: &Connection, sql: &str, args: &[Value]) -> rusqlite::Result<Vec<Row>> {
    let mut statement = conn.prepare(sql)?;
    let columns = statement.column_count();
    let args = args.iter().map(|value| match value {
        Value::Null => Held::Null,
        Value::Integer(n) => Held::Integer(*n),
        Value::Text(text) => Held::Text(text.clone()),
        Value::Blob(bytes) => Held::Blob(bytes.clone()),
    });
    let mut rows = statement.query(params_from_iter(args))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let row: rusqlite::Result<Row> = (0..columns)
            .map(|i| {
                Ok(match row.get(i)? {
                    Held::Null => Value::Null,
                    Held::Integer(n) => Value::Integer(n),
                    Held::Text(text) => Value::Text(text),
                    Held::Blob(bytes) => Value::Blob(bytes),
                    Held::Real(_) => return Err(rusqlite::Error::InvalidQuery),
                })
            })
            .collect();
        out.push(row?);
    }
    Ok(out)
}

/// R2 as a map of key to bytes.
#[derive(Debug, Default)]
pub struct MemoryBlobs {
    pub objects: HashMap<String, Vec<u8>>,
}

impl MemoryBlobs {
    /// Puts a blob under its key.
    pub fn put(&mut self, blob: &Blob) -> Result<()> {
        self.objects.insert(blob.key(), blob.bytes().to_vec());
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.objects.get(key).map(Vec::as_slice)
    }
}
