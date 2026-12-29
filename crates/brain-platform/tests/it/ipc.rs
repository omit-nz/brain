use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use brain_platform::ipc::{
    CONTROL, ConnectError, INFER, MAX_FRAME_BYTES, Server, Stream, connect, read_frame, write_frame,
};

const CONNECT: Duration = Duration::from_millis(20);
const IO: Duration = Duration::from_secs(5);

/// Answers each client with what it sent, until the server drops.
fn echo(dir: &Path) -> Arc<Server> {
    let server = Arc::new(Server::bind(dir, INFER).unwrap());
    let accepting = Arc::clone(&server);
    thread::spawn(move || {
        while let Ok(mut stream) = accepting.accept() {
            thread::spawn(move || {
                while let Ok(frame) = read_frame(&mut stream) {
                    if write_frame(&mut stream, &frame).is_err() {
                        break;
                    }
                }
            });
        }
    });
    server
}

#[test]
fn clients_at_once_each_get_their_own_message_back() {
    let dir = tempfile::tempdir().unwrap();
    let _server = echo(dir.path());
    let clients: Vec<_> = (0..8)
        .map(|n| {
            let dir = dir.path().to_path_buf();
            thread::spawn(move || {
                let mut stream = connect(&dir, INFER, Duration::from_secs(2), IO).unwrap();
                for round in 0..20 {
                    let message = format!("client {n} round {round}").repeat(round + 1);
                    write_frame(&mut stream, message.as_bytes()).unwrap();
                    assert_eq!(read_frame(&mut stream).unwrap(), message.as_bytes());
                }
            })
        })
        .collect();
    for client in clients {
        client.join().unwrap();
    }
}

#[test]
fn no_server_is_not_running_and_quickly() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let err = connect(dir.path(), INFER, CONNECT, IO).err().unwrap();
    assert!(matches!(err, ConnectError::NotFound), "{err:?}");
    assert!(started.elapsed() < CONNECT, "{:?}", started.elapsed());
}

#[test]
fn a_dropped_server_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    drop(Server::bind(dir.path(), INFER).unwrap());
    let err = connect(dir.path(), INFER, CONNECT, IO).err().unwrap();
    assert!(matches!(err, ConnectError::NotFound), "{err:?}");
}

