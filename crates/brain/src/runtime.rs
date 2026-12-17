//! The environment ll-core reads, set once before anything else runs.

use std::path::Path;

use brain::update::runtime_name;
use brain_platform::dirs::Dirs;

/// Points ll-core at brain's model folder and, when an install ships ONNX Runtime in `lib/` beside
/// the binary, at that library. ll-core is never asked to find the runtime: it downloads one
/// whenever it reads the variable as unset.
pub fn prepare(dirs: &Dirs) -> anyhow::Result<()> {
    // macOS reports the path it was started by, so a run through ~/.local/bin/brain names the
    // link; the release folder is where the link points.
    let bundled = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .map(|dir| dir.join("lib").join(runtime_name()))
        .filter(|lib| lib.is_file());
    // SAFETY: `main` calls this first, before any thread exists, and `set_var` is unsound only
    // while another thread reads the environment.
    unsafe {
        std::env::set_var("LL_MODELS_DIR", &dirs.models);
        if let Some(lib) = &bundled {
            std::env::set_var("ORT_DYLIB_PATH", lib);
        }
    }
    Ok(())
}
