//! The client records as `names.toml`'s `records = true` reads them.

use std::path::Path;

use brain_index::{db::Newer, store::Updating};
use brain_names::Record;

/// Every client record, active and past, or why it cannot be read. Nothing is written.
pub fn records(data: &Path) -> Result<Vec<Record>, &'static str> {
    let directory = brain_hours::read_directory(data).map_err(|e| {
        if e.is::<Updating>() {
            "needs the brain daemon started once"
        } else if e.is::<Newer>() {
            "needs a newer brain: update it"
        } else {
            "cannot read the client records"
        }
    })?;
    Ok(directory
        .clients
        .into_iter()
        .map(|client| Record {
            projects: directory
                .projects
                .iter()
                .filter(|project| project.client_id == client.id)
                .map(|project| project.name.clone())
                .collect(),
            name: client.name,
            domains: client.domains,
            contacts: client.contacts,
        })
        .collect())
}
