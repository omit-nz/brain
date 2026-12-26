//! The tray's process. With no console on Windows: it starts at login and shows an icon only.
#![windows_subsystem = "windows"]

use std::process::ExitCode;
use std::time::Duration;

use brain_platform::dirs::Dirs;
use brain_platform::gui;
use brain_tray::{Controller, Ended, Installed, LIMIT, Tray, start};

const HOST_CHECK: Duration = Duration::from_secs(5);

fn run() -> anyhow::Result<Ended> {
    let lock = Dirs::resolve()?.data.join(brain_platform::TRAY_LOCK);
    // `brain` is beside the program itself, not beside a link to it.
    let brain = std::env::current_exe()?
        .canonicalize()?
        .with_file_name(format!("brain{}", std::env::consts::EXE_SUFFIX));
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
/// Anything else is refused: a tray that skipped it would run on a folder nobody named.
fn take_brain_home() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match &args[..] {
        [] => {}
        // SAFETY: no other thread is running yet.
        [flag, home] if flag == "--brain-home" => unsafe {
            std::env::set_var("BRAIN_HOME", home);
        },
        _ => anyhow::bail!("it takes --brain-home and a folder, or nothing, not {args:?}"),
    }
    Ok(())
}

fn main() -> ExitCode {
    match take_brain_home().and_then(|()| run()) {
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
