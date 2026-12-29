//! The helper's one loop: library events into the spool and out to brain once brain has said
//! hello, brain's commands in, and downloads on tasks of their own so an ack or a shutdown never
//! waits on one.

use brain_platform::fs::{Privacy, write_atomic};
use brain_whatsapp_wire::line::{MAX_LINE, decode, encode};
use brain_whatsapp_wire::proto::{
    Command, ConnState, DownloadKind, Envelope, Event, MediaRef, UNLINK_WAIT,
};
use brain_whatsapp_wire::spool::Spool;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::{Id, JoinSet};

/// How many downloads run at once; more wait their turn.
const DOWNLOADS: usize = 4;

/// What the helper needs of the WhatsApp client.
pub trait Wa: Send + Sync + 'static {
    /// Asks WhatsApp to drop this device: true only when it did.
    fn unlink(&self) -> impl Future<Output = bool> + Send;
    fn download(
        &self,
        kind: DownloadKind,
        media: &MediaRef,
    ) -> impl Future<Output = Result<Vec<u8>, Fetch>> + Send;
}

/// Why a download brought nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// It never will: the reference expired or the media was deleted.
    Gone,
    /// It may yet: brain asks again on its next connection.
    Failed,
}

/// Why `run` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// brain closed the pipe: it is stopping, or let the lease go.
    StdinClosed,
    /// The session is over: unlinked, logged out, locked or replaced. Its credentials are dead,
    /// so the caller deletes them.
    SessionEnded,
    /// WhatsApp did not take the unlink, so the phone still lists this device and the session
    /// stays.
    UnlinkFailed,
}

/// Events for the spool, in arrival order. `stored` hears once they are spooled, which is
/// when the library may tell WhatsApp they arrived.
pub struct Batch {
    pub events: Vec<Event>,
    pub stored: Option<tokio::sync::oneshot::Sender<()>>,
}

impl From<Vec<Event>> for Batch {
    fn from(events: Vec<Event>) -> Batch {
        Batch {
            events,
            stored: None,
        }
    }
}

struct Want {
    chat_id: String,
    id: String,
    kind: DownloadKind,
    media: MediaRef,
}

