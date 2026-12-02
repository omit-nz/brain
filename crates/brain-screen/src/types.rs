pub use brain_platform::screen::LinkKind;
use brain_platform::screen::{AppType, ChatKind};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

/// Where a segment's text came from: the accessibility tree or OCR of the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ax,
    Ocr,
}

/// Whether the bytes of a delete are gone from the file yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purge {
    Done,
    Pending,
}

/// What brain knows of an app: its catalogue type and whether the person has it switched on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRow {
    pub bundle_id: String,
    pub name: String,
    pub app_type: AppType,
    pub chat_kind: Option<ChatKind>,
    pub enabled: bool,
    pub catalogued: bool,
}

/// One person's rule for a domain: on or off, for the domain and every subdomain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainRow {
    pub domain: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub struct NewSegment {
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at: i64,
    pub private: bool,
    pub company_id: Option<String>,
}

/// An enum stored as the snake case text its serde form already is. The enums live in other
/// crates, so a wrapper carries them to and from SQLite.
pub(crate) struct Text<T>(pub T);

impl<T: serde::Serialize> ToSql for Text<T> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        match serde_json::to_value(&self.0) {
            Ok(serde_json::Value::String(s)) => Ok(s.into()),
            _ => Err(rusqlite::Error::ToSqlConversionFailure(
                "not a text enum".into(),
            )),
        }
    }
}

impl<T: serde::de::DeserializeOwned> FromSql for Text<T> {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = v.as_str()?;
        serde_json::from_value(serde_json::Value::String(s.to_string()))
            .map(Text)
            .map_err(|e| FromSqlError::Other(e.into()))
    }
}
