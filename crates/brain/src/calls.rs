//! What brain keeps of each tool call an AI makes, in the trace store: what was asked and how much
//! came back. No reply is kept, nor the words of a note being written. The notes a reply named are
//! the call's sources, so a note that is removed takes the calls that named it with it.

use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use brain_index::activity::{self, readable};
use brain_index::{Asker, Index};
use brain_note::Vault;
use brain_note::floor::floors_enabled;
use brain_platform::dirs::Dirs;
use brain_reflex::TRACES;
use brain_reflex::trace::{Call, Error, Kind, Reply, Store};
use jiff::Timestamp;
use serde::Serializer;
use serde_json::{Value, json};

use crate::config::Config;
use crate::import::Archive;
use crate::room;

/// The name a tool call's run goes under, among the hooks' and the memory passes'.
const RUN: &str = "mcp";

/// How long a reply waits for its own record: another writer holding the store is waited on for
/// five seconds, and a reply is not.
const WAIT: Duration = Duration::from_secs(1);

/// How long the server's exit waits for the queue, all of it: one record's own wait for a held
/// store, and a second more.
const LAST_WAIT: Duration = Duration::from_secs(6);

/// The most characters an argument is kept with; longer is no question or name.
const LONGEST: usize = 2_000;

/// What is kept of words that are or become a note: how many there were.
fn count(text: &str) -> String {
    format!("{} characters", text.chars().count())
}

pub fn counted<S: Serializer>(text: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&count(text))
}

pub fn counted_if_given<S: Serializer>(text: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    match text {
        Some(text) => counted(text, s),
        None => s.serialize_none(),
    }
}

/// Writes the records of calls on one thread, one at a time in the order sent, so calls are listed
/// in that order however long the store is busy.
pub struct Records {
    jobs: mpsc::Sender<Job>,
    /// Calls queued and not written: still waiting, or failed.
    unwritten: Arc<AtomicUsize>,
}

type Job = Box<dyn FnOnce() + Send>;

impl Records {
    pub fn start() -> std::io::Result<Records> {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::Builder::new().spawn(move || {
            for job in queue {
                // One record that panics costs itself, and the next is still written.
                let _ = panic::catch_unwind(AssertUnwindSafe(job));
            }
        })?;
        Ok(Records {
            jobs,
            unwritten: Arc::default(),
        })
    }

    /// Queues `job`; what comes back hears when it has run. A job that panics ends the wait at
    /// once.
    fn queue(&self, job: impl FnOnce() + Send + 'static) -> mpsc::Receiver<()> {
        let (done, waiting) = mpsc::channel();
        // The writer lasts as long as `jobs`, so the send cannot fail.
        let _ = self.jobs.send(Box::new(move || {
            job();
            let _ = done.send(());
        }));
        waiting
    }

    /// Records one call and the reply it got, waiting a moment for it. What cannot be written is
    /// said and never changes the reply.
    pub fn record(
        &self,
        data: &Path,
        door: &'static str,
        tool: &'static str,
        mut args: Value,
        out: &Result<String, String>,
        by: &Asker,
    ) {
        let (reply, failed) = match out {
            Ok(reply) => (reply, false),
            Err(said) => (said, true),
        };
        for (key, value) in args.as_object_mut().into_iter().flatten() {
            // A refused room or name may be anything, a note's words among them.
            let refused = failed && matches!(key.as_str(), "room" | "as" | "owes");
            if let Value::String(text) = value
                && (refused || text.chars().count() > LONGEST)
            {
                *value = count(text).into();
            }
        }
        let data = data.to_path_buf();
        let mut request = json!({ "door": door, "args": args });
        if floors_enabled() {
            let (tier, provider, person) = activity::kept(by);
            request["by"] = json!({ "tier": tier, "provider": provider, "person": person });
        }
        let response = json!({ "bytes": reply.len(), "error": failed });
        let sources = named(reply);
        let unwritten = Arc::clone(&self.unwritten);
        unwritten.fetch_add(1, Ordering::SeqCst);
        let written = self.queue(move || {
            let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
            let mut call = Call::new(Kind::Tool, tool, &request);
            // Written with the request, so no row is ever without the notes a purge finds it by.
            call.sources = &sources;
            let mut run = brain_reflex::record(&data, RUN);
            // A recording run answers with what it was given, so there is nothing to read back.
            let _ = run.call(call, || Ok(Reply::new(response)));
            // A store that would not open gives a run that records nothing and finishes well.
            let recording = run.id().is_some();
            match run.finish() {
                Ok(()) if recording => {
                    unwritten.fetch_sub(1, Ordering::SeqCst);
                }
                Ok(()) => {}
                Err(e) => eprintln!("brain: this {tool} call was not traced: {e}"),
            }
        });
        let _ = written.recv_timeout(WAIT);
    }

