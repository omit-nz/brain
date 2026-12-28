use brain_whatsapp::{detached, run_to_end};
use std::io::{self, Read, Write};
use std::time::Duration;
use tokio::io::AsyncReadExt;

#[tokio::test]
async fn bytes_arrive_in_order_and_then_the_end() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    let mut stdin = detached(reader);
    writer.write_all(b"one\ntwo\n").unwrap();
    drop(writer);
    let mut got = String::new();
    stdin.read_to_string(&mut got).await.unwrap();
    assert_eq!(got, "one\ntwo\n");
}

/// brain holds the pipe while the helper runs, so an ended session is deleted only if the
/// runtime can stop with a read still waiting. A failure here never returns.
#[test]
fn a_read_still_waiting_does_not_hold_the_runtime_open() {
    let (reader, mut held) = io::pipe().unwrap();
    held.write_all(b"x").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // One byte through, so whatever reads is running and back waiting.
        detached(reader).read_u8().await.unwrap();
    });
    drop(rt);
}

/// A download runs on the runtime's blocking threads with no time limit, so leaving must not
/// wait for one that never ends. A failure here never returns.
#[test]
fn leaving_does_not_wait_for_a_blocking_task_that_never_ends() {
    let (mut reader, _held) = io::pipe().unwrap();
    let (running, started) = tokio::sync::oneshot::channel();
    let got = run_to_end(Duration::ZERO, async {
        tokio::task::spawn_blocking(move || {
            let _ = running.send(());
            let _ = reader.read(&mut [0]);
        });
        started.await.is_ok()
    });
    assert!(got.unwrap());
}

/// A signal can break a read off, and the next one carries on.
#[tokio::test]
async fn an_interrupted_read_is_tried_again() {
    struct Interrupted(bool);
    impl Read for Interrupted {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.0, true) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            buf[0] = b'x';
            Ok(1)
        }
    }
    assert_eq!(detached(Interrupted(false)).read_u8().await.unwrap(), b'x');
}