pub async fn run<W: Wa>(
    wa: Arc<W>,
    events: async_channel::Receiver<Batch>,
    mut stdin: impl AsyncBufRead + Unpin,
    mut stdout: impl AsyncWrite + Unpin,
    mut spool: Spool,
    data_dir: &Path,
) -> io::Result<Exit> {
    let mut commands = Reader::default();
    let mut hello = false;
    // The unlink in flight, on a task of its own so events are still spooled.
    let mut unlinking: JoinSet<bool> = JoinSet::new();
    let mut fetching: JoinSet<Event> = JoinSet::new();
    // Each running download's message, so one whose task fails still answers.
    let mut running: HashMap<Id, (String, String)> = HashMap::new();
    let mut waiting: VecDeque<Want> = VecDeque::new();
    loop {
        let out = tokio::select! {
            batch = events.recv() => {
                let Ok(Batch { events: batch, stored }) = batch else {
                    if taken(&mut unlinking) {
                        return Ok(Exit::SessionEnded);
                    }
                    return Err(io::Error::other("the WhatsApp client stopped"));
                };
                let ended = ends(&batch);
                let out = match append(&mut spool, &batch) {
                    Ok(out) => out,
                    // Dead credentials go even when the spool cannot say why.
                    Err(_) if ended || taken(&mut unlinking) => return Ok(Exit::SessionEnded),
                    Err(e) => return Err(e),
                };
                if let Some(s) = stored {
                    let _ = s.send(());
                }
                if ended {
                    // The session is over whether or not brain is there to hear it.
                    if hello && write(&mut stdout, &out).await.is_err() {
                        log::warn!("brain was not told the session ended");
                    }
                    return Ok(Exit::SessionEnded);
                }
                out
            }
            read = commands.next(&mut stdin) => {
                let Some(line) = read? else {
                    let asked = !unlinking.is_empty();
                    // An unlink answered as the pipe closed may not be joined yet.
                    let taken = taken(&mut unlinking);
                    let ended = drain(&events, &mut spool).map(|(ended, _)| ended);
                    return Ok(if taken || ended? {
                        Exit::SessionEnded
                    } else if asked {
                        Exit::UnlinkFailed
                    } else {
                        Exit::StdinClosed
                    });
                };
                match decode::<Command>(&line) {
                    Ok(Command::Hello { acked }) => {
                        hello = true;
                        spool.hello(acked)?
                    }
                    Ok(Command::Ack { seq }) => {
                        spool.ack(seq)?;
                        continue;
                    }
                    // A second one would be refused once the first removed the device.
                    Ok(Command::Unlink) if !unlinking.is_empty() => continue,
                    Ok(Command::Unlink) => {
                        let wa = wa.clone();
                        unlinking.spawn(async move {
                            tokio::time::timeout(UNLINK_WAIT, wa.unlink()).await == Ok(true)
                        });
                        continue;
                    }
                    Ok(Command::Download { chat_id, id, kind, media }) => {
                        waiting.push_back(Want { chat_id, id, kind, media });
                        Vec::new()
                    }
                    _ => {
                        log::warn!("brain sent a line the helper can't read");
                        continue;
                    }
                }
            }
            Some(taken) = unlinking.join_next() => {
                // What is queued is spooled and answered first: the session may not outlive this.
                let ended = drain(&events, &mut spool);
                let ended = match ended {
                    Ok((ended, out)) => {
                        // brain stores these before it forgets the account. A brain that has
                        // gone is sent them from the spool by the next helper.
                        if hello && write(&mut stdout, &out).await.is_err() {
                            log::warn!("brain was not sent the last events");
                        }
                        Ok(ended)
                    }
                    Err(e) => Err(e),
                };
                // A logout already queued may be why the unlink was not taken. A taken unlink ends
                // the session even when the spool fails.
                return Ok(if matches!(taken, Ok(true)) || ended? {
                    Exit::SessionEnded
                } else {
                    log::warn!("WhatsApp did not take the unlink; the session stays");
                    Exit::UnlinkFailed
                });
            }
            Some(done) = fetching.join_next_with_id(), if !fetching.is_empty() => {
                let event = match done {
                    Ok((task, e)) => {
                        running.remove(&task);
                        e
                    }
                    Err(err) => {
                        log::warn!("a download task failed");
                        let (chat_id, id) = running.remove(&err.id()).unwrap_or_default();
                        Event::MediaFailed { chat_id, id, gone: false }
                    }
                };
                append(&mut spool, &[event])?
            }
        };
        while fetching.len() < DOWNLOADS {
            let Some(w) = waiting.pop_front() else { break };
            let (wa, dir) = (wa.clone(), data_dir.to_path_buf());
            let key = (w.chat_id.clone(), w.id.clone());
            let task = fetching.spawn(async move { fetch(&*wa, w, &dir).await });
            running.insert(task.id(), key);
        }
        if hello {
            write(&mut stdout, &out).await?;
        }
    }
}

/// Whether an unlink has been answered, and WhatsApp took it: the credentials are dead then.
fn taken(unlinking: &mut JoinSet<bool>) -> bool {
    matches!(unlinking.try_join_next(), Some(Ok(true)))
}

/// Spools what the library already reported, before the helper goes: whether any of it says
/// the session is over, and the lines it made.
fn drain(
    events: &async_channel::Receiver<Batch>,
    spool: &mut Spool,
) -> io::Result<(bool, Vec<Envelope>)> {
    let mut ended = false;
    let mut out = Vec::new();
    while let Ok(b) = events.try_recv() {
        ended |= ends(&b.events);
        match append(spool, &b.events) {
            Ok(made) => out.extend(made),
            // Dead credentials go even when the spool cannot say why.
            Err(_) if ended => break,
            Err(e) => return Err(e),
        }
        if let Some(s) = b.stored {
            let _ = s.send(());
        }
    }
    Ok((ended, out))
}

/// Whether these events say the session is over.
fn ends(events: &[Event]) -> bool {
    events.iter().any(|e| {
        matches!(
            e,
            Event::State {
                state: ConnState::LoggedOut { .. }
            }
        )
    })
}

/// brain's commands, a line at a time, holding at most `MAX_LINE` bytes of one: the rest of a
/// longer line is read and dropped, and the line reads as nothing.
#[derive(Default)]
struct Reader {
    line: Vec<u8>,
    long: bool,
}

