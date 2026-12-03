//! Handing this process over to another program.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Command;

/// Runs `program` with `args` in place of this process, so whoever started this one (an AI app
/// speaking MCP over stdin and stdout) talks to `program` directly. On Unix the process image is
/// replaced; elsewhere `program` runs as a child and this process exits with its code. Returns
/// only when `program` could not be started.
pub fn replace(program: &Path, args: &[OsString]) -> io::Error {
    replace_with(program, args, &[])
}

/// `program` as `replace_with` would run it, for a caller that wants to hear back.
pub fn with_env(program: &Path, envs: &[(&str, Option<OsString>)]) -> Command {
    let mut command = Command::new(program);
    for (key, value) in envs {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    command
}

/// `replace`, with `envs` laid over the environment `program` inherits: each is set, or taken out
/// where its value is `None`.
pub fn replace_with(
    program: &Path,
    args: &[OsString],
    envs: &[(&str, Option<OsString>)],
) -> io::Error {
    let mut command = with_env(program, envs);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.exec()
    }
    #[cfg(not(unix))]
    {
        match command.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) => e,
        }
    }
}
