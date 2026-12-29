//! The desktop id a process was started under, as its cgroup says it.

use std::fs;
use std::io;
use std::path::Path;

/// The desktop id of the process whose `/proc` folder is `process`: `None` where its cgroup
/// names no app's unit, an error where the cgroup can't be read.
pub(super) fn started_as(process: &Path) -> io::Result<Option<String>> {
    let cgroup = fs::read_to_string(process.join("cgroup"))?;
    Ok(cgroup.lines().find_map(desktop_id))
}

/// The name of the command the process in `process` runs, as its `comm` says it.
pub(super) fn command(process: &Path) -> Option<String> {
    let name = fs::read_to_string(process.join("comm")).ok()?;
    let name = name.trim_end_matches('\n');
    (!name.is_empty()).then(|| name.to_owned())
}

/// The name of the file the process in `process` runs, which it can't rename as it can its
/// `comm`; an update that replaced the file leaves the kernel's mark after it.
pub(super) fn program(process: &Path) -> Option<String> {
    let file = fs::read_link(process.join("exe")).ok()?;
    let name = file.file_name()?.to_str()?;
    Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
}

/// The desktop id in one line of `/proc/<pid>/cgroup`, where a desktop that starts its apps
/// the systemd way puts each in a unit of its own: `app-<launcher>-<id>-<random>.scope` or
/// `app-<launcher>-<id>@<random>.service`, the launcher optional and a dash in the id
/// written `\x2d`.
fn desktop_id(line: &str) -> Option<String> {
    let unit = line.rsplit('/').next()?.strip_prefix("app-")?;
    let parts: Vec<&str> = if let Some(scope) = unit.strip_suffix(".scope") {
        let mut parts: Vec<&str> = scope.split('-').collect();
        // The random part a scope ends in.
        parts.pop();
        parts
    } else {
        let service = unit.strip_suffix(".service")?;
        let service = service.split_once('@').map_or(service, |(id, _)| id);
        service.split('-').collect()
    };
    let id = parts.last()?.replace("\\x2d", "-");
    (!id.is_empty()).then_some(id)
}
