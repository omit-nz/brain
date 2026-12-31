use brain_whatsapp::{Batch, Exit, Fetch, Wa, forward, run};
use brain_whatsapp_wire::line::{MAX_LINE, decode, encode};
use brain_whatsapp_wire::proto::{
    Body, ChatRef, Command, ConnState, DownloadKind, Envelope, Event, MediaRef, UNLINK_WAIT,
};
use brain_whatsapp_wire::spool::Spool;
use std::collections::HashMap;
use std::future::Future;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::task::JoinHandle;
use tokio::time::Instant;

const CHAT: &str = "0190f3a4-7b1c-7d2e-9f00-1a2b3c4d5e6f";

#[derive(Default)]
struct Fake {
    files: HashMap<String, Result<Vec<u8>, Fetch>>,
    slow: Option<Duration>,
    /// What WhatsApp answers an unlink: it took it, unless this says no.
    refuses: bool,
    silent: bool,
    unlinked: AtomicBool,
    asked: tokio::sync::Notify,
    /// Run as the unlink is asked, so what it does arrives with the answer.
    meanwhile: Meanwhile,
}

type Meanwhile = Mutex<Option<Box<dyn FnOnce() + Send>>>;

impl Wa for Fake {
    async fn unlink(&self) -> bool {
        self.unlinked.store(true, Ordering::SeqCst);
        self.asked.notify_one();
        if let Some(f) = self.meanwhile.lock().unwrap().take() {
            f();
        }
        if self.silent {
            std::future::pending::<()>().await;
        }
        !self.refuses
    }

    fn download(
        &self,
        _: DownloadKind,
        media: &MediaRef,
    ) -> impl Future<Output = Result<Vec<u8>, Fetch>> + Send {
        let found = self
            .files
            .get(&media.direct_path)
            .cloned()
            .unwrap_or(Err(Fetch::Failed));
        let slow = self.slow;
        async move {
            if let Some(d) = slow {
                tokio::time::sleep(d).await;
            }
            found
        }
    }
}

/// The library's side of `run`'s channel.
struct Events(async_channel::Sender<Batch>);

impl Events {
    async fn send(&self, events: Vec<Event>) -> Result<(), async_channel::SendError<Batch>> {
        self.0.send(events.into()).await
    }
}

struct Helper {
    dir: tempfile::TempDir,
    events: Events,
    stdin: DuplexStream,
    stdout: Lines<BufReader<DuplexStream>>,
    task: JoinHandle<std::io::Result<Exit>>,
    wa: Arc<Fake>,
}

fn start(wa: Fake) -> Helper {
    let dir = tempfile::tempdir().unwrap();
    let spool = Spool::open(&dir.path().join("whatsapp.spool")).unwrap();
    let (events, rx) = async_channel::unbounded();
    let (stdin, helper_in) = tokio::io::duplex(1 << 16);
    let (helper_out, stdout) = tokio::io::duplex(1 << 22);
    let wa = Arc::new(wa);
    let data: PathBuf = dir.path().to_path_buf();
    let task = tokio::spawn({
        let wa = wa.clone();
        async move { run(wa, rx, BufReader::new(helper_in), helper_out, spool, &data).await }
    });
    Helper {
        dir,
        events: Events(events),
        stdin,
        stdout: BufReader::new(stdout).lines(),
        task,
        wa,
    }
}

// No wait here has a clock of its own: a hang is nextest's to stop.
impl Helper {
    async fn say(&mut self, c: Command) {
        self.stdin.write_all(&encode(&c)).await.unwrap();
    }

    async fn next(&mut self) -> Option<Envelope> {
        let line = self.stdout.next_line().await.unwrap()?;
        Some(decode(line.as_bytes()).unwrap())
    }

    async fn exit(self) -> Exit {
        self.task.await.expect("run returns").unwrap()
    }
}

fn state(n: u32) -> Event {
    Event::State {
        state: ConnState::Syncing { progress: Some(n) },
    }
}

fn media(path: &str) -> MediaRef {
    MediaRef {
        direct_path: path.into(),
        media_key: "a2V5".into(),
        file_sha256: "c2hh".into(),
        file_enc_sha256: "ZW5j".into(),
        file_length: 4,
    }
}

