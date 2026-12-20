//! The tray's process. With no console on Windows: it starts at login and shows an icon only.
#![windows_subsystem = "windows"]

use std::process::ExitCode;
use std::time::Duration;

use brain_platform::dirs::Dirs;
use brain_platform::gui;
use brain_tray::{Controller, Ended, Installed, LIMIT, Tray, start};

const HOST_CHECK: Duration = Duration::from_secs(5);

fn run() -> anyhow::Result<Ended> {
    let lock = Dirs::resolve()?.data.join(brain_index::files::TRAY_LOCK);
    let brain =
        std::env::current_exe()?.with_file_name(format!("brain{}", std::env::consts::EXE_SUFFIX));
    start(&lock, gui::host_present, || {
        let controller = Controller::new(Installed {
            program: brain,
            limit: LIMIT,
        });
        let mut tray = Tray::new(controller, gui::host_present, HOST_CHECK);
        let menu = tray.menu().to_vec();
        gui::run(&menu, &mut tray)?;
        Ok(tray.ended())
    })
}

/// The Windows login task carries no environment, so it names brain's folder in an argument.
fn take_brain_home() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "--brain-home")
        && let Some(home) = args.next()
    {
        // SAFETY: no other thread is running yet.
        unsafe { std::env::set_var("BRAIN_HOME", home) };
    }
}

fn main() -> ExitCode {
    take_brain_home();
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