impl Reader {
    /// The next line, or None at the end of input. Cancel-safe: a read cut short by another
    /// branch keeps what it read for the next call.
    async fn next(&mut self, r: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<Vec<u8>>> {
        loop {
            let room = (MAX_LINE - self.line.len()) as u64;
            if (&mut *r)
                .take(room)
                .read_until(b'\n', &mut self.line)
                .await?
                == 0
            {
                return Ok(None);
            }
            if self.line.ends_with(b"\n") {
                let line = std::mem::take(&mut self.line);
                return Ok(Some(if std::mem::take(&mut self.long) {
                    Vec::new()
                } else {
                    line
                }));
            }
            if self.line.len() == MAX_LINE {
                self.line.clear();
                self.long = true;
            }
        }
    }
}

/// Spools each event, dropping only one too long for a line, so no event stops the rest.
fn append(spool: &mut Spool, events: &[Event]) -> io::Result<Vec<Envelope>> {
    // One write and one sync for the batch; event by event only when one is too long.
    match spool.append(events) {
        Err(err) if err.kind() == io::ErrorKind::InvalidInput => {}
        done => return done,
    }
    let mut out = Vec::with_capacity(events.len());
    for e in events {
        match spool.append(std::slice::from_ref(e)) {
            Ok(env) => out.extend(env),
            Err(err) if err.kind() == io::ErrorKind::InvalidInput => {
                log::warn!("an event too long for a line was dropped");
            }
            Err(err) => return Err(err),
        }
    }
    Ok(out)
}

async fn write(stdout: &mut (impl AsyncWrite + Unpin), out: &[Envelope]) -> io::Result<()> {
    for e in out {
        stdout.write_all(&encode(e)).await?;
    }
    stdout.flush().await
}

/// One download, written privately to the path `media_path` builds, or the reason it wasn't.
async fn fetch<W: Wa>(wa: &W, w: Want, data_dir: &Path) -> Event {
    let failed = |gone| Event::MediaFailed {
        chat_id: w.chat_id.clone(),
        id: w.id.clone(),
        gone,
    };
    let ext = match w.kind {
        DownloadKind::Voice => "ogg",
        DownloadKind::Image => "jpg",
        DownloadKind::Video => "mp4",
        DownloadKind::Sticker => "webp",
        DownloadKind::Document => "bin",
    };
    let Some(path) = crate::media::media_path(data_dir, &w.chat_id, &w.id, ext) else {
        log::warn!("a download named a path the helper refuses");
        return failed(true);
    };
    let bytes = match wa.download(w.kind, &w.media).await {
        Ok(b) => b,
        Err(Fetch::Gone) => return failed(true),
        Err(Fetch::Failed) => return failed(false),
    };
    let len = bytes.len() as u64;
    let (dir, at) = (data_dir.to_path_buf(), path.clone());
    match tokio::task::spawn_blocking(move || save(&dir, &at, &bytes)).await {
        Ok(Ok(())) => Event::MediaReady {
            chat_id: w.chat_id.clone(),
            id: w.id.clone(),
            path: path.to_string_lossy().into_owned(),
            bytes: len,
        },
        _ => {
            log::warn!("a download could not be written");
            failed(false)
        }
    }
}

/// Writes a fetched file beside its path and renames it into place, so a failed write leaves
/// nothing at the path. The directory it lands in must be the real `media/<chat>` under the
/// data dir: a link anywhere on the way out is refused.
fn save(data_dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no directory"))?;
    let inside = dir.strip_prefix(data_dir).map_err(io::Error::other)?;
    let mut on_the_way = data_dir.to_path_buf();
    for part in inside {
        on_the_way.push(part);
        if std::fs::symlink_metadata(&on_the_way).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::other("the media directory is a link"));
        }
    }
    brain_platform::fs::create_dir_private(dir)?;
    if dir.canonicalize()? != data_dir.canonicalize()?.join(inside) {
        return Err(io::Error::other("the media directory leads elsewhere"));
    }
    let rel = path
        .strip_prefix(data_dir)
        .map_err(|_| io::Error::other("the media file is outside the data directory"))?;
    write_atomic(data_dir, rel, bytes, Privacy::Private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn a_line_too_long_is_never_held_whole() {
        let (mut brain, helper) = tokio::io::duplex(4 * MAX_LINE);
        let mut stdin = tokio::io::BufReader::new(helper);
        let mut commands = Reader::default();
        brain.write_all(&vec![b'x'; 3 * MAX_LINE]).await.unwrap();
        let waiting =
            tokio::time::timeout(Duration::from_millis(200), commands.next(&mut stdin)).await;
        assert!(waiting.is_err(), "the line has not ended");
        assert!(
            commands.line.len() <= MAX_LINE,
            "held {} bytes",
            commands.line.len()
        );
        brain
            .write_all(b"x\n{\"type\":\"unlink\"}\n")
            .await
            .unwrap();
        assert_eq!(
            commands.next(&mut stdin).await.unwrap(),
            Some(Vec::new()),
            "the long line reads as nothing"
        );
        assert_eq!(
            commands.next(&mut stdin).await.unwrap().as_deref(),
            Some(&b"{\"type\":\"unlink\"}\n"[..])
        );
    }
}
