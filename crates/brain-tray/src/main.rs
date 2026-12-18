//! The tray's process. With no console on Windows: it starts at login and shows an icon only.
#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::{gui, process};
use brain_tray::{Brain, Controller, Ended, Tray, start};

const HOST_CHECK: Duration = Duration::from_secs(5);

/// The `brain` installed beside this program.
struct Installed(PathBuf);

impl Brain for Installed {
    fn run(&self, args: &[String]) -> Option<String> {
        let out = process::no_window(&mut Command::new(&self.0))
            .args(args)
            .stdin(Stdio::null())
            .output();
        match out {
            Ok(out) if out.status.success() => Some(String::from_utf8_lossy(&out.stdout).into()),
            Ok(out) => {
                eprint!("{}", String::from_utf8_lossy(&out.stderr));
                None
            }
            Err(e) => {
                eprintln!("{}: {e}", self.0.display());
                None
            }
        }
    }

    fn delete_too(&self) -> bool {
        let ask = Ask::Confirm {
            title: "Turn off screen context",
            text: "Delete everything brain recorded from your screen too?",
            yes: "Delete it all",
        };
        dialog::can_ask() && matches!(dialog::ask(&ask), Ok(Answer::Yes))
    }
}

fn run() -> anyhow::Result<Ended> {
    let lock = Dirs::resolve()?.data.join(brain_index::files::TRAY_LOCK);
    let brain =
        std::env::current_exe()?.with_file_name(format!("brain{}", std::env::consts::EXE_SUFFIX));
    start(&lock, gui::host_present, || {
        let controller = Controller::new(Installed(brain));
        let mut tray = Tray::new(controller, gui::host_present, HOST_CHECK);
        let menu = tray.menu().to_vec();
        gui::run(&menu, &mut tray)?;
        Ok(tray.ended())
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(Ended::NoHost) => {
            eprintln!("no tray to show brain's icon in, so screen context cannot record");
            ExitCode::FAILURE
        }
        Ok(Ended::Another | Ended::Quit) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("brain-tray: {e:#}");
            ExitCode::FAILURE
        }
    }
}
