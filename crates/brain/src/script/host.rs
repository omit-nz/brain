//! A run of a script plugin. `run` starts brain again as `plugin-host` and kills it at the deadline,
//! since a script can sit in a built in call that the engine cannot interrupt. `host` is what runs
//! there: QuickJS with two calls into brain and nothing else.

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::Read;
use std::process::Stdio;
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

/// The script is handed these two and builds nothing else: strings in, strings out.
const PRELUDE: &str = "(notes, add) => ({
  newNotes: async (folder) => JSON.parse(notes(String(folder))),
  work: { add: async (step) => add(String(step.title), String(step.ref ?? '')) },
})";

#[derive(Debug, Serialize, Deserialize)]
pub struct Ran {
    /// The notes the script was given.
    pub read: usize,
    /// The titles of the steps it added.
    pub added: Vec<String>,
}

/// Runs the plugin `name` for the tool `asking`, in a process of its own.
pub fn run(name: &str, asking: Option<&str>) -> anyhow::Result<Ran> {
    ensure!(extension::plain(name), "{name:?} is not a plugin's name");
    let deadline = test_ms("BRAIN_TEST_PLUGIN_DEADLINE_MS").unwrap_or(DEADLINE);
    let mut args: Vec<OsString> = Vec::new();
    if let Some(id) = asking {
        args.extend(["--caller", id].map(OsString::from));
    }
    args.extend(["plugin-host", name].map(OsString::from));
    let mut child = process::tool(std::env::current_exe()?)
        .args(args)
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

/// What one run holds while its script runs.
struct Host {
    steps: Steps,
    notes: Vec<(String, Vec<ScriptNote>)>,
    given: Vec<(String, String)>,
    added: Vec<String>,
    adds: bool,
    /// A step was refused, so the notes are read again even if the script goes on.
    refused: bool,
}

impl Host {
    fn new_notes(&mut self, folder: &str) -> anyhow::Result<String> {
        let folder = folder.trim_end_matches('/');
        let (_, held) = self
            .notes
            .iter()
            .find(|(granted, _)| granted == folder)
            .with_context(|| format!("this plugin was not given the folder {folder:?}"))?;
        let new: Vec<&ScriptNote> = held
            .iter()
            .filter(|n| !self.steps.seen(&n.id, &n.hash))
            .collect();
        let json = serde_json::to_string(&new)?;
        self.given
            .extend(new.iter().map(|n| (n.id.clone(), n.hash.clone())));
        Ok(json)
    }

    fn add(&mut self, title: &str, reference: &str) -> anyhow::Result<Option<String>> {
        let added = self.try_add(title, reference);
        self.refused |= added.is_err();
        added
    }

    fn try_add(&mut self, title: &str, reference: &str) -> anyhow::Result<Option<String>> {
        ensure!(self.adds, "this plugin was not given leave to add steps");
        ensure!(!reference.is_empty(), "a step needs a ref");
        ensure!(
            self.added.len() < MOST_ADDS || self.steps.added(reference),
            "a run adds at most {MOST_ADDS} steps; run it again for the rest"
        );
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
        given: Vec::new(),
        added: Vec::new(),
        adds: loaded.adds,
        refused: false,
    }));
    script(&loaded.script, &host)?;
    let host = Rc::into_inner(host)
        .context("the script's engine is still open")?
        .into_inner();
    let read = host.given.len();
    if !host.refused {
        host.steps.finish(host.given)?;
    }
    Ok(Ran {
        read,
        added: host.added,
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
            let make: Function = ctx.eval(PRELUDE)?;
            let brain: Object = make.call((new_notes, add))?;
            let run: Function = module.get("run")?;
            let returned: Value = run.call((brain,))?;
            if let Some(promise) = returned.into_promise() {
                promise.finish::<Value>()?;
            }
            Ok(())
        };
        run()
            .catch(&ctx)
            .map_err(|e| anyhow!("the plugin's script failed: {e}"))
    })
}
