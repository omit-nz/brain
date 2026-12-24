//! Being asked to stop, whichever way the system says it.

use std::future::Future;
use std::io;

/// Resolves once this process is asked to stop: Ctrl-C, SIGTERM or a closed terminal (SIGHUP),
/// and on Windows Ctrl-C, Ctrl-Break, a closed console, a sign-out or a shutdown. The system no
/// longer ends the process for any of them once this returns, so what must happen first can;
/// Windows still ends it a few seconds after its console closes. Called within a tokio runtime
/// that has its IO driver on.
#[cfg(unix)]
pub fn asked() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut ctrl_c = signal(SignalKind::interrupt())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut closed = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = ctrl_c.recv() => {}
            _ = term.recv() => {}
            _ = closed.recv() => {}
        }
    })
}

/// The Windows side of the above.
#[cfg(windows)]
pub fn asked() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::windows;
    let mut ctrl_c = windows::ctrl_c()?;
    let mut ctrl_break = windows::ctrl_break()?;
    let mut closed = windows::ctrl_close()?;
    let mut sign_out = windows::ctrl_logoff()?;
    let mut shutdown = windows::ctrl_shutdown()?;
    Ok(async move {
        tokio::select! {
            _ = ctrl_c.recv() => {}
            _ = ctrl_break.recv() => {}
            _ = closed.recv() => {}
            _ = sign_out.recv() => {}
            _ = shutdown.recv() => {}
        }
    })
}
