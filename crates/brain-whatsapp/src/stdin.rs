//! stdin on a thread of its own. brain holds the pipe for as long as the helper runs, and a
//! runtime stops only once its own blocking reads have returned, so a read on the runtime would
//! keep an ended session from being deleted.

use std::io::{ErrorKind, Read};
use tokio::io::{AsyncWriteExt, DuplexStream};

/// `source` as an async reader whose pending read the runtime doesn't wait for. A read that
/// fails ends the stream, as its end does. Call it inside a runtime.
pub fn detached(mut source: impl Read + Send + 'static) -> DuplexStream {
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let mut buf = [0; 8192];
        loop {
            match source.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if runtime.block_on(far.write_all(&buf[..n])).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    log::warn!("stdin could not be read");
                    break;
                }
            }
        }
    });
    near
}
