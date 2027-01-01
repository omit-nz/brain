//! A run of a script plugin. `run` starts brain again as `plugin-host` and kills it at the deadline,
//! since a script can sit in a built in call that the engine cannot interrupt. `host` is what runs
//! there: QuickJS with two calls into brain and nothing else.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail, ensure};
use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::process;
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Module, Object, Runtime, Value};
use serde::{Deserialize, Serialize};

use super::notes::{ScriptNote, notes};
use super::steps::Steps;
use super::{approved, named};
use crate::config::Config;
use crate::daemon::test_ms;
use crate::extension;

const DEADLINE: Duration = Duration::from_secs(10);
const MEMORY: usize = 64 << 20;
const STACK: usize = 512 << 10;
const MOST_ADDS: usize = 100;
const LONGEST_TITLE: usize = 500;
/// The notes a run hands its script, in bytes: well inside what the engine can hold.
const MOST_NOTES: usize = 4 << 20;
/// What the engine holds for a line besides its words, so a note of many tiny lines costs more.
const LEAST_LINE: usize = 16;

/// What begins the error of a script's own failure, which may quote a note.
pub const SCRIPT_FAILED: &str = "the plugin's script failed: ";

/// The script is handed these two and builds nothing else: strings in, strings out.
const PRELUDE: &str = "(notes, add, refuse) => {
  const kept = (call) => {
    try { return call(); } catch (e) {
      let why = 'a call failed';
      try { why = String(e?.message ?? e).toWellFormed(); } finally { refuse(why); }
      throw e;
    }
  };
  return {
    newNotes: async (folder) => kept(() => JSON.parse(notes(String(folder)))),
    work: { add: async (step) => kept(() => {
      const ref = step.ref ?? '';
      if (typeof ref !== 'string') throw new TypeError('a ref is text');
      return add(String(step.title ?? '').toWellFormed(), ref.toWellFormed());
    }) },
  };
}";

#[derive(Debug, Serialize, Deserialize)]
pub struct Ran {
    /// The notes the script was given.
    pub read: usize,
    /// The titles of the steps it added.
    pub added: Vec<String>,
    /// Notes or steps were left for the next run.
    pub more: bool,
    /// Why brain refused a call the script went on from: its notes are read again.
    pub refused: Option<String>,
    /// Notes larger than a whole run, which are never given.
    pub too_large: usize,
}

/// Runs the plugin `name` for the tool `asking`, in a process of its own.
pub fn run(name: &str, asking: Option<&str>) -> anyhow::Result<Ran> {
    ensure!(extension::plain(name), "{name:?} is not a plugin's name");
    let deadline = test_ms("BRAIN_TEST_PLUGIN_DEADLINE_MS").unwrap_or(DEADLINE);
    let mut child = host_command(&std::env::current_exe()?, name, asking)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting the plugin's process")?;
    // Read while it runs: a full pipe would hold it until the deadline.
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut held = String::new();
            pipe.read_to_string(&mut held).map(|_| held)
        })
    };
    let out = read(Box::new(child.stdout.take().context("no output")?));
    let err = read(Box::new(child.stderr.take().context("no error output")?));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= deadline {
            child.kill()?;
            child.wait()?;
            bail!(
                "the plugin {name:?} ran for more than {} seconds and was stopped",
                deadline.as_secs_f32()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let joined = |t: std::thread::JoinHandle<std::io::Result<String>>| {
        t.join()
            .map_err(|_| anyhow!("reading the plugin's process"))
    };
    let (out, err) = (joined(out)??, joined(err)??);
    ensure!(status.success(), "{}", err.trim());
    serde_json::from_str(&out).with_context(|| format!("the plugin did not run: {}", out.trim()))
}

fn host_command(brain: &Path, name: &str, asking: Option<&str>) -> Command {
    let mut command = process::tool(brain);
    command.args(["plugin-host", name]);
    // Not `--caller`: every user on the computer can read a command line. And never one this
    // process inherited, which is not who asked.
    match asking {
        Some(id) => command.env("BRAIN_CALLER", id),
        None => command.env_remove("BRAIN_CALLER"),
    };
    command
}

/// What one run holds while its script runs.
struct Host {
    steps: Steps,
    notes: Vec<(String, Vec<ScriptNote>)>,
    given: BTreeMap<String, String>,
    added: Vec<String>,
    adds: bool,
    /// Why a call was first refused: the notes are read again even if the script goes on.
    refused: Option<String>,
    /// A step was over the cap, so the same.
    capped: bool,
    /// Notes this run had no room for.
    left: bool,
    /// Notes no run has room for.
    over: BTreeSet<String>,
    room: usize,
}

impl Host {
    fn new_notes(&mut self, folder: &str) -> anyhow::Result<String> {
        let folder = folder.trim_end_matches('/');
        // A disk that folds case spells a folder its own way.
        let lower = folder.to_lowercase();
        let (_, held) = self
            .notes
            .iter()
            .find(|(granted, _)| granted == folder)
            .or_else(|| self.notes.iter().find(|(g, _)| g.to_lowercase() == lower))
            .with_context(|| format!("this plugin was not given the folder {folder:?}"))?;
        let mut new: Vec<&ScriptNote> = Vec::new();
        for note in held.iter().filter(|n| !self.steps.seen(&n.id, &n.hash)) {
            if !self.given.contains_key(&note.id) {
                // As it is handed over, which is what the engine has to hold.
                let handed = serde_json::to_string(note)?.len();
                let size = handed.max(note.lines.len() * LEAST_LINE);
                // One larger than a whole run is never given, and is not waited for.
                if size > MOST_NOTES {
                    self.over.insert(note.id.clone());
                    continue;
                }
                if size > self.room {
                    self.left = true;
                    continue;
                }
                self.room -= size;
            }
            new.push(note);
        }
        let json = serde_json::to_string(&new)?;
        self.given
            .extend(new.iter().map(|n| (n.id.clone(), n.hash.clone())));
        Ok(json)
    }

    fn add(&mut self, title: &str, reference: &str) -> anyhow::Result<Option<String>> {
        ensure!(self.adds, "this plugin was not given leave to add steps");
        ensure!(!reference.is_empty(), "a step needs a ref");
        if self.added.len() >= MOST_ADDS && !self.steps.added(reference) {
            self.capped = true;
            return Ok(None);
        }
        // One line, whatever the note held.
        let line: String = title
            .trim()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(LONGEST_TITLE)
            .collect();
        let now = SystemClock.now().as_millisecond();
        let id = self.steps.add(now, reference, &line)?;
        if id.is_some() {
            self.added.push(line);
        }
        Ok(id)
    }
}

fn thrown<T>(ctx: &Ctx<'_>, result: anyhow::Result<T>) -> rquickjs::Result<T> {
    result.map_err(|e| Exception::throw_message(ctx, &format!("{e:#}")))
}

/// The run itself, in the `plugin-host` process.
pub fn host(dirs: &Dirs, name: &str, asking: Option<&str>) -> anyhow::Result<Ran> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let loaded = named(dirs, &vault, name)?;
    ensure!(
        approved(dirs, &vault, &loaded)?,
        "the person has not said yes to the plugin {name:?} as it is; ask to turn it on"
    );
    let _lock = Lock::try_acquire(&extension::home(dirs, name).join("run.lock"))?
        .with_context(|| format!("the plugin {name:?} is already running"))?;
    let steps = Steps::open(dirs, name)?;
    let mut held = Vec::new();
    for folder in &loaded.reads {
        let read = notes(dirs, &config, &vault, folder, asking)?;
        held.push((folder.clone(), read));
    }
    let host = Rc::new(RefCell::new(Host {
        steps,
        notes: held,
        given: BTreeMap::new(),
        added: Vec::new(),
        adds: loaded.adds,
        refused: None,
        capped: false,
        left: false,
        over: BTreeSet::new(),
        room: MOST_NOTES,
    }));
    script(&loaded.script, &host)?;
    let host = Rc::into_inner(host)
        .context("the script's engine is still open")?
        .into_inner();
    let read = host.given.len();
    if host.refused.is_none() && !host.capped {
        host.steps.finish(host.given)?;
    }
    Ok(Ran {
        read,
        added: host.added,
        // Notes that stay unread would be handed over again, and those after them never.
        more: host.capped || (host.left && host.refused.is_none()),
        refused: host.refused,
        too_large: host.over.len(),
    })
}