    /// Waits for the records still queued, for one bounded time in all, and says how many calls
    /// were left unwritten.
    pub fn flush(&self) {
        let _ = self.queue(|| {}).recv_timeout(LAST_WAIT);
        let left = self.unwritten.load(Ordering::SeqCst);
        if left > 0 {
            // A client that has quit may have closed stderr, which is no reason to panic.
            let _ = writeln!(std::io::stderr(), "brain: call records not written: {left}");
        }
    }
}

/// The notes, posts and past sessions a reply named, as a purge knows them. Their own text is
/// escaped, so only brain's own elements read like this.
fn named(reply: &str) -> Vec<String> {
    let sessions = reply
        .split("<session id=\"")
        .skip(1)
        .filter_map(|rest| Some(format!("session:{}", rest.split_once('"')?.0)));
    // A set: one reply can name one note twice, as due and as left open.
    let ids: BTreeSet<uuid::Uuid> = ["<note id=\"", "<post id=\""]
        .into_iter()
        .flat_map(|tag| reply.split(tag).skip(1))
        .filter_map(|rest| rest.get(..36)?.parse().ok())
        .collect();
    let sessions: BTreeSet<String> = sessions.collect();
    let notes = ids.iter().map(|id| format!("note:{id}"));
    notes.chain(sessions).collect()
}

/// The last `n` tool calls recorded of those `reader` may read, newest first, each saying which of
/// its notes are archived.
pub fn last(dirs: &Dirs, n: usize, reader: &Asker) -> anyhow::Result<Vec<Value>> {
    let path = dirs.data.join(TRACES);
    // Opening would make the file.
    if !path.exists() {
        return Ok(Vec::new());
    }
    listed(dirs, &path, &Index::open_as_owner(&dirs.data)?, n, reader)
}

