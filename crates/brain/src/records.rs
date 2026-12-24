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

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    #[test]
    fn a_record_holds_its_own_projects_alone() {
        let dir = tempfile::tempdir().unwrap();
        let marker = Path::new(brain_index::files::BRAIN_MADE);
        write_atomic(dir.path(), marker, b"", Privacy::Private).unwrap();
        let store = dir.path().join(brain_index::files::BRAIN);
        let steps = brain_hours::BRAIN_HOURS_MIGRATIONS;
        drop(brain_index::db::open(&store, steps, brain_index::db::Durability::Full).unwrap());
        let hours = brain_hours::Hours::open(dir.path()).unwrap();
        for (id, name, project) in [
            ("quillon", "Quillon", "Bluefin"),
            ("zorblat", "Zorblat", "Larkspur"),
        ] {
            hours
                .client_add(&brain_hours::Client {
                    id: id.into(),
                    name: name.into(),
                    active: true,
                })
                .unwrap();
            hours.project_add(project, id, project).unwrap();
        }
        drop(hours);
        let read = records(dir.path()).unwrap();
        let held: Vec<_> = read
            .iter()
            .map(|r| (r.name.as_str(), r.projects.join(",")))
            .collect();
        assert_eq!(
            held,
            [
                ("Quillon", "Bluefin".into()),
                ("Zorblat", "Larkspur".into())
            ]
        );
    }
}
