//! How much one turn of the daemon's loop does, counted and never timed. A save waits for the turn
//! the loop is in, so work there that grows with the notes or with the session folders keeps every
//! save waiting on a big enough computer. `docs/loop-work-check.md` says what this cannot see.
//!
//! `strace` writes down each file call of the daemon's first thread, which is the loop's, and of no
//! other: work moved to a thread of its own is not counted.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{Receiver, Sender, channel};

use super::Home;
use super::daemon::Reaped;
use super::sessions::{ago, projects, session, turn};

/// The file calls any turn may make, and as many again for each pass and each look at the followed
/// memory in it. It is the same at every size.
const SLACK: usize = 250;
/// What the loop is known to do for each thing there is: a pass, for each note and each folder of
/// the notes, and a look at the followed memory, for each project and each memory in one. Lower
/// these when the work goes; one that has to rise is the fault this check is for.
const PASS_NOTE: usize = 2;
const PASS_FOLDER: usize = 5;
const FOLLOW_PROJECT: usize = 8;
const FOLLOW_MEMORY: usize = 20;
/// Without what it waits for by then, the check gives up.
const TURNS: usize = 1_000;
const EMBEDDER: (&str, &str) = ("BRAIN_TEST_EMBEDDER", "1");

#[derive(Debug)]
struct Size {
    notes: usize,
    folders: usize,
    sessions: usize,
    projects: usize,
    /// How many of the projects hold a memory.
    memories: usize,
}

#[derive(Default)]
struct Turn {
    passes: usize,
    follows: usize,
    /// Calls that name a file or a folder, and those on brain's own databases.
    files: usize,
    pages: usize,
    /// The calls by name and place, with one path for each.
    calls: BTreeMap<String, (usize, String)>,
}

/// A page of one of brain's databases, or of the day's copy of one.
fn is_database(path: &str) -> bool {
    path.contains(".db") || path.contains("-copies/")
}

impl Turn {
    /// The databases are counted but in a pass, which reads the whole record.
    fn work(&self) -> usize {
        self.files + if self.passes == 0 { self.pages } else { 0 }
    }

    fn allowed(&self, size: &Size) -> usize {
        SLACK * (1 + self.passes + self.follows)
            + self.passes * (PASS_NOTE * size.notes + PASS_FOLDER * size.folders)
            + self.follows * (FOLLOW_PROJECT * size.projects + FOLLOW_MEMORY * size.memories)
    }

    fn take(&mut self, line: &str, places: &[(String, &str)]) {
        // What the daemon prints of a pass, and the lock only a look at the followed memory takes
        // turn after turn.
        self.passes += usize::from(line.starts_with("write(2<") && line.contains("\"pass "));
        let call = line.split('(').next().unwrap();
        self.follows += usize::from(call == "openat" && line.contains("/memory-trim.lock\""));
        // The folder the daemon was started in is said beside every full path.
        let line = match line.split_once("AT_FDCWD<") {
            Some((_, rest)) => rest.split_once('>').map_or(rest, |(_, rest)| rest),
            None => line,
        };
        let Some((at, root, name)) = places
            .iter()
            .filter_map(|(root, name)| Some((line.find(root.as_str())?, root, name)))
            .min_by_key(|(at, ..)| *at)
        else {
            return;
        };
        let path = line[at..].split(['"', '>']).next().unwrap();
        if is_database(path) {
            self.pages += 1;
        } else {
            self.files += 1;
        }
        let mut place = String::new();
        for c in path[root.len()..].chars() {
            match c.is_ascii_digit() {
                true if place.ends_with('#') => {}
                true => place.push('#'),
                false => place.push(c),
            }
        }
        let kind = format!("{call} in {name}, at {place:?}");
        let seen = self.calls.entry(kind).or_insert((0, path.to_string()));
        seen.0 += 1;
    }

    /// What this turn did most.
    fn most(&self) -> String {
        let counted = |kind: &str| self.passes == 0 || !is_database(kind);
        let mut calls: Vec<_> = self.calls.iter().filter(|(k, _)| counted(k)).collect();
        calls.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
        let lines = calls.iter().take(8);
        lines
            .map(|(kind, (n, path))| format!("  {n} x {kind}, one of them {path}\n"))
            .collect()
    }
}

enum Seen {
    Said(String),
    Turn(Turn),
}