#[test]
fn a_frame_past_the_cap_is_refused_both_ways_before_it_is_allocated() {
    let too_big = vec![0u8; MAX_FRAME_BYTES + 1];
    let mut sink = Vec::new();
    assert!(write_frame(&mut sink, &too_big).is_err());
    assert!(sink.is_empty());

    // A length of almost 4 GiB with nothing behind it.
    let claim = u32::MAX.to_le_bytes();
    let err = read_frame(&mut Cursor::new(claim)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

    // The most that is allowed round-trips.
    let mut wire = Vec::new();
    write_frame(&mut wire, &too_big[..MAX_FRAME_BYTES]).unwrap();
    assert_eq!(
        read_frame(&mut Cursor::new(wire)).unwrap().len(),
        MAX_FRAME_BYTES
    );
}

#[test]
fn a_frame_cut_short_is_an_error_not_a_short_message() {
    let mut wire = Vec::new();
    write_frame(&mut wire, b"whole message").unwrap();
    wire.truncate(wire.len() - 1);
    let err = read_frame(&mut Cursor::new(wire)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
}

#[test]
fn a_server_refuses_an_oversized_frame_from_a_client_and_stays_up() {
    let dir = tempfile::tempdir().unwrap();
    let _server = echo(dir.path());
    let mut stream = connect(dir.path(), INFER, Duration::from_secs(2), IO).unwrap();
    stream.write_all(&u32::MAX.to_le_bytes()).unwrap();
    // The echo thread read the bad length and hung up.
    assert!(read_frame(&mut stream).is_err());
    let mut again = connect(dir.path(), INFER, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut again, b"still here").unwrap();
    assert_eq!(read_frame(&mut again).unwrap(), b"still here");
}

#[cfg(unix)]
#[test]
fn the_socket_is_for_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let _server = Server::bind(dir.path(), INFER).unwrap();
    let mode = std::fs::metadata(dir.path().join("infer.sock"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// The private folder under `/tmp` that a data folder too deep to bind in gets: this user's id
/// and a 64-bit FNV-1a hash of the folder's canonical path. Older releases use the same name, so
/// it is worked out here, not looked for.
#[cfg(unix)]
fn private_folder(data_dir: &Path) -> std::path::PathBuf {
    let path = data_dir.canonicalize().unwrap();
    let digest = path
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    std::path::PathBuf::from(format!(
        "/tmp/brain-{}-{digest:016x}",
        rustix::process::geteuid().as_raw()
    ))
}

#[cfg(unix)]
#[test]
fn a_data_folder_too_deep_for_a_socket_path_still_serves() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let deep = root.path().join("a".repeat(60)).join("b".repeat(60));
    std::fs::create_dir_all(&deep).unwrap();
    assert!(deep.join("infer.sock").as_os_str().len() > 104);

    let folder = private_folder(&deep);
    let server = Server::bind(&deep, INFER).unwrap();
    let (done, hold) = std::sync::mpsc::channel::<()>();
    let serving = thread::spawn(move || {
        let mut stream = server.accept().unwrap();
        let frame = read_frame(&mut stream).unwrap();
        write_frame(&mut stream, &frame).unwrap();
        let _ = hold.recv();
    });
    assert!(!deep.join("infer.sock").exists());
    let mut stream = connect(&deep, INFER, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"far down").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"far down");

    assert!(folder.join("infer.sock").exists(), "{}", folder.display());
    assert_eq!(
        std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    // The thread owned the server, so its end is the server dropping.
    drop(done);
    serving.join().unwrap();
    assert!(!folder.exists());
}

#[cfg(unix)]
#[test]
fn a_new_server_replaces_a_socket_a_dead_one_left() {
    let dir = tempfile::tempdir().unwrap();
    let first = Server::bind(dir.path(), INFER).unwrap();
    // A crash leaves the file; forget the server so its drop does not clean up.
    std::mem::forget(first);
    let _second = echo(dir.path());
    let mut stream = connect(dir.path(), INFER, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"hello").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"hello");
}

#[cfg(windows)]
#[test]
fn the_pipe_is_up_before_the_first_client_and_serves_clients_in_turn() {
    let dir = tempfile::tempdir().unwrap();
    let _server = echo(dir.path());
    for round in 0..5 {
        let mut stream = connect(dir.path(), INFER, Duration::from_secs(2), IO).unwrap();
        let message = format!("round {round}");
        write_frame(&mut stream, message.as_bytes()).unwrap();
        assert_eq!(read_frame(&mut stream).unwrap(), message.as_bytes());
    }
}

#[cfg(windows)]
#[test]
fn the_published_pipe_name_carries_the_neutral_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let _server = echo(dir.path());
    let name = std::fs::read_to_string(dir.path().join("infer.pipe")).unwrap();
    assert!(
        name.trim().starts_with(r"\\.\pipe\brain-infer-"),
        "published {name}"
    );
}

/// A server dropped after the next one bound at the same path, as in an old process that waits as
/// the parent of the next release, leaves the socket or the name the next one published, so
/// clients still find it.
#[test]
fn a_late_drop_leaves_the_next_servers_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(if cfg!(windows) {
        "control.pipe"
    } else {
        "control.sock"
    });
    let old = Server::bind(dir.path(), CONTROL).unwrap();
    let next = Arc::new(Server::bind(dir.path(), CONTROL).unwrap());
    #[cfg(windows)]
    let published = std::fs::read_to_string(&file).unwrap();
    drop(old);
    assert!(
        file.exists(),
        "the next server's file went with the old one"
    );
    #[cfg(windows)]
    assert_eq!(std::fs::read_to_string(&file).unwrap(), published);
    let accepting = Arc::clone(&next);
    let serving = thread::spawn(move || {
        let mut stream = accepting.accept().unwrap();
        let frame = read_frame(&mut stream).unwrap();
        write_frame(&mut stream, &frame).unwrap();
    });
    let mut stream = connect(dir.path(), CONTROL, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"the next one").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"the next one");
    serving.join().unwrap();
    // The next one, dropped in its turn, takes its own name away.
    drop(next);
    assert!(!file.exists());
}

