//! stdin on a thread of its own. brain holds the pipe for as long as the helper runs, and a
//! runtime stops only once its own blocking reads have returned, so a read on the runtime would
//! keep an ended session from being deleted.

use std::io::Read;
use tokio::io::{AsyncWriteExt, DuplexStream};

/// `source` as an async reader whose pending read the runtime doesn't wait for. A read that
/// fails ends the stream, as its end does. Call it inside a runtime.
pub fn detached(mut source: impl Read + Send + 'static) -> DuplexStream {
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n @ 1..) = source.read(&mut buf) {
            if runtime.block_on(far.write_all(&buf[..n])).is_err() {
                break;
            }
        }
    });
    near
}
