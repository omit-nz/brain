//! The X11 backend: the window in front from the root window's `_NET_ACTIVE_WINDOW`, which a
//! window manager keeps, its process from the server's X-Resource extension, and idle from the
//! server's screensaver clock. It reads a window's names and ids, never what it shows. A
//! client that holds the server grabbed stalls every other, so each read ends by a deadline and
//! a read past it gates the window.

use std::cell::{Cell, Ref, RefCell};
use std::ffi::OsStr;
use std::io::{self, IoSlice};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::properties::WmClass;
use x11rb::protocol::res::{self, ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::screensaver::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, GetPropertyReply, Window};
use x11rb::reexports::x11rb_protocol::parse_display::{ConnectAddress, parse_display};
use x11rb::reexports::x11rb_protocol::xauth::get_auth;
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

use super::{Backend, Front, TIMEOUT, cgroup, private_unknown};
use crate::screen::{Frontmost, Os, app_kind};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
        UTF8_STRING,
    }
}

/// The most of a title read, in the 4-byte units a property is asked for in.
const TITLE_UNITS: u32 = 256;

/// The X server `display` names, read for the window in front and idle.
pub struct X11 {
    display: String,
    /// The connection, made again by the next read after one fails, whether that read is of
    /// idle or of the window in front.
    server: RefCell<Option<Server>>,
    /// Idle's connect failed, so the read of the window in front after it does not try again:
    /// a sample asks idle first, and a server that is down costs the sample one deadline.
    failed: Cell<bool>,
}

impl X11 {
    /// The server `display` names, or `None` when it can't be reached within [`TIMEOUT`].
    pub fn connect(display: &OsStr) -> Option<X11> {
        let display = display.to_str()?.to_owned();
        let server = Server::connect(&display, Instant::now() + TIMEOUT)?;
        Some(X11 {
            display,
            server: RefCell::new(Some(server)),
            failed: Cell::new(false),
        })
    }

    /// Whether the next read connects again: there is no connection, or the last read on it
    /// failed.
    fn unconnected(&self) -> bool {
        self.server.borrow().as_ref().is_none_or(|s| s.broken.get())
    }

    /// The connection, with its reads due by [`TIMEOUT`] from now, unless the last read on it
    /// failed; then a new one. Idle and the window in front both come through here, so a
    /// failed read is retried at the next sample whichever the sample asks first.
    fn server(&self) -> Option<Ref<'_, Server>> {
        let deadline = Instant::now() + TIMEOUT;
        if self.unconnected() {
            *self.server.borrow_mut() = Server::connect(&self.display, deadline);
        }
        let server = Ref::filter_map(self.server.borrow(), Option::as_ref).ok()?;
        server.conn.stream().deadline.set(deadline);
        server.drain();
        Some(server)
    }
}

impl Backend for X11 {
    /// `None` too when a read of the window failed, even one of its title only: what the
    /// window was could not be read whole, so it is gated. And `None` with no connect when
    /// idle's connect just failed, as it does in a sample whose server is down.
    fn front(&mut self) -> Option<Front> {
        if self.failed.replace(false) && self.unconnected() {
            return None;
        }
        let server = self.server()?;
        server.front()
    }

    /// `None` when the server has no screensaver extension, or the read failed.
    fn idle_secs(&self) -> Option<u64> {
        let connects = self.unconnected();
        let server = self.server();
        self.failed.set(connects && server.is_none());
        let server = server?;
        if !server.screensaver {
            return None;
        }
        let asked = server.ok(server.conn.screensaver_query_info(server.root))?;
        let info = server.ok(asked.reply())?;
        Some(u64::from(info.ms_since_user_input) / 1000)
    }
}

struct Server {
    conn: RustConnection<Timed>,
    root: Window,
    atoms: Atoms,
    screensaver: bool,
    /// Whether the server says which process each of its clients is.
    x_resource: bool,
    /// The connection failed or timed out, so what it reads next may answer an older request.
    broken: Cell<bool>,
}

impl Server {
    fn connect(display: &str, deadline: Instant) -> Option<Server> {
        let (conn, screen) = open(display, deadline)?;
        let root = conn.setup().roots.get(screen)?.root;
        let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
        // x11rb's `extension_information` never returns from an error to its question, so each
        // is asked here first.
        for name in [screensaver::X11_EXTENSION_NAME, res::X11_EXTENSION_NAME] {
            conn.query_extension(name.as_bytes()).ok()?.reply().ok()?;
        }
        let name = screensaver::X11_EXTENSION_NAME;
        let screensaver = conn.extension_information(name).ok()?.is_some();
        let name = res::X11_EXTENSION_NAME;
        // Asking which process a client is came in 1.2 of the extension.
        let x_resource = conn.extension_information(name).ok()?.is_some() && {
            let had = conn.res_query_version(1, 2).ok()?.reply().ok()?;
            (had.server_major, had.server_minor) >= (1, 2)
        };
        Some(Server {
            conn,
            root,
            atoms,
            screensaver,
            x_resource,
            broken: Cell::new(false),
        })
    }