/// Sends each turn as it ends, until the daemon and its `strace` are gone. A turn begins where
/// `serve` reads the config and then looks whether the notes folder, `vault`, is there. A wait for
/// the next event ends one too, but a busy loop never waits.
fn turns(trace: impl Read, vault: &str, places: &[(String, &str)], seen: &Sender<Seen>) {
    let mut now = Turn::default();
    // `serve` looks for the folder once before its loop too, and opens the index after that.
    let (mut started, mut config) = (false, false);
    let look = format!("\"{vault}\", ");
    for line in BufReader::new(trace).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let waits = line.starts_with("futex(") && line.contains("tv_sec");
        started |= line.contains("/data/index-");
        let begins = started && config && line.starts_with("statx(") && line.contains(&look);
        config = line.contains("/config/");
        if (waits && started) || begins {
            let _ = seen.send(Seen::Turn(std::mem::take(&mut now)));
        } else {
            now.take(&line, places);
        }
    }
}

/// A daemon under `strace`, with all it has said and done.
struct Watched {
    /// Held to end with this.
    _child: Reaped,
    size: Size,
    seen: Receiver<Seen>,
    said: String,
    /// The first is what the daemon did to start, before its loop: counted, and not bound.
    turns: Vec<Turn>,
    over: Option<usize>,
}

impl Watched {
    fn start(h: &Home, size: Size) -> Watched {
        let places = [
            (h.vault.path(), "the notes"),
            (h.user.path(), "the session folders"),
            (h.home.path(), "brain's own folder"),
        ]
        .map(|(path, name)| (path.to_str().unwrap().to_string(), name));
        let mut child = crate::confined(Path::new("strace"), h.user.path())
            // Not `-f`, so the first thread alone. `-D` keeps the daemon the child that is killed.
            .args(["-D", "-y", "-s", "16", "-e", "signal=none"])
            .args(["-e", "trace=%file,%desc,futex", "-o", "/dev/stdout"])
            .arg(crate::built())
            .arg("daemon")
            .env("BRAIN_HOME", h.home.path())
            .envs([EMBEDDER])
            // Every job comes round while the check looks, but the pass, which a save asks for.
            .env("BRAIN_TEST_BACKSTOP_MS", "600000")
            .env("BRAIN_TEST_SESSIONS_EVERY_MS", "1000")
            .env("BRAIN_TEST_FOLLOW_EVERY_MS", "5000")
            .env("BRAIN_TEST_SCHEDULED_EVERY_MS", "1000")
            .env("BRAIN_TEST_SLIPS_EVERY_MS", "1000")
            .env("BRAIN_TEST_BRIDGE_EVERY_MS", "1000")
            .env("BRAIN_TEST_RECHECK_EVERY_MS", "1000")
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("this check needs strace: apt-get install strace");
        let vault = places[0].0.clone();
        let (send, seen) = channel();
        let (trace, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let said = send.clone();
        std::thread::spawn(move || turns(trace, &vault, &places, &send));
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = said.send(Seen::Said(line));
            }
        });
        Watched {
            _child: Reaped(child),
            size,
            seen,
            said: String::new(),
            turns: Vec::new(),
            over: None,
        }
    }

    /// Takes what is seen until `done`. A turn over its bound with a pass or a look in it is kept
    /// for `end`, since a turn with neither names the job better, and one of those fails here.
    fn until(&mut self, what: &str, done: impl Fn(&Watched) -> bool) {
        let from = self.turns.len();
        while !done(self) {
            match self.seen.recv() {
                Ok(Seen::Said(line)) => self.said.push_str(&(line + "\n")),
                Ok(Seen::Turn(turn)) => {
                    let started = !self.turns.is_empty();
                    if started && turn.work() > turn.allowed(&self.size) {
                        if turn.passes + turn.follows == 0 {
                            self.fail(&turn);
                        }
                        self.over.get_or_insert(self.turns.len());
                    }
                    self.turns.push(turn);
                }
                Err(_) => panic!("the daemon ended before {what}:\n{}", self.said),
            }
            assert!(
                self.turns.len() < from + TURNS,
                "no {what} in {TURNS} turns:\n{}",
                self.said
            );
        }
    }

    /// Fails for a turn kept, unless one of the next few turns is over with no pass or look in it.
    fn end(&mut self) {
        if let Some(over) = self.over {
            let more = self.turns.len() + 20;
            self.until("more turns", |w| w.turns.len() >= more);
            self.fail(&self.turns[over]);
        }
    }

    fn fail(&self, turn: &Turn) -> ! {
        panic!(
            "one turn of the daemon's loop made {} calls on files where {} are allowed, with {} passes \
             and {} looks at the followed memory in it. Every save waits for that turn: move the \
             job off the loop, as `bridge` in daemon.rs is. What the turn did most:\n{}The daemon \
             said:\n{}",
            turn.work(),
            turn.allowed(&self.size),
            turn.passes,
            turn.follows,
            turn.most(),
            self.said
        )
    }

    fn until_said(&mut self, line: &str) {
        self.until(line, |w| w.said.contains(line));
    }
}

