//! The relay of team sync: it checks a signed request against a log's access list and stores what
//! it is given, which is only ciphertext it cannot read. It depends on `brain-wire` and no cipher.
//! The logic is a native library over a `Sql` it is handed, so it is tested without a Worker; the
//! Worker shell around it builds for wasm32 alone.

pub mod front;
pub mod handle;
pub mod join;
pub mod recovery;
pub mod route;
pub mod sql;

#[cfg(target_arch = "wasm32")]
mod shell;

#[cfg(feature = "testing")]
pub mod testing;

pub use handle::access::{is_admin, prove, visible};
pub use handle::cut::{acked, cut, pending, take_order, take_report};
pub use handle::owners::{new_folder, take_keys};
pub use handle::{Blob, Then, handle, record_blobs};
pub use route::{Route, What, object_name, route};
pub use sql::{Row, Sql, StoreError, Value};