    /// The value of `r`; an error of the connection, not of the request, marks it broken. A
    /// reply that does not parse, as a `WM_CLASS` of another type, was read whole, so the
    /// connection stands.
    fn ok<T, E: Into<ReplyError>>(&self, r: Result<T, E>) -> Option<T> {
        r.map_err(|e| {
            if let ReplyError::ConnectionError(e) = e.into()
                && !matches!(e, ConnectionError::ParseError(_))
            {
                self.broken.set(true);
            }
        })
        .ok()
    }

    /// Takes the events off the connection. The server sends some, such as `MappingNotify`, to
    /// every client whether it asked or not, and x11rb queues each until it is taken.
    fn drain(&self) {
        while self.ok(self.conn.poll_for_event()).flatten().is_some() {}
    }

    /// The window in front, its app and title. `None` when no window is active, or when its
    /// process or app can't be told, so it is gated.
    fn front(&self) -> Option<Front> {
        let (conn, atoms) = (&self.conn, &self.atoms);
        let active = conn.get_property(
            false,
            self.root,
            atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            0,
            1,
        );
        let window = self.ok(self.ok(active)?.reply())?.value32()?.next()?;
        if window == 0 {
            return None;
        }
        // Every question is asked before any answer is waited for: one round trip.
        let told = conn.get_property(false, window, atoms._NET_WM_PID, AtomEnum::CARDINAL, 0, 1);
        // The pid the server reads off the client's own socket, where it can: `_NET_WM_PID` is
        // what the client says, which from a sandbox or over ssh is no pid on this host.
        let client = [ClientIdSpec {
            client: window,
            mask: ClientIdMask::LOCAL_CLIENT_PID,
        }];
        let seen = self.x_resource.then(|| conn.res_query_client_ids(&client));
        let class = WmClass::get(conn, window);
        let utf8 = (atoms._NET_WM_NAME, atoms.UTF8_STRING);
        let title = conn.get_property(false, window, utf8.0, utf8.1, 0, TITLE_UNITS);
        let (wm_name, any) = (AtomEnum::WM_NAME, AtomEnum::ANY);
        let old_title = conn.get_property(false, window, wm_name, any, 0, TITLE_UNITS);
        let (told, seen, class, title, old_title) = (
            self.ok(told),
            seen.map(|asked| self.ok(asked)),
            self.ok(class),
            self.ok(title),
            self.ok(old_title),
        );

        let pid = match seen {
            // A client the server has no pid for, as one from another host, is gated.
            Some(seen) => *self.ok(seen?.reply())?.ids.first()?.value.first()?,
            None => self.ok(told?.reply())?.value32()?.next()?,
        };
        let pid = i32::try_from(pid).ok().filter(|p| *p > 0)?;
        let class = self.ok(class?.reply())??;
        let process = Path::new("/proc").join(pid.to_string());
        let id = app_id(text(class.instance()), text(class.class()), &process)?;
        // A window with no title answers with an empty one, so an error is a failed read.
        let title = Some(text(&self.ok(title?.reply())?.value).to_owned());
        let old_title = old_name(&self.ok(old_title?.reply())?, atoms.UTF8_STRING);
        let title = [title, old_title]
            .into_iter()
            .flatten()
            .find(|t| !t.is_empty());
        Some(Front {
            app: Frontmost {
                bundle_id: id.clone(),
                name: id,
                pid,
            },
            window_id: Some(u64::from(window)),
            title,
        })
    }
}

/// The app's id: the half of its `WM_CLASS` that gates it; else, where the window is gated by
/// the command the process in the `/proc` folder `process` runs, that command's name, since a
/// program can be given any class; else the half the catalogue knows, the class first of two
/// alike; else the class. `None` where all that gates it is the desktop id the process was
/// started under: a child inherits it, so it can't name the window. `None` too where neither half
/// is known and the cgroup can't be read: the class is no stand in for the desktop id the
/// catalogue would gate the app by.
fn app_id(instance: &str, class: &str, process: &Path) -> Option<String> {
    let mut named = [class, instance].into_iter().filter(|id| !id.is_empty());
    let known = |id: &&str| app_kind(Os::Linux, id).is_some();
    if let Some(id) = named.clone().find(|id| gates(id)) {
        return Some(id.to_owned());
    }
    let command = [cgroup::command(process), cgroup::program(process)];
    if let Some(name) = command.into_iter().flatten().find(|name| gates(name)) {
        return Some(name);
    }
    if let Some(id) = named.clone().find(known) {
        return Some(id.to_owned());
    }
    let started = cgroup::started_as(process).ok()?;
    let class = named
        .next()
        .filter(|_| !started.is_some_and(|id| gates(&id)));
    class.map(str::to_owned)
}

