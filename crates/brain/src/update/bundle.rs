//! The app bundle a release may hold, checked before it is installed.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use super::{BUNDLE, Code, IDENTIFIER};

/// Whether anything is at `path`, not following a link. Only "not found" says no: any other
/// failure would leave what is there unchecked.
pub(super) fn there(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Every file under `dir`. What is neither a plain file nor a folder is refused: codesign follows
/// a link, but the swap installs the link itself, and reading a pipe never ends.
fn files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let kind = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .file_type();
    if kind.is_dir() {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            files(&entry.path(), out)?;
        }
    } else if kind.is_file() {
        out.push(dir.to_path_buf());
    } else {
        return Err(format!(
            "{} is not a plain file in the release",
            dir.display()
        ));
    }
    Ok(())
}

/// The starts of a Mach-O file, thin or universal, in either byte order.
const MACH_O: [[u8; 4]; 6] = [
    [0xfe, 0xed, 0xfa, 0xce],
    [0xfe, 0xed, 0xfa, 0xcf],
    [0xce, 0xfa, 0xed, 0xfe],
    [0xcf, 0xfa, 0xed, 0xfe],
    [0xca, 0xfe, 0xba, 0xbe],
    [0xca, 0xfe, 0xba, 0xbf],
];

fn mach_o(file: &Path) -> Result<bool, String> {
    let mut start = [0; 4];
    match std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut start)) {
        Ok(()) => Ok(MACH_O.contains(&start)),
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// The requirement of code brain does not know by name, which a later release may add: the
/// team's signature, asked by the identifier the file carries, which must be one of this app's.
/// An installed brain cannot be taught a new name, so it takes such code by its signature.
fn later(file: &Path, team: &str) -> Result<String, String> {
    let refused = |why: String| format!("{} is code brain does not ship: {why}", file.display());
    let id = brain_platform::codesign::identifier(file).map_err(refused)?;
    // It goes into a requirement, where a quote would end it and an `or` would pass anything.
    let plain = id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let ours = id
        .strip_prefix(IDENTIFIER)
        .is_some_and(|rest| rest.starts_with('.'));
    if !(plain && ours) {
        return Err(refused(format!("it is signed as {id:?}")));
    }
    Ok(format!(r#"identifier "{id}" and {team}"#))
}

/// The code of the bundle in `release` that must be asked a requirement, when it holds one, then
/// the bundle itself. Code is anything in `Contents/MacOS` or `Contents/Frameworks`, and any
/// Mach-O wherever it is. What brain ships by name is asked its own identifier, since the team
/// signs other programs too, and anything else one of this app's. `codesign --deep` asks nested
/// code no requirement, so each is asked by itself.
pub(super) fn signed(
    release: &Path,
    code: &Code,
    main_name: &str,
    library: &str,
) -> Result<Vec<(PathBuf, String)>, String> {
    let bundle = release.join(BUNDLE);
    if !there(&bundle)? {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    files(&bundle, &mut all)?;
    let contents = bundle.join("Contents");
    let [programs, libraries] = ["MacOS", "Frameworks"].map(|d| contents.join(d));
    let main = programs.join(main_name);
    let shipped = [
        (programs.join("brain-tray"), &code.tray),
        (libraries.join(library), &code.library),
    ];
    let mut out = Vec::new();
    for file in all.into_iter().filter(|f| *f != main) {
        if !(file.starts_with(&programs) || file.starts_with(&libraries) || mach_o(&file)?) {
            continue;
        }
        let requirement = match shipped.iter().find(|(path, _)| *path == file) {
            Some((_, requirement)) => (*requirement).clone(),
            None => later(&file, &code.team)?,
        };
        out.push((file, requirement));
    }
    out.push((bundle, code.brain.clone()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only "not there" means no bundle: a lookup that fails any other way checks nothing, so it
    /// refuses. A NUL byte is a path every system fails to look up.
    #[test]
    fn a_bundle_that_cannot_be_looked_up_is_refused() {
        let none = String::new;
        let code = Code {
            brain: none(),
            runtime: none(),
            tray: none(),
            library: none(),
            team: none(),
        };
        assert!(signed(Path::new("release\0"), &code, "brain", "library").is_err());
        let empty = signed(Path::new("no release here"), &code, "brain", "library");
        assert!(empty.is_ok_and(|asked| asked.is_empty()));
        // The tray beside the bundle is looked up the same way, before anything else is asked.
        let said = crate::update::meets(Path::new("release\0"), &code).unwrap_err();
        assert!(said.to_string().contains("brain-tray"), "{said}");
    }
}
