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