/// Both endpoints of a data folder too deep to bind in share one private folder under `/tmp` on
/// Unix. Dropping one server takes away its own socket, not the folder the other still serves in.
#[test]
fn dropping_one_endpoint_leaves_the_other_in_a_deep_data_folder() {
    let root = tempfile::tempdir().unwrap();
    let deep = root.path().join("a".repeat(60)).join("b".repeat(60));
    std::fs::create_dir_all(&deep).unwrap();
    let infer = Arc::new(Server::bind(&deep, INFER).unwrap());
    let control = Server::bind(&deep, CONTROL).unwrap();
    drop(control);
    let accepting = Arc::clone(&infer);
    let serving = thread::spawn(move || {
        let mut stream = accepting.accept().unwrap();
        let frame = read_frame(&mut stream).unwrap();
        write_frame(&mut stream, &frame).unwrap();
    });
    let mut stream = connect(&deep, INFER, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"still served").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"still served");
    serving.join().unwrap();
    let err = connect(&deep, CONTROL, CONNECT, IO).err().unwrap();
    assert!(
        matches!(err, ConnectError::NotFound | ConnectError::Refused),
        "{err:?}"
    );
}

/// The private folder goes only with a server's own socket: a server whose socket is gone leaves
/// it for whoever binds there next.
#[cfg(unix)]
#[test]
fn a_server_without_its_socket_leaves_the_shared_folder() {
    let root = tempfile::tempdir().unwrap();
    let deep = root.path().join("a".repeat(60)).join("b".repeat(60));
    std::fs::create_dir_all(&deep).unwrap();
    let folder = private_folder(&deep);
    let gone = Server::bind(&deep, CONTROL).unwrap();
    std::fs::remove_file(folder.join("control.sock")).unwrap();
    drop(gone);
    assert!(folder.exists(), "the folder went with no socket");
    let own = Server::bind(&deep, CONTROL).unwrap();
    drop(own);
    assert!(!folder.exists());
}

/// A server that takes a client and says nothing: the client's read gives up at its deadline
/// instead of waiting for ever.
#[test]
fn a_pipe_read_gives_up_at_its_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(dir.path(), CONTROL).unwrap();
    let (done, hold) = std::sync::mpsc::channel::<()>();
    let silent = thread::spawn(move || {
        let _stream = server.accept().unwrap();
        let _ = hold.recv();
    });
    let deadline = Duration::from_millis(200);
    let mut stream = connect(dir.path(), CONTROL, Duration::from_secs(2), deadline).unwrap();
    let started = Instant::now();
    let err = read_frame(&mut stream).unwrap_err();
    let took = started.elapsed();
    assert!(
        matches!(
            err.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ),
        "{err:?}"
    );
    assert!(took >= deadline, "gave up early: {took:?}");
    drop(done);
    silent.join().unwrap();
}

#[test]
fn an_endpoint_name_is_lowercase_letters_alone() {
    let dir = tempfile::tempdir().unwrap();
    for bad in ["", "Infer", "in/fer", "../x", "a b"] {
        assert!(Server::bind(dir.path(), bad).is_err(), "{bad:?}");
        assert!(connect(dir.path(), bad, CONNECT, IO).is_err(), "{bad:?}");
        assert!(
            brain_platform::ipc::clear(dir.path(), bad).is_err(),
            "{bad:?}"
        );
    }
}

/// A client's stream that says when it is about to read.
struct Telling<'a>(&'a mut Stream, Sender<()>);

impl Read for Telling<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let _ = self.1.send(());
        self.0.read(buf)
    }
}

