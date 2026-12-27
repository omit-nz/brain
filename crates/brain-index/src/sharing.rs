//! What a shared-only search reads, and what a hit says of itself: the one place the index's
//! disclosure meets the folder the person chose, which is in the store and so read at once.

use std::path::{Path, PathBuf};

use brain_note::Disclosure;
use brain_note::sharing::Sharing;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, params};

use crate::Index;

/// What a shared-only search says while no folder is chosen.
pub const NOTHING_SHARED: &str = "no folder is shared yet; nothing is shared until you choose one";

/// The vault the index belongs to; no row or no vault in the index shares nothing.
const THIS_VAULT: &str = "(SELECT value FROM main.meta WHERE key = 'vault')";

/// What the note `n` may disclose now: its own lines and folder names, scoped by the vault row
/// `v`. One a filter holds from a model is private, whoever asks.
pub(crate) const EFFECTIVE: &str = "CASE WHEN filtered(n.filters) THEN 'private'
     ELSE effective_disclosure(n.path, n.disclosure, v.shared_folder, v.save_folder) END";

/// The join that gives `EFFECTIVE` its vault row.
pub(crate) fn join_vault() -> String {
    format!("LEFT JOIN store.vaults v ON v.id = {THIS_VAULT}")
}

/// Registers the scalar every shared reader judges by.
pub(crate) fn attach(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        "effective_disclosure",
        4,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let path: String = ctx.get(0)?;
            let own: String = ctx.get(1)?;
            // A note whose vault has no row has no folder either, so nothing of it is shared.
            let chosen = Sharing {
                shared: ctx.get::<Option<String>>(2)?.map(PathBuf::from),
                save: ctx.get::<Option<String>>(3)?.unwrap_or_default().into(),
            };
            Ok(chosen
                .effective(Path::new(&path), Disclosure::parse(&own))
                .as_str())
        },
    )?;
    Ok(())
}

/// The view of what is shared; a floored note is never in it, and with floors off none is.
pub(crate) fn view(floors: bool) -> String {
    let floored = if floors {
        " AND NOT floored(n.path)"
    } else {
        ""
    };
    format!(
        "CREATE TEMP VIEW shared_notes AS
         SELECT n.* FROM visible_notes n JOIN store.vaults v ON v.id = {THIS_VAULT}
         WHERE {EFFECTIVE} = 'shared'{floored}"
    )
}

impl Index {
    /// The folder the person chose for the index's vault, relative to it; the empty string is the
    /// whole vault and `None` is nothing shared.
    pub fn shared_folder(&self) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT shared_folder FROM store.vaults WHERE id = {THIS_VAULT}"),
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The sharing of the vault `vault` as the store holds it now; a vault with no row shares
    /// nothing.
    pub(crate) fn sharing(&self, vault: &str) -> anyhow::Result<Sharing> {
        let row = self
            .conn
            .query_row(
                "SELECT shared_folder, save_folder FROM store.vaults WHERE id = ?1",
                [vault],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        Ok(row.map_or(
            Sharing {
                shared: None,
                save: PathBuf::new(),
            },
            |(shared, save)| Sharing {
                shared: shared.map(PathBuf::from),
                save: save.into(),
            },
        ))
    }

    /// Whether the shared readers are given the note at `path` as the text of hash `text`, for a
    /// door that sends that text on. `None` where no pass has read that very text under the
    /// filters, so nothing is known of it yet.
    pub fn shares(&self, path: &str, text: [u8; 32]) -> anyhow::Result<Option<bool>> {
        Ok(self
            .conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM shared_notes s WHERE s.id = n.id) FROM main.notes n
                 WHERE n.path = ?1 AND n.hash = ?2 AND n.filters IS NOT NULL",
                params![path, text],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// How many notes would be shared were `folder` chosen.
    pub fn shared_count(&self, folder: &str) -> anyhow::Result<usize> {
        let n: i64 = self.conn.query_row(
            &format!(
                "SELECT count(*) FROM visible_notes n JOIN store.vaults v ON v.id = {THIS_VAULT}
                 WHERE effective_disclosure(n.path, n.disclosure, ?1, v.save_folder) = 'shared'
                   AND NOT floored(n.path) AND NOT filtered(n.filters)"
            ),
            params![folder],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }
}
