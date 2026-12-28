use brain_whatsapp::detached;
use std::io::Write;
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
/// runtime can stop with a read still waiting.
#[test]
fn a_read_still_waiting_does_not_hold_the_runtime_open() {
    let (reader, mut held) = std::io::pipe().unwrap();
    held.write_all(b"x").unwrap();
    let (stopped, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            // One byte through, so whatever reads is running and back waiting.
            detached(reader).read_u8().await.unwrap();
        });
        drop(rt);
        stopped.send(()).unwrap();
    });
    assert!(
        done.recv_timeout(Duration::from_secs(10)).is_ok(),
        "the runtime waits for the read"
    );
}