/// `last`, from the traces at `path` and the notes `index` holds.
fn listed(
    dirs: &Dirs,
    path: &Path,
    index: &Index,
    n: usize,
    reader: &Asker,
) -> anyhow::Result<Vec<Value>> {
    // What is under a floor the reader does not meet is as gone to it as what is not there.
    reader.apply(index)?;
    let store = Store::open(path)?;
    let archive = Archive::load(dirs)?;
    // Archived: set aside by brain and held by no note the reader may read now.
    let archived = |id: &str| -> anyhow::Result<bool> {
        Ok(match uuid::Uuid::parse_str(id) {
            Ok(uuid) if archive.names(id) => index.path_of(&uuid)?.is_none(),
            _ => false,
        })
    };
    // A post no pass has read, a room copy or a slip is in no index: it is judged where it is,
    // with the rooms read once, and only when a note neither holds is named.
    let mut posts: Option<room::PostIds> = None;
    let mut kept_back = |id: &str| -> anyhow::Result<bool> {
        if let Some(held) = index.note_kept_from_ai(id, archive.place_of(id))? {
            return Ok(held);
        }
        if posts.is_none() {
            let vault = Vault::open(&Config::load(dirs)?.vault)?;
            posts = Some(room::ids_open_to_models(&vault)?);
        }
        let posts = posts.as_ref().expect("just read");
        let open = posts.open.get(id).copied();
        // One no room holds is a note written since the last pass, or one long gone. Where a post
        // or a room could not be read, it may be that post's, so only a post read open frees it.
        Ok(if posts.whole {
            open == Some(false)
        } else {
            open != Some(true)
        })
    };
    let mut out = Vec::new();
    for run in store.runs()?.iter().filter(|r| r.name == RUN) {
        if out.len() == n {
            break;
        }
        let at = Timestamp::from_nanosecond(run.started_ns.into())?;
        // A prune or a purge may take a run while the list is read.
        let spans = match store.spans(&run.id) {
            Err(Error::NoSuchRun) => continue,
            spans => spans?,
        };
        // One call to a run; a run cut short before it holds none.
        for span in spans {
            let request = span.request.unwrap_or_default();
            let word = |key: &str| request["by"][key].as_str();
            let by = activity::asked(word("tier"), word("provider"), word("person"));
            if !readable(by.as_ref(), reader) {
                continue;
            }
            let response = span.response.unwrap_or_default();
            // A note tagged `no-ai` since, or gone with the tag, is named to the person alone.
            let mut notes = Vec::new();
            for id in span.sources.iter().filter_map(|s| s.strip_prefix("note:")) {
                if reader.is_person() || !kept_back(id)? {
                    notes.push(id);
                }
            }
            let mut aside = Vec::new();
            for id in &notes {
                if archived(id)? {
                    aside.push(*id);
                }
            }
            out.push(json!({
                "at": at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
                "door": request["door"],
                "tool": span.name,
                "args": request["args"],
                "reply_bytes": response["bytes"],
                "error": response["error"],
                "notes": notes,
                "archived": aside,
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;

    /// A note set aside once, back since and now under a floor, is told from one still set aside
    /// by the person alone: to a tool below the floor both are gone.
    #[cfg(debug_assertions)]
    #[test]
    fn a_note_under_a_floor_is_listed_to_a_caller_below_as_one_that_is_gone() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(&home.path().join("home"));
        create_dir_private(&dirs.data).unwrap();
        let root = home.path().join("vault");
        create_dir_private(&root).unwrap();
        let put = |rel: &str, text: &str| {
            write_atomic(&root, Path::new(rel), text.as_bytes(), Privacy::Normal).unwrap();
        };
        let (floored, gone) = (
            "0195f2e0-0000-7000-8000-000000000001",
            "0195f2e0-0000-7000-8000-000000000002",
        );
        put(
            "retainers/fees.md",
            &format!("---\nid: {floored}\n---\nPaid monthly.\n"),
        );
        put(
            "retainers/.brain-floor.toml",
            "id = \"f1\"\nmin_tier = \"commercial\"\n",
        );
        let vault = Vault::open(&root).unwrap();
        create_dir_private(&dirs.config).unwrap();
        let config = toml::to_string(&Config::new(root.clone(), "riley".into())).unwrap();
        write_atomic(
            &dirs.config,
            Path::new("config.toml"),
            config.as_bytes(),
            Privacy::Private,
        )
        .unwrap();
        let now = SystemClock.now();
        crate::daemon::writer_index(&dirs, &vault, now)
            .unwrap()
            .reindex(&vault, now)
            .unwrap();
        let aside = [floored, gone].map(|id| {
            json!({ "key": format!("memory/desk/{id}.md"), "path": format!("_archive/{id}.md"),
                    "id": id, "src_hash": "a", "dst_hash": "a", "was": "", "from": home.path(),
                    "vault": root })
        });
        write_atomic(
            &dirs.data,
            Path::new("follow-archive.json"),
            json!(aside).to_string().as_bytes(),
            Privacy::Private,
        )
        .unwrap();
        let request = json!({ "door": "other", "args": {}, "by": { "tier": "unknown" } });
        let sources = [format!("note:{floored}"), format!("note:{gone}")];
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        let mut call = Call::new(Kind::Tool, "search_my_brain", &request);
        call.sources = &sources;
        let mut run = brain_reflex::record(&dirs.data, RUN);
        run.call(call, || {
            Ok(Reply::new(json!({ "bytes": 1, "error": false })))
        })
        .unwrap();
        run.finish().unwrap();

        let archived = |reader: &Asker| {
            let index = Index::open_as_owner(&dirs.data)
                .unwrap()
                .with_floors(true)
                .unwrap();
            let calls = listed(&dirs, &dirs.data.join(TRACES), &index, 1, reader).unwrap();
            calls[0]["archived"].clone()
        };
        assert_eq!(archived(&Asker::Person), json!([gone]));
        assert_eq!(archived(&Asker::Unknown), json!([floored, gone]));
    }

    #[test]
    fn a_record_that_panics_leaves_the_writer_for_the_next() {
        let records = Records::start().unwrap();
        let _ = records
            .queue(|| panic!("a record that cannot be written"))
            .recv();
        assert!(records.queue(|| {}).recv().is_ok());
    }
}
