//! The login item calls against a stub of the system's tool that answers as each test needs.

use std::fs;
use std::path::{Path, PathBuf};

use brain_platform::service::{Item, Service};

/// A tool that adds each call's arguments as a line to `calls`, then runs `body`: a batch file on
/// Windows, a shell script elsewhere. `body` finds its own files in the folder it runs from.
struct Stub {
    dir: tempfile::TempDir,
}

impl Stub {
    fn new(body: &str) -> Stub {
        let stub = Stub {
            dir: tempfile::tempdir().unwrap(),
        };
        stub.answers(body);
        stub
    }

    fn answers(&self, body: &str) {
        let script = self.program();
        #[cfg(windows)]
        fs::write(
            &script,
            format!("@echo off\r\ncd /d \"%~dp0\"\r\necho %*>>calls\r\n{body}\r\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let text = format!("#!/bin/sh\ncd \"${{0%/*}}\"\necho \"$*\" >> calls\n{body}\n");
            fs::write(&script, text).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn program(&self) -> PathBuf {
        let name = if cfg!(windows) { "stub.cmd" } else { "stub" };
        self.dir.path().join(name)
    }

    /// The person's own login items, kept in the stub's folder.
    fn items(&self) -> Service {
        Service {
            program: self.program(),
            home: self.dir.path().join("home"),
            brain_home: None,
        }
    }

    /// The calls since the last time this was asked.
    fn calls(&self) -> Vec<String> {
        let file = self.dir.path().join("calls");
        let calls = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(&file);
        calls.lines().map(|l| l.trim_end().to_string()).collect()
    }

    fn start(&self, item: Item) -> std::io::Result<()> {
        fs::create_dir_all(self.dir.path().join("home")).unwrap();
        self.items()
            .start(item, Path::new("brain"), Path::new("log"))
    }
}

/// Only "no such task" means there is nothing left to delete: a tool that is missing, refused or
/// broken leaves the task in place, and its file is what says whose it is.
#[cfg(windows)]
#[test]
fn a_task_that_cannot_be_deleted_keeps_its_file() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    let file = stub.items().home.join(".brain/tasks/brain.xml");

    // Access denied, then a scheduler service that does not answer.
    for code in ["-2147024891", "-2147023174"] {
        stub.answers(&format!("echo refused>&2\r\nexit /b {code}"));
        let said = stub.items().stop(Item::Daemon).unwrap_err().to_string();
        assert!(said.contains("refused"), "{said}");
        assert!(file.is_file(), "{code}");
    }

    let mut missing = stub.items();
    missing.program = stub.dir.path().join("no-schtasks.exe");
    assert!(missing.stop(Item::Daemon).is_err());
    assert!(file.is_file());

    stub.answers(
        "if not \"%1\"==\"/query\" exit /b 1\r\necho %*|findstr /c:\"/hresult\">nul && exit /b -2147024894\r\nexit /b 1",
    );
    stub.calls();
    stub.items().stop(Item::Daemon).unwrap();
    assert!(stub.calls().contains(&"/delete /tn brain /f".to_string()));
    assert!(!file.exists());
}
