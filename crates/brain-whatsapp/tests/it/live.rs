use brain_whatsapp_wire::line::{decode, encode};
use brain_whatsapp_wire::proto::{Command, ConnState, Envelope, Event};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

/// Against your own linked device: `WHATSAPP_LIVE=1 WHATSAPP_DATA_DIR=<brain's data dir>`,
/// with brain quit first (the helper exits 2 while brain holds the directory). It runs on brain's
/// own session and spool, never a copy: what the phone delivers lands in that spool, nothing is
/// acked, and brain stores it on its next run.
#[test]
#[ignore = "needs a paired device: WHATSAPP_LIVE=1"]
fn live_pairing_reports_state() {
    if std::env::var("WHATSAPP_LIVE").as_deref() != Ok("1") {
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var("WHATSAPP_DATA_DIR").unwrap());
    let mut helper = Process::new(env!("CARGO_BIN_EXE_brain-whatsapp"))
        .arg("--data-dir")
        .arg(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = helper.stdin.take().unwrap();
    stdin
        .write_all(&encode(&Command::Hello { acked: 0 }))
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let stdout = helper.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).split(b'\n') {
            let Ok(mut line) = line else { break };
            line.push(b'\n');
            if let Ok(e) = decode::<Envelope>(&line) {
                let _ = tx.send(e);
            }
        }
    });
    let start = Instant::now();
    let mut connected = false;
    while let Some(left) = Duration::from_secs(60).checked_sub(start.elapsed()) {
        match rx.recv_timeout(left) {
            Ok(Envelope {
                event:
                    Event::State {
                        state: ConnState::Connected,
                    },
                ..
            }) => {
                connected = true;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    drop(stdin);
    let status = helper.wait().unwrap();
    assert_ne!(
        status.code(),
        Some(2),
        "quit brain first: it holds the data directory"
    );
    assert!(connected, "the helper reported connected within 60 s");
}
