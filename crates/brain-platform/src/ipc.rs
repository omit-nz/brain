//! A private channel between processes of one person on one computer: a `0600` socket in the data
//! folder on Unix, a pipe only the current user can open on Windows. Messages are length-framed.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::path::Path;

/// The largest message either side sends or accepts.
pub const MAX_FRAME_BYTES: usize = 5 * 1024 * 1024;

/// Writes `payload` as one message.
pub fn write_frame(w: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME_BYTES {
        return Err(too_big(payload.len()));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    w.write_all(&frame)
}

/// Reads one message. A length past the cap is refused before anything is allocated, and what is
/// allocated follows the bytes that arrive, not the length claimed.
pub fn read_frame(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(too_big(len));
    }
    let mut payload = Vec::new();
    r.take(len as u64).read_to_end(&mut payload)?;
    if payload.len() < len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(payload)
}

fn too_big(len: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("a message of {len} bytes is past the {MAX_FRAME_BYTES} byte cap"),
    )
}

#[derive(Debug)]
pub enum ConnectError {
    /// There is no socket or pipe to connect to: no server, or one that predates this channel.
    NotFound,
    /// The socket is there and refused: a server that is gone, or one whose backlog is full.
    Refused,
    /// Something listens and did not take the connection in time.
    Timeout,
    Io(io::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NotFound => f.write_str("nothing is listening"),
            ConnectError::Refused => f.write_str("the connection was refused"),
            ConnectError::Timeout => f.write_str("the connection was not taken in time"),
            ConnectError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ConnectError {}

/// A 64-bit FNV-1a hash of the data folder's path, so one folder always names one endpoint.
#[cfg(unix)]
fn endpoint_digest(data_dir: &Path) -> u64 {
    let path = data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf());
    path.as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

pub use sys::{Server, Stream, clear, connect};

#[cfg(unix)]
mod sys {
    use std::fs;
    use std::io::{self, Read, Write};
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::io::Errno;
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType};

    use super::{ConnectError, endpoint_digest};
    use crate::fs as files;

    /// A socket path longer than this does not fit `sun_path` (104 bytes on macOS) with room to spare.
    const MAX_SOCKET_PATH: usize = 96;
    const SOCKET: &str = "infer.sock";

    /// Where the socket for `data_dir` lives, and the private folder made for it when the data
    /// folder's own path is too long to bind in.
    fn locate(data_dir: &Path) -> (PathBuf, Option<PathBuf>) {
        let direct = data_dir.join(SOCKET);
        if direct.as_os_str().len() <= MAX_SOCKET_PATH {
            return (direct, None);
        }
        let digest = endpoint_digest(data_dir);
        let dir = PathBuf::from(format!(
            "/tmp/brain-{}-{digest:016x}",
            rustix::process::geteuid().as_raw()
        ));
        (dir.join(SOCKET), Some(dir))
    }

    /// Makes `dir` if it is not there, and refuses one that is not a folder of this user's that
    /// nobody else can enter.
    fn private_dir(dir: &Path, create: bool) -> io::Result<()> {
        if create {
            files::create_dir_private(dir)?;
        }
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is not this user's private folder", dir.display()),
            ));
        }
        Ok(())
    }

    pub struct Server {
        listener: UnixListener,
        socket: PathBuf,
        made_dir: Option<PathBuf>,
    }

    impl Server {
        /// Listens for `data_dir`. A socket left by a dead server is replaced: the caller holds
        /// the lock that says no other server is up.
        pub fn bind(data_dir: &Path) -> io::Result<Server> {
            let (socket, made_dir) = locate(data_dir);
            if let Some(dir) = &made_dir {
                private_dir(dir, true)?;
            }
            files::remove(&socket)?;
            let listener = UnixListener::bind(&socket)?;
            rustix::fs::chmod(&socket, rustix::fs::Mode::from_raw_mode(0o600))?;
            Ok(Server {
                listener,
                socket,
                made_dir,
            })
        }

        /// Waits for the next client.
        pub fn accept(&self) -> io::Result<Stream> {
            self.listener.accept().map(|(stream, _)| Stream(stream))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = files::remove(&self.socket);
            if let Some(dir) = &self.made_dir {
                let _ = files::remove_any(dir);
            }
        }
    }

    pub struct Stream(UnixStream);

    impl Stream {
        /// Gives up on a read or write that takes longer than `timeout`.
        pub fn set_io_timeout(&self, timeout: Duration) -> io::Result<()> {
            self.0.set_read_timeout(Some(timeout))?;
            self.0.set_write_timeout(Some(timeout))
        }
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// Takes away the socket a dead server left, for a daemon that serves nothing: a client that
    /// finds one refusing beside a held lock would call the daemon busy for ever.
    pub fn clear(data_dir: &Path) -> io::Result<()> {
        files::remove(&locate(data_dir).0)
    }

    /// Connects to the server of `data_dir`, waiting at most `connect_timeout` for it to take the
    /// connection, then holding each read and write to `io_timeout`.
    pub fn connect(
        data_dir: &Path,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> Result<Stream, ConnectError> {
        let (socket, made_dir) = locate(data_dir);
        if let Some(dir) = &made_dir {
            match private_dir(dir, false) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Err(ConnectError::NotFound);
                }
                Err(e) => return Err(ConnectError::Io(e)),
            }
        }
        let fd = dial(&socket, connect_timeout)?;
        let stream = Stream(UnixStream::from(fd));
        stream
            .set_io_timeout(io_timeout)
            .map_err(ConnectError::Io)?;
        Ok(stream)
    }

    fn dial(socket: &Path, timeout: Duration) -> Result<rustix::fd::OwnedFd, ConnectError> {
        let io = |e: Errno| ConnectError::Io(e.into());
        let fd = rustix::net::socket(AddressFamily::UNIX, SocketType::STREAM, None).map_err(io)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC).map_err(io)?;
        let addr = SocketAddrUnix::new(socket).map_err(io)?;
        rustix::io::ioctl_fionbio(&fd, true).map_err(io)?;
        let deadline = Instant::now() + timeout;
        match rustix::net::connect(&fd, &addr) {
            Ok(()) => {}
            // A full backlog: something listens and is not taking connections.
            Err(Errno::AGAIN) => return Err(ConnectError::Timeout),
            Err(Errno::INPROGRESS) => {
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
                    let ready = poll(&mut fds, Some(&left.try_into().unwrap_or_default()))
                        .or_else(|e| if e == Errno::INTR { Ok(0) } else { Err(e) })
                        .map_err(io)?;
                    if ready > 0 {
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(ConnectError::Timeout);
                    }
                }
                match rustix::net::sockopt::socket_error(fd.as_fd()).map_err(io)? {
                    Ok(()) => {}
                    Err(e) => return Err(classify(e)),
                }
            }
            Err(e) => return Err(classify(e)),
        }
        rustix::io::ioctl_fionbio(&fd, false).map_err(io)?;
        Ok(fd)
    }

    fn classify(e: Errno) -> ConnectError {
        match e {
            Errno::NOENT | Errno::NOTDIR => ConnectError::NotFound,
            Errno::CONNREFUSED => ConnectError::Refused,
            e => ConnectError::Io(e.into()),
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr::null_mut;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_SEM_TIMEOUT,
        GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
    };

    use super::ConnectError;
    use crate::fs::{self as files, Privacy};

    /// Where the server publishes its pipe's name. The pipe's name is random and the file is the
    /// user's alone, so no other user can know the name to take it first.
    const PIPE_FILE: &str = "infer.pipe";
    const PIPE_PREFIX: &str = r"\\.\pipe\omit-brain-infer-";

    fn wide(name: &str) -> Vec<u16> {
        std::ffi::OsStr::new(name)
            .encode_wide()
            .chain([0])
            .collect()
    }

    /// 128 random bits, from the keys the standard library seeds its hash maps with.
    fn nonce() -> String {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let word = || RandomState::new().build_hasher().finish();
        format!("{:016x}{:016x}", word(), word())
    }

    /// The owner of the pipe, which is the user who made it, may read and write it, and no one else.
    const OWNER_ONLY: &str = "D:P(A;;GRGW;;;OW)";

    pub struct Server {
        name: Vec<u16>,
        published: std::path::PathBuf,
        descriptor: *mut core::ffi::c_void,
        first: bool,
        waiting: Mutex<Option<OwnedHandle>>,
    }

    // SAFETY: the descriptor is only read, by `CreateNamedPipeW`, and freed once in `drop`.
    unsafe impl Send for Server {}
    unsafe impl Sync for Server {}

    impl Server {
        /// Listens for `data_dir` on a pipe of a random name, and publishes the name in the data
        /// folder. The first pipe instance is made so that no other process can have taken it.
        pub fn bind(data_dir: &Path) -> io::Result<Server> {
            let mut descriptor = null_mut();
            let sddl: Vec<u16> = OWNER_ONLY.encode_utf16().chain([0]).collect();
            // SAFETY: `sddl` is NUL-terminated and `descriptor` is a valid out pointer.
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let pipe = format!("{PIPE_PREFIX}{}", nonce());
            let mut server = Server {
                name: wide(&pipe),
                published: data_dir.join(PIPE_FILE),
                descriptor,
                first: true,
                waiting: Mutex::new(None),
            };
            let first = server.instance()?;
            server.first = false;
            *server.waiting.lock().unwrap() = Some(first);
            files::write_atomic(
                data_dir,
                Path::new(PIPE_FILE),
                pipe.as_bytes(),
                Privacy::Private,
            )?;
            Ok(server)
        }

        fn instance(&self) -> io::Result<OwnedHandle> {
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.descriptor,
                bInheritHandle: 0,
            };
            let open = if self.first {
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                PIPE_ACCESS_DUPLEX
            };
            // SAFETY: `name` is NUL-terminated and `attributes` outlives the call.
            let handle = unsafe {
                CreateNamedPipeW(
                    self.name.as_ptr(),
                    open,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    &attributes,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a handle just made, owned by no one else.
            Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
        }

        /// Waits for the next client. The pipe for the one after is up before this returns, so a
        /// client that comes straight back finds one.
        pub fn accept(&self) -> io::Result<Stream> {
            let mut waiting = self.waiting.lock().unwrap();
            let pipe = match waiting.take() {
                Some(pipe) => pipe,
                None => self.instance()?,
            };
            use std::os::windows::io::AsRawHandle;
            // SAFETY: a pipe handle this process owns, with no overlapped I/O.
            let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle() as HANDLE, null_mut()) };
            if connected == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
                *waiting = Some(pipe);
                return Err(io::Error::last_os_error());
            }
            *waiting = Some(self.instance()?);
            Ok(Stream(File::from(pipe)))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = files::remove(&self.published);
            // SAFETY: the descriptor `ConvertStringSecurityDescriptorToSecurityDescriptorW` made.
            unsafe { LocalFree(self.descriptor) };
        }
    }

    pub struct Stream(File);

    impl Stream {
        /// A pipe read or write has no deadline here: the server answers or closes, and one that
        /// hangs hangs its client too.
        pub fn set_io_timeout(&self, _timeout: Duration) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// Connects to the server of `data_dir`, waiting at most `connect_timeout` for a free pipe.
    /// A pipe goes with its server, so no dead one is left behind.
    pub fn clear(_: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn connect(
        data_dir: &Path,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> Result<Stream, ConnectError> {
        let name = match std::fs::read_to_string(data_dir.join(PIPE_FILE)) {
            Ok(name) if name.trim().starts_with(PIPE_PREFIX) => wide(name.trim()),
            Ok(_) => {
                return Err(ConnectError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "infer.pipe does not name a brain pipe",
                )));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ConnectError::NotFound),
            Err(e) => return Err(ConnectError::Io(e)),
        };
        let deadline = Instant::now() + connect_timeout;
        loop {
            // SAFETY: `name` is NUL-terminated. The client may only identify itself to the server.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null_mut(),
                    OPEN_EXISTING,
                    SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                // SAFETY: a handle just opened, owned by no one else.
                let file = File::from(unsafe { OwnedHandle::from_raw_handle(handle as _) });
                let stream = Stream(file);
                stream
                    .set_io_timeout(io_timeout)
                    .map_err(ConnectError::Io)?;
                return Ok(stream);
            }
            match unsafe { GetLastError() } {
                ERROR_FILE_NOT_FOUND => return Err(ConnectError::NotFound),
                ERROR_PIPE_BUSY => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(ConnectError::Timeout);
                    }
                    // SAFETY: `name` is NUL-terminated.
                    let free =
                        unsafe { WaitNamedPipeW(name.as_ptr(), left.as_millis().max(1) as u32) };
                    if free == 0 {
                        return match unsafe { GetLastError() } {
                            ERROR_SEM_TIMEOUT => Err(ConnectError::Timeout),
                            _ => Err(ConnectError::Io(io::Error::last_os_error())),
                        };
                    }
                }
                _ => return Err(ConnectError::Io(io::Error::last_os_error())),
            }
        }
    }
}
