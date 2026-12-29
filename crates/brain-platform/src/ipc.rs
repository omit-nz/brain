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

/// Whether clients that connect and leave fill the queue of an endpoint that takes none, until the
/// next gets `Timeout`. Linux alone: on macOS a full queue refuses, and Windows has no queue but one
/// free pipe, so there it is the second client that gets `Timeout`.
pub const QUEUE_FILLS: bool = cfg!(target_os = "linux");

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

/// The inference server's endpoint. Its socket, pipe file and pipe names are what every release
/// before endpoints had names used, so an older brain and a newer one still find each other.
pub const INFER: &str = "infer";

/// Where `brain open` and the views ask the daemon for what only this user may have.
pub const CONTROL: &str = "control";

/// An endpoint's name goes into a file name and a pipe name, so it is lowercase letters alone.
fn check_name(name: &str) -> io::Result<()> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name:?} is not an endpoint name"),
        ));
    }
    Ok(())
}

/// Whether a client of `me`, the user's SID, may talk to a pipe owned by `owner`. After a crash
/// another user can make a pipe of the published name, and a client must not send them anything.
/// This user's own pipes are taken, and so are those of the Administrators group and SYSTEM: a
/// release before this check, run as administrator, made its pipes owned by the group, and an
/// administrator can read everything anyway.
#[cfg(any(windows, test))]
fn owner_is_trusted(owner: &str, me: &str) -> bool {
    const ADMINISTRATORS: &str = "S-1-5-32-544";
    const SYSTEM: &str = "S-1-5-18";
    owner == me || owner == ADMINISTRATORS || owner == SYSTEM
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

    use super::{ConnectError, check_name, endpoint_digest};
    use crate::fs as files;

    /// A socket path longer than this does not fit `sun_path` (104 bytes on macOS) with room to spare.
    const MAX_SOCKET_PATH: usize = 96;

    /// Where the socket of endpoint `name` for `data_dir` lives, and the private folder made for
    /// it when the data folder's own path is too long to bind in. Every endpoint of one data
    /// folder shares that folder.
    fn locate(data_dir: &Path, name: &str) -> (PathBuf, Option<PathBuf>) {
        let socket = format!("{name}.sock");
        let direct = data_dir.join(&socket);
        if direct.as_os_str().len() <= MAX_SOCKET_PATH {
            return (direct, None);
        }
        let digest = endpoint_digest(data_dir);
        let dir = PathBuf::from(format!(
            "/tmp/brain-{}-{digest:016x}",
            rustix::process::geteuid().as_raw()
        ));
        (dir.join(socket), Some(dir))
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
        /// The device and inode of the socket this server bound, so a drop takes away only it.
        bound: (u64, u64),
        made_dir: Option<PathBuf>,
    }

    impl Server {
        /// Listens on endpoint `name` for `data_dir`. A socket left by a dead server is replaced:
        /// the caller holds the lock that says no other server is up. The binds, drops and clears
        /// of one data folder's endpoints do not overlap, so none takes the shared folder from
        /// another mid bind.
        pub fn bind(data_dir: &Path, name: &str) -> io::Result<Server> {
            check_name(name)?;
            let (socket, made_dir) = locate(data_dir, name);
            if let Some(dir) = &made_dir {
                private_dir(dir, true)?;
            }
            files::remove(&socket)?;
            let listener = UnixListener::bind(&socket)?;
            rustix::fs::chmod(&socket, rustix::fs::Mode::from_raw_mode(0o600))?;
            let bound = identity(&socket)?;
            Ok(Server {
                listener,
                socket,
                bound,
                made_dir,
            })
        }

        /// Waits for the next client.
        pub fn accept(&self) -> io::Result<Stream> {
            self.listener.accept().map(|(stream, _)| Stream(stream))
        }
    }

    fn identity(path: &Path) -> io::Result<(u64, u64)> {
        let meta = fs::symlink_metadata(path)?;
        Ok((meta.dev(), meta.ino()))
    }

    impl Drop for Server {
        fn drop(&mut self) {
            // Only while it is still the socket this server bound: a server dropped late, in an
            // old process that waits as the parent of the next release, leaves the next one's.
            if !identity(&self.socket).is_ok_and(|now| now == self.bound)
                || files::remove(&self.socket).is_err()
            {
                return;
            }
            // Only with its own socket, as the next server may be about to bind in the folder, and
            // only once empty: another endpoint of this data folder may still serve in it.
            if let Some(dir) = &self.made_dir {
                let _ = files::remove_empty_dir(dir);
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
    pub fn clear(data_dir: &Path, name: &str) -> io::Result<()> {
        check_name(name)?;
        let (socket, made_dir) = locate(data_dir, name);
        let Some(dir) = made_dir else {
            return files::remove(&socket);
        };
        match private_dir(&dir, false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            looked => looked?,
        }
        files::remove(&socket)?;
        files::remove_empty_dir(&dir)
    }

    /// Connects to endpoint `name` of `data_dir`, waiting at most `connect_timeout` for it to
    /// take the connection, then holding each read and write to `io_timeout`.
    pub fn connect(
        data_dir: &Path,
        name: &str,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> Result<Stream, ConnectError> {
        check_name(name).map_err(ConnectError::Io)?;
        let (socket, made_dir) = locate(data_dir, name);
        if let Some(dir) = &made_dir {
            match private_dir(dir, false) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Err(ConnectError::NotFound);
                }
                Err(e) => return Err(ConnectError::Io(e)),
            }
        }
        dial(&socket, connect_timeout, io_timeout)
    }

    fn dial(
        socket: &Path,
        timeout: Duration,
        io_timeout: Duration,
    ) -> Result<Stream, ConnectError> {
        let io = |e: Errno| ConnectError::Io(e.into());
        let fd = rustix::net::socket(AddressFamily::UNIX, SocketType::STREAM, None).map_err(io)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC).map_err(io)?;
        let stream = Stream(UnixStream::from(fd));
        // Before it is connected: macOS refuses it once the other end has closed.
        stream
            .set_io_timeout(io_timeout)
            .map_err(ConnectError::Io)?;
        let fd = &stream.0;
        let addr = SocketAddrUnix::new(socket).map_err(io)?;
        rustix::io::ioctl_fionbio(fd, true).map_err(io)?;
        let deadline = Instant::now() + timeout;
        match rustix::net::connect(fd, &addr) {
            Ok(()) => {}
            // A full backlog: something listens and is not taking connections.
            Err(Errno::AGAIN) => return Err(ConnectError::Timeout),
            Err(Errno::INPROGRESS) => {
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let mut fds = [PollFd::new(fd, PollFlags::OUT)];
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
        rustix::io::ioctl_fionbio(fd, false).map_err(io)?;
        Ok(stream)
    }

    pub(super) fn classify(e: Errno) -> ConnectError {
        match e {
            // The last is macOS's for a path that holds no socket. A client may take a refusal
            // for a busy server, and there is none.
            Errno::NOENT | Errno::NOTDIR | Errno::NOTSOCK => ConnectError::NotFound,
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
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_SEM_TIMEOUT, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW,
    };

    use super::{ConnectError, INFER, check_name, owner_is_trusted};
    use crate::fs::{self as files, Privacy};

    /// Where the server of endpoint `name` publishes its pipe's name. The pipe's name is random
    /// and the file is the user's alone, but any user can list the pipes that are open, and after
    /// a crash the file still names a pipe nobody holds, which another user can then make.
    fn pipe_file(name: &str) -> String {
        format!("{name}.pipe")
    }

    fn pipe_prefix(name: &str) -> String {
        format!(r"\\.\pipe\brain-{name}-")
    }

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

    /// The pipe is owned by this user, who may read and write it, and no one else may. The owner
    /// is set, since a program run as administrator would otherwise make the Administrators group
    /// the owner.
    fn owner_only() -> io::Result<String> {
        Ok(format!("O:{}D:P(A;;GRGW;;;OW)", files::current_user_sid()?))
    }

    /// The SID of the owner of the object behind `handle`, in its `S-1-5-...` form.
    pub(super) fn owner_of(handle: HANDLE) -> io::Result<String> {
        let mut owner = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: a handle open for reading, and valid out pointers; `owner` points into
        // `descriptor`, which is freed below.
        let status = unsafe {
            GetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut text = null_mut();
        // SAFETY: `owner` is a SID inside `descriptor`, still alive.
        let ok = unsafe { ConvertSidToStringSidW(owner, &mut text) } != 0;
        let result = if ok {
            // SAFETY: `text` is a NUL-terminated string `ConvertSidToStringSidW` made.
            let len = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
            let sid = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
            // SAFETY: allocated by `ConvertSidToStringSidW`, freed once.
            unsafe { LocalFree(text.cast()) };
            Ok(sid)
        } else {
            Err(io::Error::last_os_error())
        };
        // SAFETY: allocated by `GetSecurityInfo`, freed once.
        unsafe { LocalFree(descriptor) };
        result
    }

    pub struct Server {
        name: Vec<u16>,
        /// The pipe's name as published.
        pipe: String,
        endpoint: String,
        published: std::path::PathBuf,
        descriptor: *mut core::ffi::c_void,
        first: bool,
        waiting: Mutex<Option<OwnedHandle>>,
    }

    // SAFETY: the descriptor is only read, by `CreateNamedPipeW`, and freed once in `drop`.
    unsafe impl Send for Server {}
    unsafe impl Sync for Server {}

    impl Server {
        /// Listens on endpoint `endpoint` for `data_dir` on a pipe of a random name, and publishes
        /// the name in the data folder. The first pipe instance is made so that no other process
        /// can have taken it.
        pub fn bind(data_dir: &Path, endpoint: &str) -> io::Result<Server> {
            check_name(endpoint)?;
            let mut descriptor = null_mut();
            let sddl: Vec<u16> = owner_only()?.encode_utf16().chain([0]).collect();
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
            let pipe = format!("{}{}", pipe_prefix(endpoint), nonce());
            let mut server = Server {
                name: wide(&pipe),
                pipe: pipe.clone(),
                endpoint: endpoint.to_string(),
                published: data_dir.join(pipe_file(endpoint)),
                descriptor,
                first: true,
                waiting: Mutex::new(None),
            };
            let first = server.instance()?;
            server.first = false;
            *server.waiting.lock().unwrap() = Some(first);
            files::write_atomic(
                data_dir,
                Path::new(&pipe_file(endpoint)),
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
            let error = if connected == 0 {
                unsafe { GetLastError() }
            } else {
                0
            };
            // A client that came and left before this call leaves its pipe with no data for ever:
            // it is taken as a stream at its end, as on Unix. Put back, it would fail every later
            // accept the same way, with no pipe listening for the next client.
            if connected == 0 && error != ERROR_PIPE_CONNECTED && error != ERROR_NO_DATA {
                *waiting = Some(pipe);
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            *waiting = Some(self.instance()?);
            Ok(Stream::new(File::from(pipe), &self.endpoint))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            // Only while it still names this server's pipe: a server dropped late, in an old
            // process that waits as the parent of the next release, leaves the next one's name.
            if std::fs::read_to_string(&self.published).is_ok_and(|named| named == self.pipe) {
                let _ = files::remove(&self.published);
            }
            // SAFETY: the descriptor `ConvertStringSecurityDescriptorToSecurityDescriptorW` made.
            unsafe { LocalFree(self.descriptor) };
        }
    }

    pub struct Stream {
        pub(super) file: File,
        /// Whether `set_io_timeout` holds reads to a deadline. The inference endpoint keeps the
        /// behaviour it had before endpoints had names: a pipe read with no deadline.
        timed: bool,
        /// The read deadline in milliseconds, 0 for none.
        deadline_ms: AtomicU64,
    }

    impl Stream {
        /// A stream on `endpoint`. The one place that says which endpoints keep a read deadline.
        fn new(file: File, endpoint: &str) -> Stream {
            Stream {
                file,
                timed: endpoint != INFER,
                deadline_ms: AtomicU64::new(0),
            }
        }

        /// Gives up on a read that waits longer than `timeout`, on every endpoint but the
        /// inference one. A write has no deadline: one past the 64 KiB buffer waits for the peer to read.
        pub fn set_io_timeout(&self, timeout: Duration) -> io::Result<()> {
            if self.timed {
                let ms = u64::try_from(timeout.as_millis())
                    .unwrap_or(u64::MAX)
                    .max(1);
                self.deadline_ms.store(ms, Ordering::Relaxed);
            }
            Ok(())
        }
    }

    impl Read for Stream {
        /// A synchronous pipe read cannot be given a deadline, so with one set this waits for
        /// bytes by asking the pipe how many are there, and reads only what is.
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let ms = self.deadline_ms.load(Ordering::Relaxed);
            if ms == 0 || buf.is_empty() {
                return self.file.read(buf);
            }
            use std::os::windows::io::AsRawHandle;
            let pipe = self.file.as_raw_handle() as HANDLE;
            let deadline = Instant::now() + Duration::from_millis(ms);
            let mut asked = 0u32;
            loop {
                let mut ready = 0u32;
                // SAFETY: a pipe handle this stream owns; only the count of bytes waiting is asked.
                let ok = unsafe {
                    PeekNamedPipe(pipe, null_mut(), 0, null_mut(), &mut ready, null_mut())
                };
                if ok == 0 {
                    // The other end closed: the end of the stream, as a socket reads it.
                    if unsafe { GetLastError() } == ERROR_BROKEN_PIPE {
                        return Ok(0);
                    }
                    return Err(io::Error::last_os_error());
                }
                if ready > 0 {
                    let n = buf.len().min(ready as usize);
                    return self.file.read(&mut buf[..n]);
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "nothing came on the pipe in time",
                    ));
                }
                // Brief waits first, so an answer that is nearly there costs no full sleep.
                asked += 1;
                if asked < 100 {
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.file.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    /// A pipe goes with its server, so no dead one is left behind.
    pub fn clear(_: &Path, name: &str) -> io::Result<()> {
        check_name(name)
    }

    /// Connects to endpoint `endpoint` of `data_dir`, waiting at most `connect_timeout` for a
    /// free pipe.
    pub fn connect(
        data_dir: &Path,
        endpoint: &str,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> Result<Stream, ConnectError> {
        let me = files::current_user_sid().map_err(ConnectError::Io)?;
        connect_as(data_dir, endpoint, connect_timeout, io_timeout, &me, || {})
    }

    /// `connect`, for a client whose user has the SID `me`. `waits` is called each time every pipe
    /// is taken, before one is waited for.
    pub(super) fn connect_as(
        data_dir: &Path,
        endpoint: &str,
        connect_timeout: Duration,
        io_timeout: Duration,
        me: &str,
        waits: impl Fn(),
    ) -> Result<Stream, ConnectError> {
        check_name(endpoint).map_err(ConnectError::Io)?;
        let file = pipe_file(endpoint);
        let name = match std::fs::read_to_string(data_dir.join(&file)) {
            Ok(name) if name.trim().starts_with(&pipe_prefix(endpoint)) => wide(name.trim()),
            Ok(_) => {
                return Err(ConnectError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{file} does not name a brain pipe"),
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
                // Before anything is sent: a pipe another user made under the published name
                // after a crash is not this brain's.
                let owner = owner_of(handle).map_err(ConnectError::Io)?;
                if !owner_is_trusted(&owner, me) {
                    return Err(ConnectError::Io(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("the {endpoint} pipe belongs to another user ({owner})"),
                    )));
                }
                let stream = Stream::new(file, endpoint);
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
                    waits();
                    // SAFETY: `name` is NUL-terminated.
                    let free =
                        unsafe { WaitNamedPipeW(name.as_ptr(), left.as_millis().max(1) as u32) };
                    if free == 0 {
                        return match unsafe { GetLastError() } {
                            ERROR_SEM_TIMEOUT => Err(ConnectError::Timeout),
                            ERROR_FILE_NOT_FOUND => Err(ConnectError::NotFound),
                            _ => Err(ConnectError::Io(io::Error::last_os_error())),
                        };
                    }
                }
                _ => return Err(ConnectError::Io(io::Error::last_os_error())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::owner_is_trusted;

    /// What macOS says of a path that holds no socket: no server, not a busy one.
    #[cfg(unix)]
    #[test]
    fn a_path_that_holds_no_socket_has_no_server() {
        let e = super::sys::classify(rustix::io::Errno::NOTSOCK);
        assert!(matches!(e, super::ConnectError::NotFound), "{e:?}");
    }

    #[test]
    fn a_pipe_owner_is_taken_only_if_it_is_this_user_the_administrators_or_system() {
        let me = "S-1-5-21-1-2-3-1001";
        assert!(owner_is_trusted(me, me));
        assert!(owner_is_trusted("S-1-5-32-544", me));
        assert!(owner_is_trusted("S-1-5-18", me));
        assert!(!owner_is_trusted("S-1-5-21-1-2-3-1002", me));
        // Another user's SID that starts with this one's is still another user.
        assert!(!owner_is_trusted("S-1-5-21-1-2-3-10010", me));
        assert!(!owner_is_trusted("", me));
    }

    /// A real pipe of ours is owned by this user, not by the Administrators group even when the
    /// test runs as administrator, and a client takes it.
    #[cfg(windows)]
    #[test]
    fn our_pipe_is_owned_by_this_user_and_taken() {
        use std::os::windows::io::AsRawHandle;
        use std::time::Duration;

        use super::{CONTROL, Server, connect};

        let dir = tempfile::tempdir().unwrap();
        let _server = Server::bind(dir.path(), CONTROL).unwrap();
        let stream = connect(
            dir.path(),
            CONTROL,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .unwrap();
        let owner = super::sys::owner_of(stream.file.as_raw_handle() as _).unwrap();
        assert_eq!(owner, crate::fs::current_user_sid().unwrap());
    }

    /// A client refuses our own pipe when it runs as another user, and says why: a plain access
    /// denied has the same kind. Where the test runs elevated, this also fails if the pipe's owner
    /// were left to the token, since the Administrators group would then own it and be taken.
    #[cfg(windows)]
    #[test]
    fn a_pipe_of_another_user_is_refused() {
        use std::time::Duration;

        use super::{CONTROL, ConnectError, Server};

        let dir = tempfile::tempdir().unwrap();
        let _server = Server::bind(dir.path(), CONTROL).unwrap();
        let refused = super::sys::connect_as(
            dir.path(),
            CONTROL,
            Duration::from_secs(2),
            Duration::from_secs(2),
            "S-1-5-21-1-2-3-1002",
            || {},
        );
        match refused {
            Err(ConnectError::Io(e)) => {
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
                assert!(e.to_string().contains("belongs to another user"), "{e}");
            }
            Err(e) => panic!("refused for another reason: {e:?}"),
            Ok(_) => panic!("a pipe of this user was taken by another"),
        }
    }

    /// A client that waits for a free pipe when the server goes is told there is none, as one that
    /// comes after is. The server goes only once the client has found the one pipe taken.
    #[cfg(windows)]
    #[test]
    fn a_client_waiting_when_the_server_goes_finds_none() {
        use std::time::Duration;

        use super::{CONTROL, ConnectError, Server, connect};

        let hour = Duration::from_secs(3600);
        let dir = tempfile::tempdir().unwrap();
        let server = Server::bind(dir.path(), CONTROL).unwrap();
        let taken = connect(dir.path(), CONTROL, hour, hour).unwrap();
        let data = dir.path().to_path_buf();
        let (waits, waiting) = std::sync::mpsc::channel();
        let client = std::thread::spawn(move || {
            let me = crate::fs::current_user_sid().unwrap();
            let waits = || waits.send(()).unwrap();
            let connected = super::sys::connect_as(&data, CONTROL, hour, hour, &me, waits);
            connected.err().unwrap()
        });
        waiting.recv().unwrap();
        drop(taken);
        drop(server);
        let err = client.join().unwrap();
        assert!(matches!(err, ConnectError::NotFound), "{err:?}");
    }
}