/// The control endpoint keeps a read deadline, which on Windows is its own read path. An answer
/// that comes late and is larger than any buffer on the way arrives whole, sent in parts, each
/// only once the client asks for more, or in one write. A peer that closes after half a frame is
/// the end of the stream, not a timeout.
#[test]
fn a_control_answer_comes_whole_and_a_closed_peer_is_an_end() {
    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(Server::bind(dir.path(), CONTROL).unwrap());
    let answer: Vec<u8> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
    let mut sent = (answer.len() as u32).to_le_bytes().to_vec();
    sent.extend_from_slice(&answer);
    let sizes = [16 * 1024, sent.len()];
    let (tells, told) = channel::<Receiver<()>>();
    let accepting = Arc::clone(&server);
    let serving = thread::spawn(move || {
        for size in sizes {
            let mut whole = accepting.accept().unwrap();
            read_frame(&mut whole).unwrap();
            let reading = told.recv().unwrap();
            for part in sent.chunks(size) {
                reading.recv().unwrap();
                whole.write_all(part).unwrap();
            }
        }
        let mut half = accepting.accept().unwrap();
        read_frame(&mut half).unwrap();
        half.write_all(&100u32.to_le_bytes()).unwrap();
        half.write_all(&[7u8; 50]).unwrap();
    });
    for size in sizes {
        let (reads, reading) = channel();
        tells.send(reading).unwrap();
        let mut stream = connect(dir.path(), CONTROL, Duration::from_secs(2), IO).unwrap();
        write_frame(&mut stream, b"ask").unwrap();
        let got = read_frame(&mut Telling(&mut stream, reads)).unwrap();
        assert!(got == answer, "sent {size} bytes at a time");
    }
    let mut cut = connect(dir.path(), CONTROL, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut cut, b"ask").unwrap();
    serving.join().unwrap();
    let err = read_frame(&mut cut).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof, "{err:?}");
}

/// The inference endpoint keeps the Windows behaviour it had before endpoints had names: its
/// reads wait for the answer, whatever timeout its client passes. The answer is sent once a read
/// of the control endpoint, begun after this one was, has given up at a limit 200 times as long.
#[cfg(windows)]
#[test]
fn the_infer_pipe_still_waits_past_its_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(dir.path(), INFER).unwrap();
    let _silent = Server::bind(dir.path(), CONTROL).unwrap();
    let limit = Duration::from_millis(200);
    let mut limited = connect(dir.path(), CONTROL, Duration::from_secs(2), limit).unwrap();
    let (reads, reading) = channel();
    let serving = thread::spawn(move || {
        let mut stream = server.accept().unwrap();
        read_frame(&mut stream).unwrap();
        reading.recv().unwrap();
        assert!(read_frame(&mut limited).is_err());
        write_frame(&mut stream, b"late").unwrap();
    });
    let mut stream = connect(
        dir.path(),
        INFER,
        Duration::from_secs(2),
        Duration::from_millis(1),
    )
    .unwrap();
    write_frame(&mut stream, b"ask").unwrap();
    let late = read_frame(&mut Telling(&mut stream, reads)).unwrap();
    assert_eq!(late, b"late");
    serving.join().unwrap();
}

/// Clearing one endpoint takes only its own socket, and the shared folder under `/tmp` only once
/// nothing else is in it.
#[test]
fn clearing_one_endpoint_leaves_the_other() {
    let root = tempfile::tempdir().unwrap();
    let deep = root.path().join("a".repeat(60)).join("b".repeat(60));
    std::fs::create_dir_all(&deep).unwrap();
    // A dead inference server leaves its socket.
    std::mem::forget(Server::bind(&deep, INFER).unwrap());
    let control = Arc::new(Server::bind(&deep, CONTROL).unwrap());
    brain_platform::ipc::clear(&deep, INFER).unwrap();
    let accepting = Arc::clone(&control);
    let serving = thread::spawn(move || {
        let mut stream = accepting.accept().unwrap();
        let frame = read_frame(&mut stream).unwrap();
        write_frame(&mut stream, &frame).unwrap();
    });
    let mut stream = connect(&deep, CONTROL, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"still here").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"still here");
    serving.join().unwrap();
    drop(stream);
    drop(Arc::into_inner(control).unwrap());
    std::mem::forget(Server::bind(&deep, INFER).unwrap());
    brain_platform::ipc::clear(&deep, INFER).unwrap();
    #[cfg(unix)]
    assert!(!private_folder(&deep).exists());
}

