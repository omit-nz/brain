//! The app bundle a release may hold, checked before it is installed.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use super::{BUNDLE, Code};

/// Every file under `dir`, refusing a link anywhere: codesign follows a link, but the swap
/// installs the link itself.
fn files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let kind = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .file_type();
    if kind.is_symlink() {
        return Err(format!(
            "{} is not a plain file in the release",
            dir.display()
        ));
    }
    if !kind.is_dir() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        files(&entry.path(), out)?;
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

/// The code of the bundle in `release` that must be asked a requirement, when it holds one, then
/// the bundle itself. Code is anything in `Contents/MacOS` or `Contents/Frameworks`, and any
/// Mach-O wherever it is; each must be one brain ships, signed under its own identifier, since
/// the team signs other programs too. `codesign --deep` asks nested code no requirement, so each
/// is asked by itself.
pub(super) fn signed<'a>(
    release: &Path,
    code: &'a Code,
    main_name: &str,
    library: &str,
) -> Result<Vec<(PathBuf, &'a str)>, String> {
    let bundle = release.join(BUNDLE);
    if std::fs::symlink_metadata(&bundle).is_err() {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    files(&bundle, &mut all)?;
    let contents = bundle.join("Contents");
    let [programs, libraries] = ["MacOS", "Frameworks"].map(|d| contents.join(d));
    let main = programs.join(main_name);
    let shipped = [
        (programs.join("brain-tray"), code.tray.as_str()),
        (libraries.join(library), code.library.as_str()),
    ];
    let mut out = Vec::new();
    for file in all.into_iter().filter(|f| *f != main) {
        if !(file.starts_with(&programs) || file.starts_with(&libraries) || mach_o(&file)?) {
            continue;
        }
        let Some((_, requirement)) = shipped.iter().find(|(path, _)| *path == file) else {
            return Err(format!("{} is code brain does not ship", file.display()));
        };
        out.push((file, *requirement));
    }
    out.push((bundle, code.brain.as_str()));
    Ok(out)
}