/// Whether the catalogue gates this app's windows before the person has said anything: it is
/// off by default, or one that can't say a window is private.
fn gates(id: &str) -> bool {
    private_unknown(id) || app_kind(Os::Linux, id).is_some_and(|kind| !kind.on_by_default())
}

/// The UTF-8 in `bytes` up to the first byte that is not, as a title cut at its limit ends.
fn text(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(),
    }
}

/// `WM_NAME` by the type it was set with: UTF-8, or `STRING`'s Latin-1, each byte its own
/// character. Compound text, and any other type, reads as no title.
fn old_name(name: &GetPropertyReply, utf8: Atom) -> Option<String> {
    if name.type_ == utf8 {
        return Some(text(&name.value).to_owned());
    }
    (name.type_ == u32::from(AtomEnum::STRING))
        .then(|| name.value.iter().copied().map(char::from).collect())
}

/// A connection to the server `display` names, made by `deadline`, and its screen.
fn open(display: &str, deadline: Instant) -> Option<(RustConnection<Timed>, usize)> {
    let parsed = parse_display(Some(display)).ok()?;
    for addr in parsed.connect_instruction() {
        let stream = match addr {
            ConnectAddress::Hostname(host, port) => {
                tcp(host, port, deadline).and_then(DefaultStream::from_tcp_stream)
            }
            ConnectAddress::Socket(path) => unix(&path).and_then(DefaultStream::from_unix_stream),
            _ => continue,
        };
        let Ok((inner, (family, address))) = stream else {
            continue;
        };
        let auth = get_auth(family, &address, parsed.display).ok().flatten();
        let (name, data) = auth.unwrap_or_default();
        let deadline = Cell::new(deadline);
        let timed = Timed { inner, deadline };
        let screen = usize::from(parsed.screen);
        let conn = RustConnection::connect_to_stream_with_auth_info(timed, screen, name, data);
        return Some((conn.ok()?, screen));
    }
    None
}

/// A connection to the Unix socket at `path`, refused at once when its server has stopped
/// accepting and the queue for it is full: a blocking connect would wait there until the server
/// resumed.
fn unix(path: impl AsRef<Path>) -> io::Result<UnixStream> {
    let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
    let socket = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
    connect(&socket, &SocketAddrUnix::new(path.as_ref())?)?;
    Ok(UnixStream::from(socket))
}

fn tcp(host: &str, port: u16, deadline: Instant) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    let named = (host.to_owned(), port);
    let addrs = resolve(move || Ok(named.to_socket_addrs()?.collect()), deadline)?;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, left(deadline)?) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// The addresses `lookup` finds for a host, by `deadline`. The system's resolver has no
/// deadline of its own, so it runs on a thread of its own that is left to finish alone.
fn resolve(
    lookup: impl FnOnce() -> io::Result<Vec<SocketAddr>> + Send + 'static,
    deadline: Instant,
) -> io::Result<Vec<SocketAddr>> {
    let (send, found) = mpsc::channel();
    thread::Builder::new().spawn(move || send.send(lookup()))?;
    found
        .recv_timeout(left(deadline)?)
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

/// The time to `deadline`, or an error once it is past.
fn left(deadline: Instant) -> io::Result<std::time::Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left)
}

/// The server's socket, where every wait for it ends by the read's deadline.
struct Timed {
    inner: DefaultStream,
    deadline: Cell<Instant>,
}

impl Stream for Timed {
    fn poll(&self, mode: PollMode) -> io::Result<()> {
        let mut flags = PollFlags::empty();
        if mode.readable() {
            flags |= PollFlags::IN;
        }
        if mode.writable() {
            flags |= PollFlags::OUT;
        }
        loop {
            let timeout = Timespec::try_from(left(self.deadline.get())?)
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
            let mut fds = [PollFd::new(&self.inner, flags)];
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) => return Err(io::ErrorKind::TimedOut.into()),
                Ok(_) => return Ok(()),
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// x11rb reads until nothing waits, with no [`poll`](Stream::poll) between, so a server
    /// that never stops sending is ended here.
    fn read(&self, buf: &mut [u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        left(self.deadline.get())?;
        self.inner.read(buf, fds)
    }

    fn write(&self, buf: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.inner.write(buf, fds)
    }

    fn write_vectored(
        &self,
        bufs: &[IoSlice<'_>],
        fds: &mut Vec<RawFdContainer>,
    ) -> io::Result<usize> {
        self.inner.write_vectored(bufs, fds)
    }
}

#[cfg(test)]
mod tests;