/// A folder where the socket goes. macOS says it is no socket, which is no server; Linux refuses
/// it, as it does the socket of a server that is gone.
#[cfg(unix)]
#[test]
fn a_folder_at_the_sockets_path_is_no_busy_server_on_macos() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("infer.sock")).unwrap();
    let e = connect(dir.path(), INFER, CONNECT, IO).err().unwrap();
    if cfg!(target_os = "macos") {
        assert!(matches!(e, ConnectError::NotFound), "{e:?}");
    } else {
        assert!(matches!(e, ConnectError::Refused), "{e:?}");
    }
}

/// Where the private folder's path is a link to another folder, clearing refuses, and what the
/// link points at is as it was. A folder that is not there has nothing to clear.
#[cfg(unix)]
#[test]
fn clearing_refuses_a_shared_folder_that_is_a_link() {
    let root = tempfile::tempdir().unwrap();
    let deep = root.path().join("a".repeat(60)).join("b".repeat(60));
    std::fs::create_dir_all(&deep).unwrap();
    brain_platform::ipc::clear(&deep, INFER).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let kept = elsewhere.path().join("infer.sock");
    std::fs::write(&kept, "not a socket of this data folder's").unwrap();
    let folder = private_folder(&deep);
    std::os::unix::fs::symlink(elsewhere.path(), &folder).unwrap();
    let cleared = brain_platform::ipc::clear(&deep, INFER);
    std::fs::remove_file(&folder).unwrap();
    assert!(cleared.is_err());
    assert!(kept.exists(), "a file behind the link was taken away");
}

/// A server that takes a client and closes at once is one a client reached, however the two fall:
/// macOS refuses to set a timeout on a socket whose other end has closed.
#[cfg(unix)]
#[test]
fn a_server_that_closes_at_once_is_still_reached() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(dir.path(), CONTROL).unwrap();
    let (takes, taken) = channel();
    // One accept that fails ends nothing, or every client after it would find no server at all.
    thread::spawn(move || {
        loop {
            if server.accept().is_ok() && takes.send(()).is_err() {
                break;
            }
        }
    });
    for n in 0..2_000 {
        loop {
            match connect(dir.path(), CONTROL, IO, IO) {
                Ok(_) => break,
                // A full queue, as Linux and macOS say it: tried again at a word that a client was
                // taken. That may be the word of one taken before, and the queue still full: each
                // word is read once, so it comes to wait for a new one.
                Err(ConnectError::Timeout | ConnectError::Refused) => taken.recv().unwrap(),
                Err(e) => panic!("connection {n}: {e}"),
            }
        }
    }
}

/// On Windows a client that connects and leaves before the server takes it leaves a pipe with no
/// data. The next client must still be answered.
#[cfg(windows)]
#[test]
fn a_client_that_leaves_early_does_not_stop_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(dir.path(), CONTROL).unwrap();
    drop(connect(dir.path(), CONTROL, Duration::from_secs(2), IO).unwrap());
    let serving = thread::spawn(move || {
        for _ in 0..2 {
            let Ok(mut stream) = server.accept() else {
                continue;
            };
            if let Ok(frame) = read_frame(&mut stream) {
                write_frame(&mut stream, &frame).unwrap();
                return;
            }
        }
        panic!("the second client was never answered");
    });
    let mut stream = connect(dir.path(), CONTROL, Duration::from_secs(2), IO).unwrap();
    write_frame(&mut stream, b"next").unwrap();
    assert_eq!(read_frame(&mut stream).unwrap(), b"next");
    serving.join().unwrap();
}