fn download(id: &str, path: &str) -> Command {
    Command::Download {
        chat_id: CHAT.into(),
        id: id.into(),
        kind: DownloadKind::Voice,
        media: media(path),
    }
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[tokio::test(start_paused = true)]
async fn events_before_hello_wait_and_replay_in_order() {
    let mut h = start(Fake::default());
    h.events.send(vec![state(1)]).await.unwrap();
    h.events.send(vec![state(2)]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.say(Command::Hello { acked: 0 }).await;
    let first = h.next().await.unwrap();
    assert_eq!(
        (first.seq, first.event),
        (1, state(1)),
        "nothing went out before hello"
    );
    assert_eq!(h.next().await.unwrap().seq, 2);
    h.events.send(vec![state(3)]).await.unwrap();
    assert_eq!(
        h.next().await.unwrap(),
        Envelope {
            seq: 3,
            event: state(3)
        }
    );
}

#[tokio::test]
async fn ack_drops_lines_from_the_spool() {
    let mut h = start(Fake::default());
    h.say(Command::Hello { acked: 0 }).await;
    h.events.send(vec![state(1), state(2)]).await.unwrap();
    assert_eq!(h.next().await.unwrap().seq, 1);
    assert_eq!(h.next().await.unwrap().seq, 2);
    h.say(Command::Ack { seq: 2 }).await;
    let path = h.dir.path().join("whatsapp.spool");
    let dir = std::mem::replace(&mut h.dir, tempfile::tempdir().unwrap());
    drop(h.stdin);
    assert_eq!(h.task.await.unwrap().unwrap(), Exit::StdinClosed);
    assert!(Spool::open(&path).unwrap().pending().is_empty());
    drop(dir);
}

#[tokio::test]
async fn a_download_lands_privately_and_reports_its_size() {
    let mut wa = Fake::default();
    wa.files.insert("/v/a".into(), Ok(b"ogg!".to_vec()));
    let mut h = start(wa);
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/a")).await;
    let e = h.next().await.unwrap();
    let file = h.dir.path().join("media").join(CHAT).join("V1.ogg");
    assert_eq!(
        e.event,
        Event::MediaReady {
            chat_id: CHAT.into(),
            id: "V1".into(),
            path: file.to_string_lossy().into_owned(),
            bytes: 4,
        }
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"ogg!");
    #[cfg(unix)]
    {
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(mode(&h.dir.path().join("media")), 0o700);
    }
}

// A loaded Mac has taken over 2 s to flush one file, which is no failure of the reader's.
#[tokio::test(start_paused = true)]
async fn a_slow_answer_is_waited_for() {
    let mut h = start(Fake {
        slow: Some(Duration::from_secs(60)),
        ..Fake::default()
    });
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/a")).await;
    assert!(matches!(
        h.next().await.unwrap().event,
        Event::MediaFailed { gone: false, .. }
    ));
}

#[tokio::test]
async fn a_gone_download_reports_gone() {
    let mut wa = Fake::default();
    wa.files.insert("/v/gone".into(), Err(Fetch::Gone));
    let mut h = start(wa);
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/gone")).await;
    h.say(download("V2", "/v/unknown")).await;
    let mut got = vec![h.next().await.unwrap().event, h.next().await.unwrap().event];
    got.sort_by_key(|e| format!("{e:?}"));
    assert_eq!(
        got,
        [
            Event::MediaFailed {
                chat_id: CHAT.into(),
                id: "V1".into(),
                gone: true
            },
            Event::MediaFailed {
                chat_id: CHAT.into(),
                id: "V2".into(),
                gone: false
            },
        ]
    );
}

#[tokio::test]
async fn a_hostile_id_writes_no_file() {
    let mut wa = Fake::default();
    wa.files.insert("/v/a".into(), Ok(b"evil".to_vec()));
    let mut h = start(wa);
    h.say(Command::Hello { acked: 0 }).await;
    for id in ["../../x", "a/b", "a\0b"] {
        h.say(download(id, "/v/a")).await;
        assert_eq!(
            h.next().await.unwrap().event,
            Event::MediaFailed {
                chat_id: CHAT.into(),
                id: id.into(),
                gone: true
            }
        );
    }
    let names: Vec<_> = std::fs::read_dir(h.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["whatsapp.spool"], "nothing written but the spool");
}

#[tokio::test]
async fn what_arrives_as_an_unlink_is_taken_is_left_in_the_spool() {
    let (events, rx) = async_channel::unbounded();
    let wa = Fake {
        meanwhile: Mutex::new(Some(Box::new(move || {
            for n in 0..50 {
                events.try_send(Batch::from(vec![state(n)])).unwrap();
            }
        }))),
        ..Fake::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let spool = Spool::open(&dir.path().join("whatsapp.spool")).unwrap();
    let (mut stdin, helper_in) = tokio::io::duplex(1 << 16);
    let (helper_out, _stdout) = tokio::io::duplex(1 << 22);
    for c in [Command::Hello { acked: 0 }, Command::Unlink] {
        stdin.write_all(&encode(&c)).await.unwrap();
    }
    let exit = run(
        Arc::new(wa),
        rx,
        BufReader::new(helper_in),
        helper_out,
        spool,
        dir.path(),
    )
    .await
    .unwrap();
    assert_eq!(exit, Exit::SessionEnded);
    let left = Spool::open(&dir.path().join("whatsapp.spool")).unwrap();
    assert_eq!(left.pending().len(), 50);
}

#[tokio::test]
async fn unlink_logs_out_and_exits() {
    let mut h = start(Fake::default());
    h.say(Command::Hello { acked: 0 }).await;
    h.say(Command::Unlink).await;
    let wa = h.wa.clone();
    assert_eq!(h.exit().await, Exit::SessionEnded);
    assert!(wa.unlinked.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_logged_out_state_ends_the_session() {
    let mut h = start(Fake::default());
    h.say(Command::Hello { acked: 0 }).await;
    h.events.send(vec![state(1)]).await.unwrap();
    assert_eq!(h.next().await.unwrap().seq, 1, "hello is in");
    let out = Event::State {
        state: ConnState::LoggedOut {
            reason: "replaced".into(),
        },
    };
    h.events.send(vec![out.clone()]).await.unwrap();
    assert_eq!(h.next().await.unwrap().event, out, "brain hears why first");
    assert_eq!(h.exit().await, Exit::SessionEnded);
}

#[tokio::test]
async fn a_slow_download_does_not_hold_acks() {
    let mut wa = Fake::default();
    wa.files.insert("/v/a".into(), Ok(b"x".to_vec()));
    wa.slow = Some(Duration::MAX);
    let mut h = start(wa);
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/a")).await;
    h.events.send(vec![state(1)]).await.unwrap();
    assert_eq!(
        h.next().await.unwrap().seq,
        1,
        "events flow past the download"
    );
    h.say(Command::Ack { seq: 1 }).await;
    drop(h.stdin);
    assert_eq!(
        h.task
            .await
            .expect("stdin closing does not wait on the download")
            .unwrap(),
        Exit::StdinClosed
    );
}

#[tokio::test]
async fn stdin_closing_exits() {
    let h = start(Fake::default());
    let Helper { stdin, task, .. } = h;
    drop(stdin);
    assert_eq!(task.await.unwrap().unwrap(), Exit::StdinClosed);
}

#[tokio::test]
async fn an_event_too_long_for_a_line_is_dropped_not_fatal() {
    let mut h = start(Fake::default());
    h.say(Command::Hello { acked: 0 }).await;
    let chat = ChatRef {
        jid: "64215550101@s.whatsapp.net".into(),
        alt: None,
    };
    let huge = Event::Message {
        chat: chat.clone(),
        id: "BIG".into(),
        sender: chat,
        from_me: false,
        at_ms: 1,
        push_name: None,
        body: Body::Text {
            text: "x".repeat(MAX_LINE + 1),
        },
        history: false,
    };
    h.events.send(vec![huge, state(1)]).await.unwrap();
    assert_eq!(
        h.next().await.unwrap(),
        Envelope {
            seq: 1,
            event: state(1)
        }
    );
}

#[tokio::test]
async fn a_line_brain_cannot_read_is_passed_over() {
    let mut h = start(Fake::default());
    h.stdin.write_all(b"\xff\xfe not utf-8\n").await.unwrap();
    let mut long = vec![b'x'; MAX_LINE + 10];
    long.push(b'\n');
    h.stdin.write_all(&long).await.unwrap();
    h.stdin.write_all(b"{\"type\":\"nope\"}\n").await.unwrap();
    h.say(Command::Hello { acked: 0 }).await;
    h.events.send(vec![state(1)]).await.unwrap();
    assert_eq!(
        h.next().await.unwrap().seq,
        1,
        "the helper read on past all three"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_media_dir_writes_nothing_outside() {
    let mut wa = Fake::default();
    wa.files.insert("/v/a".into(), Ok(b"ogg!".to_vec()));
    let mut h = start(wa);
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.dir.path().join("media")).unwrap();
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/a")).await;
    assert_eq!(
        h.next().await.unwrap().event,
        Event::MediaFailed {
            chat_id: CHAT.into(),
            id: "V1".into(),
            gone: false
        }
    );
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_failed_write_leaves_no_file_at_its_path() {
    let mut wa = Fake::default();
    wa.files.insert("/v/a".into(), Ok(b"ogg!".to_vec()));
    let mut h = start(wa);
    let chat_dir = h.dir.path().join("media").join(CHAT);
    std::fs::create_dir_all(&chat_dir).unwrap();
    std::fs::create_dir(chat_dir.join("V1.ogg")).unwrap();
    h.say(Command::Hello { acked: 0 }).await;
    h.say(download("V1", "/v/a")).await;
    assert!(matches!(
        h.next().await.unwrap().event,
        Event::MediaFailed { gone: false, .. }
    ));
    let names: Vec<_> = std::fs::read_dir(&chat_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["V1.ogg"], "no partial file is left beside it");
}

#[derive(Default)]
struct Panics;

impl Wa for Panics {
    async fn unlink(&self) -> bool {
        std::future::pending().await
    }

    async fn download(&self, _: DownloadKind, _: &MediaRef) -> Result<Vec<u8>, Fetch> {
        panic!("the library fell over")
    }
}

fn start_with<W: Wa>(wa: W) -> (tempfile::TempDir, Helper2) {
    let dir = tempfile::tempdir().unwrap();
    let spool = Spool::open(&dir.path().join("whatsapp.spool")).unwrap();
    let (events, rx) = async_channel::unbounded();
    let (stdin, helper_in) = tokio::io::duplex(1 << 16);
    let (helper_out, stdout) = tokio::io::duplex(1 << 22);
    let data: PathBuf = dir.path().to_path_buf();
    let task = tokio::spawn(async move {
        run(
            Arc::new(wa),
            rx,
            BufReader::new(helper_in),
            helper_out,
            spool,
            &data,
        )
        .await
    });
    (
        dir,
        Helper2 {
            _events: events,
            stdin,
            stdout: BufReader::new(stdout).lines(),
            _task: task,
        },
    )
}

struct Helper2 {
    _events: async_channel::Sender<Batch>,
    stdin: DuplexStream,
    stdout: Lines<BufReader<DuplexStream>>,
    _task: JoinHandle<std::io::Result<Exit>>,
}

#[tokio::test]
async fn a_download_that_panics_still_reports_a_failure() {
    let (_dir, mut h) = start_with(Panics);
    h.stdin
        .write_all(&encode(&Command::Hello { acked: 0 }))
        .await
        .unwrap();
    h.stdin
        .write_all(&encode(&download("V1", "/v/a")))
        .await
        .unwrap();
    let line = h.stdout.next_line().await.unwrap().unwrap();
    assert_eq!(
        decode::<Envelope>(line.as_bytes()).unwrap().event,
        Event::MediaFailed {
            chat_id: CHAT.into(),
            id: "V1".into(),
            gone: false
        }
    );
}

#[tokio::test]
async fn an_unlink_whatsapp_did_not_take_keeps_the_session() {
    let mut h = start(Fake {
        refuses: true,
        ..Fake::default()
    });
    h.say(Command::Unlink).await;
    assert_eq!(h.exit().await, Exit::UnlinkFailed);
}

fn silent() -> Helper {
    start(Fake {
        silent: true,
        ..Fake::default()
    })
}

#[tokio::test(start_paused = true)]
async fn an_unlink_that_hangs_keeps_the_session() {
    let mut h = silent();
    h.say(Command::Unlink).await;
    assert_eq!(h.task.await.unwrap().unwrap(), Exit::UnlinkFailed);
}

#[tokio::test(start_paused = true)]
async fn events_are_spooled_while_an_unlink_waits() {
    let mut h = silent();
    let asked = Instant::now();
    h.say(Command::Hello { acked: 0 }).await;
    h.say(Command::Unlink).await;
    h.wa.asked.notified().await;
    h.events.send(vec![state(1)]).await.unwrap();
    assert_eq!(
        h.next().await.expect("read during the unlink").event,
        state(1)
    );
    assert!(asked.elapsed() < UNLINK_WAIT, "not after giving up on it");
}

#[tokio::test(start_paused = true)]
async fn a_logout_heard_while_unlinking_ends_the_session() {
    let mut h = silent();
    let asked = Instant::now();
    h.say(Command::Unlink).await;
    h.wa.asked.notified().await;
    h.events.send(vec![logged_out()]).await.unwrap();
    assert_eq!(h.exit().await, Exit::SessionEnded);
    assert!(asked.elapsed() < UNLINK_WAIT, "not after giving up on it");
}

/// The answer and the event arrive together, so it is met many times over.
#[tokio::test]
async fn events_queued_as_an_unlink_is_answered_are_spooled() {
    for (refuses, event, want) in [
        (true, logged_out(), Exit::SessionEnded),
        (true, state(1), Exit::UnlinkFailed),
        (false, state(1), Exit::SessionEnded),
    ] {
        for _ in 0..64 {
            let mut h = start(Fake {
                refuses,
                ..Fake::default()
            });
            let (events, queued) = (h.events.0.clone(), event.clone());
            let (stored, mut answered) = tokio::sync::oneshot::channel();
            *h.wa.meanwhile.lock().unwrap() = Some(Box::new(move || {
                let batch = Batch {
                    events: vec![queued],
                    stored: Some(stored),
                };
                events.try_send(batch).unwrap();
            }));
            h.say(Command::Unlink).await;
            assert_eq!(h.task.await.unwrap().unwrap(), want);
            answered.try_recv().expect("stored, not dropped");
            let spool = Spool::open(&h.dir.path().join("whatsapp.spool")).unwrap();
            assert_eq!(spool.pending().len(), 1, "{event:?}");
        }
    }
}

/// The answer and the closed pipe arrive together, so it is met many times over.
#[tokio::test]
async fn an_unlink_answered_as_stdin_closes_keeps_its_answer() {
    for (refuses, want) in [(false, Exit::SessionEnded), (true, Exit::UnlinkFailed)] {
        for _ in 0..64 {
            let h = start(Fake {
                refuses,
                ..Fake::default()
            });
            let Helper {
                mut stdin,
                task,
                wa,
                ..
            } = h;
            stdin.write_all(&encode(&Command::Unlink)).await.unwrap();
            *wa.meanwhile.lock().unwrap() = Some(Box::new(move || drop(stdin)));
            assert_eq!(task.await.unwrap().unwrap(), want);
        }
    }
}

/// The spool is made to fail by a file size limit, which only a process of its own can take.
#[cfg(unix)]
#[test]
fn a_taken_unlink_ends_the_session_though_the_spool_fails() {
    let out = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 1; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().unwrap())
        .args(["run::in_a_full_spool", "--exact", "--ignored"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

/// The answer, the batch and the closed pipe arrive together, so it is met many times over.
#[cfg(unix)]
#[tokio::test]
#[ignore = "run by a_taken_unlink_ends_the_session_though_the_spool_fails"]
async fn in_a_full_spool() {
    let big = Event::Paired {
        jid: "1".repeat(8192),
    };
    for closes in [false, true] {
        for _ in 0..64 {
            let h = start(Fake::default());
            let Helper {
                dir: _dir,
                events,
                mut stdin,
                task,
                wa,
                ..
            } = h;
            let (queue, batch) = (events.0.clone(), big.clone());
            stdin.write_all(&encode(&Command::Unlink)).await.unwrap();
            let held = Arc::new(Mutex::new(Some(stdin)));
            let pipe = held.clone();
            *wa.meanwhile.lock().unwrap() = Some(Box::new(move || {
                queue.try_send(vec![batch].into()).unwrap();
                if closes {
                    drop(pipe.lock().unwrap().take());
                }
            }));
            assert_eq!(task.await.unwrap().unwrap(), Exit::SessionEnded);
        }
    }
}

#[tokio::test]
async fn a_client_that_stops_as_an_unlink_is_taken_ends_the_session() {
    for _ in 0..64 {
        let h = start(Fake::default());
        let events = h.events.0.clone();
        *h.wa.meanwhile.lock().unwrap() = Some(Box::new(move || {
            events.close();
        }));
        let mut h = h;
        h.say(Command::Unlink).await;
        assert_eq!(h.exit().await, Exit::SessionEnded);
    }
}

/// Takes the first unlink when told to, and refuses any after it: the device is gone by then.
#[derive(Default)]
struct Once {
    asked: AtomicBool,
    answer: Arc<tokio::sync::Notify>,
}

impl Wa for Once {
    async fn unlink(&self) -> bool {
        if self.asked.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.answer.notified().await;
        true
    }

    async fn download(&self, _: DownloadKind, _: &MediaRef) -> Result<Vec<u8>, Fetch> {
        Err(Fetch::Gone)
    }
}

#[tokio::test(start_paused = true)]
async fn a_second_unlink_is_ignored_while_one_is_out() {
    let wa = Once::default();
    let answer = wa.answer.clone();
    let (_dir, mut h) = start_with(wa);
    for c in [Command::Unlink, Command::Unlink] {
        h.stdin.write_all(&encode(&c)).await.unwrap();
    }
    // The paused clock moves only once run has read both and is idle.
    tokio::time::sleep(Duration::from_secs(1)).await;
    answer.notify_one();
    assert_eq!(h._task.await.unwrap().unwrap(), Exit::SessionEnded);
}

#[tokio::test(start_paused = true)]
async fn stdin_closing_while_unlinking_keeps_the_session() {
    let mut h = silent();
    let asked = Instant::now();
    h.say(Command::Unlink).await;
    let Helper { stdin, task, .. } = h;
    drop(stdin);
    assert_eq!(task.await.unwrap().unwrap(), Exit::UnlinkFailed);
    assert!(asked.elapsed() < UNLINK_WAIT, "not after giving up on it");
}

#[tokio::test]
async fn a_batch_is_answered_once_it_is_spooled() {
    let h = start(Fake::default());
    let (tx, rx) = tokio::sync::oneshot::channel();
    h.events
        .0
        .send(Batch {
            events: vec![state(1)],
            stored: Some(tx),
        })
        .await
        .unwrap();
    rx.await.expect("stored, not dropped");
    let spool = std::fs::read_to_string(h.dir.path().join("whatsapp.spool")).unwrap();
    assert!(spool.lines().count() >= 2, "the line is in the spool first");
}

#[tokio::test]
async fn events_queued_when_brain_leaves_are_still_spooled() {
    let h = start(Fake::default());
    for n in 1..=50 {
        h.events.send(vec![state(n)]).await.unwrap();
    }
    drop(h.stdin);
    assert_eq!(h.task.await.unwrap().unwrap(), Exit::StdinClosed);
    let spool = Spool::open(&h.dir.path().join("whatsapp.spool")).unwrap();
    assert_eq!(spool.pending().len(), 50);
}

fn logged_out() -> Event {
    Event::State {
        state: ConnState::LoggedOut {
            reason: "replaced".into(),
        },
    }
}

/// brain may be gone by the time the session ends, and its credentials are dead either way.
#[tokio::test]
async fn a_logged_out_state_ends_the_session_when_stdout_is_closed() {
    let mut h = start(Fake::default());
    h.say(Command::Hello { acked: 0 }).await;
    h.events.send(vec![state(1)]).await.unwrap();
    assert_eq!(h.next().await.unwrap().seq, 1, "hello is in");
    drop(h.stdout);
    h.events.send(vec![logged_out()]).await.unwrap();
    assert_eq!(h.task.await.unwrap().unwrap(), Exit::SessionEnded);
}

/// Either side may be taken first, so it is met many times over.
#[tokio::test]
async fn a_logged_out_state_queued_as_stdin_closes_ends_the_session() {
    for _ in 0..64 {
        let h = start(Fake::default());
        h.events.send(vec![logged_out()]).await.unwrap();
        drop(h.stdin);
        assert_eq!(h.task.await.unwrap().unwrap(), Exit::SessionEnded);
    }
}

/// The batch that says logged out may be the one the spool cannot take, on a full disk. A file
/// size limit of nothing stands in for that, and it is the whole process's, so the run is made in
/// a run of this test under it.
#[cfg(unix)]
#[tokio::test]
async fn a_logged_out_state_the_spool_cannot_take_ends_the_session() {
    if let Some(dir) = std::env::var_os("SPOOL_IN") {
        let dir = PathBuf::from(dir);
        let spool = Spool::open(&dir.join("whatsapp.spool")).unwrap();
        let (events, rx) = async_channel::unbounded();
        let (_stdin, helper_in) = tokio::io::duplex(64);
        let (helper_out, _stdout) = tokio::io::duplex(64);
        events.send(Batch::from(vec![logged_out()])).await.unwrap();
        let wa = Arc::new(Fake::default());
        let exit = run(wa, rx, BufReader::new(helper_in), helper_out, spool, &dir).await;
        assert_eq!(exit.unwrap(), Exit::SessionEnded);
        // And queued as stdin closes, met many times over.
        for _ in 0..64 {
            let spool = Spool::open(&dir.join("whatsapp.spool")).unwrap();
            let (events, rx) = async_channel::unbounded();
            let (stdin, helper_in) = tokio::io::duplex(64);
            let (helper_out, _stdout) = tokio::io::duplex(64);
            events.send(Batch::from(vec![logged_out()])).await.unwrap();
            drop(stdin);
            let wa = Arc::new(Fake::default());
            let exit = run(wa, rx, BufReader::new(helper_in), helper_out, spool, &dir).await;
            assert_eq!(exit.unwrap(), Exit::SessionEnded);
        }
        // One that is no logout is not passed over, queued or taken: the helper stops on it.
        for _ in 0..64 {
            let spool = Spool::open(&dir.join("whatsapp.spool")).unwrap();
            let (events, rx) = async_channel::unbounded();
            let (stdin, helper_in) = tokio::io::duplex(64);
            let (helper_out, _stdout) = tokio::io::duplex(64);
            events.send(Batch::from(vec![state(1)])).await.unwrap();
            drop(stdin);
            let wa = Arc::new(Fake::default());
            let exit = run(wa, rx, BufReader::new(helper_in), helper_out, spool, &dir).await;
            assert!(exit.is_err(), "{exit:?}");
        }
        return;
    }
    let d = tempfile::tempdir().unwrap();
    Spool::open(&d.path().join("whatsapp.spool")).unwrap();
    let run = std::process::Command::new("sh")
        .args([
            "-c",
            "trap '' XFSZ && ulimit -f 0 && exec \"$0\" --exact \"$1\"",
        ])
        .arg(std::env::current_exe().unwrap())
        .arg("run::a_logged_out_state_the_spool_cannot_take_ends_the_session")
        .env("SPOOL_IN", d.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    // A name that no longer matches runs nothing and succeeds.
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
}

#[tokio::test]
async fn a_client_that_stops_closes_the_events_after_the_last_of_them() {
    let (library, rx) = async_channel::unbounded();
    let (events, out) = async_channel::unbounded();
    library.send(7).await.unwrap();
    // The durability hook holds a sender too, so only closing the channel ends it.
    let hook = events.clone();
    forward(rx, std::future::ready(()), events, |n| vec![state(n)]).await;
    assert_eq!(
        out.try_recv().expect("the last one arrives").events,
        [state(7)]
    );
    assert!(
        out.is_closed() && hook.is_closed(),
        "then the channel is closed"
    );
}
