//! Reading an export: a zip as the provider sends it, a folder it was unzipped into, or one loose
//! file. Only the files a parser asks for are read.

use std::io::Read;
use std::path::Path;

use anyhow::{Context, bail};

/// No single file in an export is read past this, whatever the zip says its size is.
const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

pub struct Found {
    /// Where the file is in the export, with `/` between folders on any machine.
    pub name: String,
    pub bytes: Vec<u8>,
}

fn read_capped(from: impl Read, what: &str) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let n = from.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if n as u64 > MAX_FILE {
        bail!("{what} is over {} GiB", MAX_FILE >> 30);
    }
    Ok(bytes)
}

/// Every file of the export at `path` that `wanted` accepts by its name in the export, in name
/// order, so the same export is always read the same way.
pub fn files(path: &Path, wanted: impl Fn(&str) -> bool) -> anyhow::Result<Vec<Found>> {
    let mut out = if path.is_dir() {
        let mut out = Vec::new();
        walk(path, path, &wanted, &mut out)?;
        out
    } else if is_zip(path)? {
        zipped(path, &wanted)?
    } else {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if wanted(&name) {
            let file =
                std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
            vec![Found {
                bytes: read_capped(file, &name)?,
                name,
            }]
        } else {
            Vec::new()
        }
    };
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn is_zip(path: &Path) -> anyhow::Result<bool> {
    let mut head = [0u8; 4];
    let mut file =
        std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let n = file.read(&mut head)?;
    Ok(n == 4 && head == *b"PK\x03\x04")
}

fn zipped(path: &Path, wanted: &impl Fn(&str) -> bool) -> anyhow::Result<Vec<Found>> {
    let file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("{} is not a zip brain can read", path.display()))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if !entry.is_file() {
            continue;
        }
        // Windows tools write `\` between folders.
        let name = entry.name()?.replace('\\', "/");
        if wanted(&name) {
            out.push(Found {
                bytes: read_capped(entry, &name)?,
                name,
            });
        }
    }
    Ok(out)
}

fn walk(
    root: &Path,
    dir: &Path,
    wanted: &impl Fn(&str) -> bool,
    out: &mut Vec<Found>,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        // A link may lead back up the tree.
        if kind.is_symlink() {
            continue;
        }
        if !kind.is_dir() && !kind.is_file() {
            continue;
        }
        if kind.is_dir() {
            walk(root, &path, wanted, out)?;
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let name = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if wanted(&name) {
                let file = std::fs::File::open(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                out.push(Found {
                    bytes: read_capped(file, &name)?,
                    name,
                });
            }
        }
    }
    Ok(())
}

/// The part of `name` after its last `/`.
pub fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The folder `name` is in: what comes before its last `/`.
pub fn folder(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(folder, _)| folder)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    fn put(root: &Path, rel: &str, bytes: &[u8]) {
        write_atomic(root, Path::new(rel), bytes, Privacy::Normal).unwrap();
    }

    /// A zip of `(name, bytes)` written to `dir`, for the parsers' tests.
    pub fn zip_of(dir: &Path, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        put(dir, "export.zip", &bytes);
        dir.join("export.zip")
    }

    #[test]
    fn a_zip_a_folder_and_a_loose_file_give_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let zip = zip_of(
            dir.path(),
            &[("a/conversations.json", b"[1]"), ("a/other.txt", b"x")],
        );
        let wanted = |n: &str| base(n) == "conversations.json";
        let from_zip = files(&zip, wanted).unwrap();
        assert_eq!(from_zip.len(), 1);
        assert_eq!(from_zip[0].name, "a/conversations.json");

        let unzipped = tempfile::tempdir().unwrap();
        let folder = unzipped.path();
        put(folder, "a/conversations.json", b"[1]");
        let from_folder = files(folder, wanted).unwrap();
        assert_eq!(from_folder[0].name, "a/conversations.json");
        assert_eq!(from_folder[0].bytes, from_zip[0].bytes);

        let loose = files(&folder.join("a/conversations.json"), wanted).unwrap();
        assert_eq!(loose[0].bytes, b"[1]");
    }

    #[test]
    fn windows_separators_in_a_zip_read_as_folders() {
        let dir = tempfile::tempdir().unwrap();
        let zip = zip_of(dir.path(), &[("a\\b.json", b"{}")]);
        let found = files(&zip, |_| true).unwrap();
        assert_eq!(found[0].name, "a/b.json");
    }

    #[test]
    fn a_missing_export_is_named() {
        let err = files(Path::new("/no/such/export.zip"), |_| true)
            .err()
            .unwrap();
        assert!(format!("{err:#}").contains("export.zip"));
    }
}