/// The folders under `path`, itself among them, and the files.
fn count(path: &Path) -> (usize, usize) {
    let mut all = (1, 0);
    for entry in fs::read_dir(path).unwrap().map(Result::unwrap) {
        if entry.file_type().unwrap().is_dir() {
            let (folders, files) = count(&entry.path());
            all = (all.0 + folders, all.1 + files);
        } else {
            all.1 += 1;
        }
    }
    all
}

fn a_session(h: &Home, n: usize, projects: usize) {
    let (name, folder) = (format!("s{n}"), format!("-work-p{}", n % projects));
    let said = turn(&name, &name, "/work/kiln", ago(3600), "which glaze", "ash");
    session(h, &folder, &name, &said);
}

fn no_turn_grows(size: Size) {
    let h = Home::new();
    h.init();
    h.run(&["transcripts", "on"]);
    for n in 0..size.notes {
        let folder = n % size.folders;
        let rel = format!("a{}/b{folder}/n{n}.md", folder / 100);
        h.put(&rel, &format!("# Kiln {n}\n\nglaze batch {n}\n"));
    }
    for n in 0..size.sessions {
        a_session(&h, n, size.projects);
    }
    for n in 0..size.memories {
        let memory = projects(&h).join(format!("-work-p{n}/memory"));
        fs::create_dir(&memory).unwrap();
        let said = format!("---\nname: m{n}\ndescription: kiln {n}\ntype: project\n---\nash {n}\n");
        fs::write(memory.join("m.md"), said).unwrap();
    }
    // What a first run does once is done before the daemon starts.
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    h.run(&["transcripts", "run"]);
    h.brain()
        .args(["index"])
        .envs([EMBEDDER])
        .assert()
        .success();

    let (folders, notes) = count(h.vault.path());
    let size = Size {
        notes,
        folders,
        ..size
    };
    println!("{size:?}");
    let (sessions, projects) = (size.sessions, size.projects);
    let mut d = Watched::start(&h, size);
    d.until("a first pass", |w| w.turns.iter().any(|t| t.passes > 0));
    h.put(
        "saved.md",
        "# Saved\n\na note saved while the daemon runs\n",
    );
    d.until_said(": 1 added");
    // The session folders are looked through again, on whichever thread does it.
    a_session(&h, sessions, projects);
    d.until_said("sessions: read 1 session file");
    d.until("the turn of the saved note", |w| {
        w.turns.iter().map(|t| t.passes).sum::<usize>() > 1
    });
    d.until(
        "a look at the followed memory in a turn with no pass",
        |w| w.turns.iter().any(|t| t.follows > 0 && t.passes == 0),
    );
    d.end();

    // The most any turn of each kind did, so that what the loop is allowed is seen.
    let mut most = BTreeMap::new();
    let (start, turns) = d.turns.split_first().unwrap();
    for turn in turns {
        let (files, pages) = most
            .entry((turn.passes, turn.follows))
            .or_insert((turn.files, turn.pages));
        (*files, *pages) = (turn.files.max(*files), turn.pages.max(*pages));
    }
    println!(
        "before the loop: {} file calls and {} on the databases",
        start.files, start.pages
    );
    for ((passes, follows), (files, pages)) in most {
        println!(
            "passes {passes}, looks at the followed memory {follows}: \
             at most {files} file calls and {pages} on the databases"
        );
    }
}

/// Each number but the memories is over what `SLACK` allows a turn with a pass and a look in it, so
/// a job that makes one call for each is over the bound.
#[test]
fn no_turn_of_the_loop_grows_with_the_notes_or_the_sessions() {
    no_turn_grows(Size {
        notes: 2_000,
        folders: 800,
        sessions: 1_600,
        projects: 800,
        memories: 200,
    });
}

/// The same bound at the size of a big computer. Run by hand: `docs/loop-work-check.md`.
#[test]
#[ignore = "80,000 notes: minutes, not seconds"]
fn no_turn_of_the_loop_grows_at_full_size() {
    no_turn_grows(Size {
        notes: 80_000,
        folders: 4_000,
        sessions: 7_500,
        projects: 800,
        memories: 200,
    });
}
