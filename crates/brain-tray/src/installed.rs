//! Running the `brain` installed beside the tray.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use brain_platform::process;

use crate::Brain;

/// How long a command may take before it is stopped.
pub const LIMIT: Duration = Duration::from_secs(30);
/// The same for a command that opens a window, which gives up after 300 seconds itself.
const ASKING: Duration = Duration::from_secs(360);
/// How long to read on after the exit, when something the command started still holds the output.
const TRAILING: Duration = Duration::from_secs(1);

/// The most kept of one command's output, near enough: a writer may never pause.
const MOST: usize = 1 << 20;

/// What is sent until `end` and had been by then, up to `MOST`.
pub fn trailing(said: &mpsc::Receiver<Vec<u8>>, end: Instant) -> Vec<u8> {
    let left = || end.checked_duration_since(Instant::now());
    let read = std::iter::from_fn(|| said.recv_timeout(left()?).ok());
    let mut out = Vec::new();
    for chunk in read.chain(said.try_iter()) {
        out.extend(chunk);
        if out.len() >= MOST {
            break;
        }
    }
    out
}

/// The `brain` at `program`, each command stopped after `limit`.
pub struct Installed {
    pub program: PathBuf,
    pub limit: Duration,
}

impl Brain for Installed {
    fn run(&self, args: &[String]) -> Option<String> {
        let line = args.join(" ");
        let asks = ["screen on", "screen off", "uninstall"].contains(&line.as_str());
        let limit = if asks { ASKING } else { self.limit };
        let mut child = process::no_window(&mut Command::new(&self.program))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .inspect_err(|e| eprintln!("{}: {e}", self.program.display()))
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let (say, said) = mpsc::channel();
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            let (mut say, mut sent) = (Some(say), 0);
            // Read to the end even once nobody listens: what still holds the output may write.
            while let Ok(read @ 1..) = stdout.read(&mut chunk) {
                if let Some(to) = &say {
                    let _ = to.send(chunk[..read].to_vec());
                    sent += read;
                    if sent >= MOST {
                        say = None;
                    }
                }
            }
        });
        let end = Instant::now() + limit;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    eprintln!("brain {line} did not finish");
                    return None;
                }
            }
        };
        status.success().then_some(())?;
        let out = trailing(&said, Instant::now() + TRAILING);
        Some(String::from_utf8_lossy(&out).into())
    }
}
