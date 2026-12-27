//! The environment ll-core reads, set once before anything else runs.

use std::path::Path;

use brain::update::runtime_name;
use brain_platform::dirs::Dirs;

/// Points ll-core at brain's model folder and, when an install ships ONNX Runtime in `lib/` beside
/// the binary, at that library. With none named there is none: brain never downloads one.
pub fn prepare(dirs: &Dirs) {
    // macOS reports the path it was started by, so a run through ~/.local/bin/brain names the
    // link; the release folder is where the link points.
    let bundled = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .map(|dir| dir.join("lib").join(runtime_name()))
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

/// `brain mcp --home <dir>`: an app that starts a server without its entry's variables still gets
/// the brain it was connected to. Set as the variable, so everything that reads it agrees.
pub fn home_from_args() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|first| first != "mcp") || !args.any(|arg| arg == "--home") {
        return;
    }
    if let Some(home) = args.next() {
        // SAFETY: `main` calls this before any thread exists, as it does `prepare`.
        unsafe { std::env::set_var("BRAIN_HOME", home) };
    }
}