fn script(source: &str, host: &Rc<RefCell<Host>>) -> anyhow::Result<()> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    // The parent's kill is the deadline. This one ends a loop whose parent is gone.
    let end = Instant::now() + DEADLINE * 2;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > end)));
    let context = Context::full(&runtime)?;
    // The rejections nothing has handled, by what each said.
    let unhandled = Rc::new(RefCell::new(Vec::<String>::new()));
    let tracked = unhandled.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, reason, handled| {
        let said = reason
            .as_exception()
            .and_then(|e| e.message())
            .or_else(|| reason.as_string().and_then(|s| s.to_string().ok()))
            .unwrap_or_else(|| "a promise was rejected".into());
        let mut held = tracked.borrow_mut();
        if !handled {
            held.push(said);
        } else if let Some(at) = held.iter().rposition(|h| *h == said) {
            held.remove(at);
        }
    })));
    context.with(|ctx| {
        let run = || -> rquickjs::Result<()> {
            let (module, evaluated) = Module::declare(ctx.clone(), "main", source)?.eval()?;
            evaluated.finish::<()>()?;
            let reads = host.clone();
            let new_notes = Function::new(ctx.clone(), move |ctx: Ctx<'_>, folder: String| {
                thrown(&ctx, reads.borrow_mut().new_notes(&folder))
            })?;
            let adds = host.clone();
            let add = Function::new(
                ctx.clone(),
                move |ctx: Ctx<'_>, title: String, reference: String| {
                    thrown(&ctx, adds.borrow_mut().add(&title, &reference))
                },
            )?;
            let refuses = host.clone();
            let refuse = Function::new(ctx.clone(), move |why: String| {
                refuses.borrow_mut().refused.get_or_insert(why);
            })?;
            let make: Function = ctx.eval(PRELUDE)?;
            let brain: Object = make.call((new_notes, add, refuse))?;
            let run: Function = module.get("run")?;
            let returned: Value = run.call((brain,))?;
            if let Some(promise) = returned.into_promise() {
                promise.finish::<Value>()?;
            }
            // What the script started and did not await runs too, before its notes count as read.
            if let Err(job) = ctx.drain_jobs() {
                let thrown = job.into_value(&ctx)?;
                return Err(ctx.throw(thrown));
            }
            Ok(())
        };
        run().catch(&ctx).map_err(|e| anyhow!("{SCRIPT_FAILED}{e}"))
    })?;
    if let Some(said) = unhandled.borrow().first() {
        bail!("{SCRIPT_FAILED}{said}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    /// Every user on the computer can read a command line, and the id is the caller's handle.
    #[test]
    fn a_callers_id_is_not_on_the_command_line() {
        for asking in [Some("the-handle"), None] {
            let command = host_command(Path::new("brain"), "follow-ups", asking);
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["plugin-host", "follow-ups"]
            );
            // Set or taken away, never inherited from whoever started the caller.
            assert!(
                command
                    .get_envs()
                    .any(|(k, v)| k == "BRAIN_CALLER" && v == asking.map(OsStr::new)),
                "{asking:?}"
            );
        }
    }
}
