//! The live check of the secret store: it stores, reads and forgets a made-up secret under a data
//! folder no install has. On a Mac it is signed as `Brain.app`'s main executable first.
//!
//! `keychain_probe` does a whole round. `keychain_probe keep` leaves the item, `read` reads it
//! (from the next build too), `read <seconds>` waits first, for a locked screen, and `forget`
//! takes it away.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};

const NAME: &str = "probe";
const SECRET: &[u8] = b"a made-up secret for the probe";

fn main() -> ExitCode {
    let dirs = Dirs::from_home(Path::new("/brain-keychain-probe"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [] => round(&dirs),
        ["keep"] => secret::store_in(Service::Team, &dirs, NAME, SECRET).map(|()| println!("kept")),
        ["read"] => read(&dirs, Some(SECRET)),
        ["read", seconds] => match seconds.parse() {
            Ok(seconds) => {
                std::thread::sleep(Duration::from_secs(seconds));
                read(&dirs, Some(SECRET))
            }
            Err(e) => Err(std::io::Error::other(e)),
        },
        ["forget"] => secret::forget_in(Service::Team, &dirs, NAME).map(|()| println!("forgotten")),
        _ => Err(std::io::Error::other("keep, read [seconds] or forget")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("failed: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Reads and says what is there, and fails when that is not `want`.
fn read(dirs: &Dirs, want: Option<&[u8]>) -> std::io::Result<()> {
    let held = secret::load_in(Service::Team, dirs, NAME)?;
    let held = held.as_ref().map(|held| held.as_slice());
    match held {
        Some(held) if held == SECRET => println!("read: the secret"),
        Some(_) => println!("read: something else"),
        None => println!("read: nothing"),
    }
    if held == want {
        Ok(())
    } else {
        Err(std::io::Error::other("not what was expected"))
    }
}

fn round(dirs: &Dirs) -> std::io::Result<()> {
    secret::forget_in(Service::Team, dirs, NAME)?;
    read(dirs, None)?;
    secret::store_in(Service::Team, dirs, NAME, b"an older one")?;
    secret::store_in(Service::Team, dirs, NAME, SECRET)?;
    read(dirs, Some(SECRET))?;
    secret::forget_in(Service::Team, dirs, NAME)?;
    read(dirs, None)
}
