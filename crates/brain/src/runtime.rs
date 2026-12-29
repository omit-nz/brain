//! The environment ll-core reads, set once before anything else runs.

use std::path::Path;

use brain::update::runtime_name;
use brain_platform::dirs::Dirs;

/// Points ll-core at brain's model folder and, when an install ships ONNX Runtime with the binary
/// (in `lib/` beside it, or in the app bundle's `Frameworks`), at that library. With none named
/// there is none: brain never downloads one.
pub fn prepare(dirs: &Dirs) {
    // macOS reports the path it was started by, so a run through ~/.local/bin/brain names the
    // link; the release folder is where the link points.
    let bundled = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .map(|dir| match dir.parent() {
            Some(contents) if dir.ends_with("Contents/MacOS") && in_app(contents) => {
                contents.join("Frameworks")
            }
            _ => dir.join("lib"),
        })
        .map(|libs| libs.join(runtime_name()))
        .filter(|lib| lib.is_file());
    // SAFETY: `main` calls this before any thread exists, and `set_var` is unsound only while
    // another thread reads the environment.
    unsafe {
        std::env::set_var("LL_MODELS_DIR", &dirs.models);
        if let Some(lib) = &bundled {
            std::env::set_var("ORT_DYLIB_PATH", lib);
        }
    }
}

/// Whether `contents` is an app bundle's `Contents`: a folder of that name could sit anywhere, and
/// only a bundle's is laid out by a release.
fn in_app(contents: &Path) -> bool {
    contents
        .parent()
        .and_then(Path::extension)
        .is_some_and(|ext| ext == "app")
}

/// `brain mcp --home <dir>` and `brain hook ... --home <dir>`: an app that starts either without
/// the variables of the person's shell still gets the brain it was connected to. Set as the
/// variable, so everything that reads it agrees.
pub fn home_from_args() {
    let mut args = std::env::args_os().skip(1);
    if !args
        .next()
        .is_some_and(|first| first == "mcp" || first == "hook")
    {
        return;
    }
    while let Some(arg) = args.next() {
        let home = if arg == "--home" {
            args.next()
        } else {
            arg.to_str()
                .and_then(|arg| arg.strip_prefix("--home="))
                .map(Into::into)
        };
        if let Some(home) = home {
            // SAFETY: `main` calls this before any thread exists, as it does `prepare`.
            unsafe { std::env::set_var("BRAIN_HOME", home) };
            return;
        }
    }
}
