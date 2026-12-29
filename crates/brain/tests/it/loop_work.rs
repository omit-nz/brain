//! How much one turn of the daemon's loop does, counted and never timed. A save waits for the turn
//! the loop is in, so work there that grows with the notes or with the session folders keeps every
//! save waiting on a big enough computer. `docs/loop-work-check.md` says what this cannot see.
//!
//! `strace` writes down each file call of the daemon's first thread, which is the loop's, and of no
//! other: work moved to a thread of its own is not counted.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, PipeReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

use super::Home;
use super::daemon::Reaped;
use super::sessions::{ago, projects, session, turn};

/// The file calls any turn may make, and as many again for each pass and each look at the followed
/// memory in it. It is the same at every size.
const SLACK: usize = 150;
/// The calls on brain's own databases a turn with no pass may make, and as many again for each look
/// at the followed memory. With `SLACK` it is 250.
const PAGES: usize = 100;
/// The most calls SQLite makes to try for a lock it is refused, and how many times it tries before
/// its five seconds are over. That many refused tries in a turn are not counted.
const RETRY: usize = 4;
const RETRIES: usize = 60;
/// What the loop is known to do for each thing there is: a pass, for each note and each folder of
/// the notes, and a look at the followed memory, for each project and each memory in one. Lower
/// these when the work goes; one that has to rise is the fault this check is for.
const PASS_NOTE: usize = 2;
const PASS_FOLDER: usize = 5;
const FOLLOW_PROJECT: usize = 8;
const FOLLOW_MEMORY: usize = 20;
/// Without what it waits for by then, the check gives up.
const TURNS: usize = 1_000;
/// The notes `watch` saves while the daemon runs.
const SAVED: [&str; 2] = ["saved-first.md", "saved-after-the-session.md"];
const EMBEDDER: (&str, &str) = ("BRAIN_TEST_EMBEDDER", "1");
/// Two hours in milliseconds, for a job kept out: past the 20 minutes nextest gives the full size.
const NEVER: &str = "7200000";
/// What a call is said to be in.
const NOTES: &str = "the notes";
const SESSIONS: &str = "the session folders";
const OWN: &str = "brain's own folder";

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
    /// The memory trimmer's turns on the loop's thread. `serve` takes one when a look at the followed
    /// memory is due, wherever the look itself runs.
    trims: usize,
    /// Calls that name a file or a folder, and those on brain's own databases.
    files: usize,
    pages: usize,
    /// The calls on the databases since the last sleep or other counted call, whether one of them
    /// was refused a lock, and the tries not counted.
    trying: usize,
    refused: bool,
    retries: usize,
    /// Whether the import lock is held, with the followed folder not opened under it yet.
    held: bool,
    /// The names of the notes read that `watch` saved.
    saved: Vec<String>,
    /// The calls by name and place.
    calls: BTreeMap<String, Calls>,
}

#[derive(Default)]
struct Calls {
    made: usize,
    database: bool,
    /// The path of the first.
    path: String,
}

/// A page of one of brain's databases, or of the day's copy of one. `path` is the part below the
/// folder `name`: a note, a session or a folder above them all can be called anything.
fn is_database(name: &str, path: &str) -> bool {
    name == OWN && (path.contains(".db") || path.contains("-copies/"))
}

/// Whether the call was refused, as `strace` writes what it gave back.
fn failed(line: &str) -> bool {
    line.rsplit_once(" = ")
        .is_some_and(|(_, gave)| gave.starts_with("-1 "))
}

impl Turn {
    fn allowed(&self, size: &Size) -> usize {
        SLACK * (1 + self.passes + self.follows)
            + self.passes * (PASS_NOTE * size.notes + PASS_FOLDER * size.folders)
            + self.follows * (FOLLOW_PROJECT * size.projects + FOLLOW_MEMORY * size.memories)
    }

    /// Of a pass there is no bound on these: it reads the whole record.
    fn pages_allowed(&self) -> Option<usize> {
        (self.passes == 0).then_some(PAGES * (1 + self.follows))
    }

    fn is_over(&self, size: &Size) -> bool {
        self.files > self.allowed(size)
            || self.pages_allowed().is_some_and(|most| self.pages > most)
    }

    fn take(&mut self, line: &str, places: &[(String, &str)]) {
        // What the daemon prints of a pass.
        self.passes += usize::from(line.starts_with("write(2<") && line.contains("\"pass "));
        let call = line.split('(').next().unwrap();
        // SQLite sleeps before it tries again for a lock it was refused. A job that sleeps after
        // calls that were not refused has them counted.
        if call == "clock_nanosleep" {
            if self.refused && self.retries < RETRIES {
                self.retries += 1;
                self.pages -= self.trying.min(RETRY);
            }
            (self.trying, self.refused) = (0, false);
            return;
        }
        self.trims += usize::from(call == "openat" && line.contains("/memory-trim.lock\""));
        // Only a look at the followed memory opens the session folders with the import lock held.
        if line.contains("/import.lock>") {
            self.held = match call {
                "flock" => line.ends_with(" = 0"),
                "close" => false,
                _ => self.held,
            };
        }
        if self.held && call == "openat" && line.contains("/.claude/projects\", ") {
            self.follows += 1;
            self.held = false;
        }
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
        let below = &path[root.len()..];
        let database = is_database(name, below);
        if database {
            self.pages += 1;
            self.trying += 1;
            self.refused |= line.contains(" = -1 EAGAIN ");
        } else {
            self.files += 1;
            (self.trying, self.refused) = (0, false);
        }
        if call == "openat" && *name == NOTES && !failed(line) {
            let file = below.trim_start_matches('/');
            let saved = SAVED.iter().filter(|name| **name == file);
            self.saved.extend(saved.map(|name| name.to_string()));
        }
        let mut place = String::new();
        for c in below.chars() {
            match c.is_ascii_digit() {
                true if place.ends_with('#') => {}
                true => place.push('#'),
                false => place.push(c),
            }
        }
        let kind = format!("{call} in {name}, at {place:?}");
        let seen = self.calls.entry(kind).or_insert_with(|| Calls {
            database,
            path: path.to_string(),
            ..Calls::default()
        });
        seen.made += 1;
    }

    /// What this turn did most.
    fn most(&self) -> String {
        let counted = |calls: &Calls| self.passes == 0 || !calls.database;
        let mut calls: Vec<_> = self.calls.iter().filter(|(_, c)| counted(c)).collect();
        calls.sort_by_key(|(_, c)| std::cmp::Reverse(c.made));
        let lines = calls.iter().take(8);
        lines
            .map(|(kind, c)| format!("  {} x {kind}, one of them {}\n", c.made, c.path))
            .collect()
    }
}

enum Seen {
    Said(String),
    Turn(Turn),
}

/// Sends each turn as it ends, until the daemon and its `strace` are gone. A turn begins where
/// `serve` reads the config and at once looks whether the notes folder, `vault`, is there, and
/// either waited for an event since the last turn began or looks next for a share request, as it
/// does each second. So a loop too busy to wait still has turns, and a job that does only some of
/// this for each thing is one turn. Quick turns with no wait between them can count as one.
fn turns(trace: impl Read, vault: &str, places: &[(String, &str)], seen: &Sender<Seen>) {
    let mut now = Turn::default();
    // `serve` looks for the folder once before its loop too, and opens the index after that. Its
    // first turn follows no wait.
    let (mut started, mut waited) = (false, true);
    // Whether the last file call was of the config, and whether it was the look for the folder. A
    // line that is no file call, such as a lock another thread held, says nothing of either. The
    // wait for an event does: `serve` waits between its turns and never inside this.
    let (mut config, mut looked) = (false, false);
    // The file the index is in, by brain's own name for it: another name here sees no turn at all.
    let index = format!("/data/{}", brain_index::files::CACHE);
    // As `is_folder` looks. `Vault::open` does too, and at once reads the links of the path.
    let look = format!("\"{vault}\", AT_STATX_SYNC_AS_STAT|AT_SYMLINK_NOFOLLOW");
    // A look that begins a turn, until the next line says it is no `Vault::open`.
    let mut begins: Option<String> = None;
    let end = |now: &mut Turn| {
        let _ = seen.send(Seen::Turn(std::mem::take(now)));
    };
    for line in BufReader::new(trace).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        match begins.take() {
            Some(opened) if line.starts_with("readlink(") => now.take(&opened, places),
            Some(_) => {
                waited = false;
                end(&mut now);
            }
            None => {}
        }
        if line.starts_with("futex(") && line.contains("tv_sec") {
            (waited, config, looked) = (true, false, false);
        }
        started |= line.contains(&index);
        let looks = started && config && line.starts_with("statx(") && line.contains(&look);
        // `strace -y` writes the path of every file a call names or uses.
        let file = line.contains("</") || line.contains("\"/");
        if file {
            config = line.contains("/config/");
        }
        if looks && waited {
            looked = false;
            begins = Some(line.into_owned());
        } else if looked && line.contains("/data/requests/share.json\"") {
            (waited, looked) = (false, false);
            end(&mut now);
        } else {
            if file {
                looked = looks;
            }
            now.take(&line, places);
        }
    }
    if begins.is_some() {
        end(&mut now);
    }
}

/// The three folders of `h`, by their real paths: `strace` writes those for an open file, and a
/// temporary folder can be behind a link.
fn places(h: &Home) -> [(String, &'static str); 3] {
    [
        (h.vault.path(), NOTES),
        (h.user.path(), SESSIONS),
        (h.home.path(), OWN),
    ]
    .map(|(path, name)| {
        let real = path.canonicalize().unwrap();
        (real.into_os_string().into_string().unwrap(), name)
    })
}

/// `program` under `strace`, and what `strace` writes. That comes by a pipe of its own, given as
/// standard input since that needs no number passed on; nothing `program` prints can be in it.
fn traced(program: &Path, user: &Path) -> (Command, PipeReader) {
    let (trace, to) = std::io::pipe().unwrap();
    let mut c = crate::confined(Path::new("strace"), user);
    // Not `-f`, so the first thread alone. `-D` keeps the daemon the child that is killed.
    c.args(["-D", "-y", "-s", "16", "-e", "signal=none"])
        .args(["-e", "trace=%file,%desc,futex,clock_nanosleep"])
        .args(["-o", "/dev/stdin"])
        .arg(program)
        .stdin(to)
        .stdout(Stdio::null());
    (c, trace)
}

/// The daemon as the check runs it, in the real folders `places` names.
fn daemon(places: &[(String, &str); 3]) -> (Command, PipeReader) {
    let [_, (user, _), (home, _)] = places;
    let (mut c, trace) = traced(&crate::built(), Path::new(user));
    c.arg("daemon")
        .env("BRAIN_HOME", home)
        .envs([EMBEDDER])
        // Every job comes round while the check looks, but the pass, which a save asks for.
        .env("BRAIN_TEST_BACKSTOP_MS", NEVER)
        .env("BRAIN_TEST_RETRIES_EVERY_MS", NEVER)
        .env("BRAIN_TEST_SESSIONS_EVERY_MS", "1000")
        .env("BRAIN_TEST_FOLLOW_EVERY_MS", "5000")
        .env("BRAIN_TEST_SCHEDULED_EVERY_MS", "1000")
        .env("BRAIN_TEST_SLIPS_EVERY_MS", "1000")
        .env("BRAIN_TEST_BRIDGE_EVERY_MS", "1000")
        .env("BRAIN_TEST_RECHECK_EVERY_MS", "1000")
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR");
    (c, trace)
}

/// A daemon under `strace`, with all it has said and done.
struct Watched {
    /// Held to end with this. The tests of the judging have none.
    _child: Option<Reaped>,
    size: Size,
    seen: Receiver<Seen>,
    said: String,
    /// The first is what the daemon did to start, before its loop: counted, and not bound.
    turns: Vec<Turn>,
    over: Option<usize>,
}

impl Watched {
    fn start(h: &Home, size: Size) -> Watched {
        let places = places(h);
        let (mut command, trace) = daemon(&places);
        let mut child = command
            .stderr(Stdio::piped())
            .spawn()
            .expect("this check needs strace: apt-get install strace");
        // It holds this side's copy of the pipe, which has to close for the trace to end.
        drop(command);
        let vault = places[0].0.clone();
        let (send, seen) = channel();
        let stderr = child.stderr.take().unwrap();
        let said = send.clone();
        std::thread::spawn(move || turns(trace, &vault, &places, &send));
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = said.send(Seen::Said(line));
            }
        });
        Watched::of(Some(Reaped(child)), size, seen)
    }

    fn of(child: Option<Reaped>, size: Size, seen: Receiver<Seen>) -> Watched {
        Watched {
            _child: child,
            size,
            seen,
            said: String::new(),
            turns: Vec::new(),
            over: None,
        }
    }

    /// Takes what is seen until `done`. A turn over its bound with neither a pass nor a look in it
    /// fails here. One with either is kept, since a turn with neither names the job better, and
    /// said however the check ends: it is printed at once too, for a check stopped from outside.
    fn until(&mut self, what: &str, done: impl Fn(&Watched) -> bool) {
        let from = self.turns.len();
        while !done(self) {
            match self.seen.recv() {
                Ok(Seen::Said(line)) => self.said.push_str(&(line + "\n")),
                Ok(Seen::Turn(turn)) => {
                    let started = !self.turns.is_empty();
                    if started && turn.is_over(&self.size) {
                        if turn.passes + turn.follows == 0 {
                            self.fail(&turn);
                        }
                        if self.over.is_none() {
                            self.over = Some(self.turns.len());
                            eprintln!("kept, to fail with at the end: {}", self.report(&turn));
                        }
                    }
                    self.turns.push(turn);
                }
                Err(_) => {
                    self.end();
                    panic!("the daemon ended before {what}:\n{}", self.said);
                }
            }
            if self.turns.len() >= from + TURNS {
                self.end();
                panic!("no {what} in {TURNS} turns:\n{}", self.said);
            }
        }
    }

    /// Fails for a turn kept, with no wait for another.
    fn end(&self) {
        if let Some(over) = self.over {
            self.fail(&self.turns[over]);
        }
    }

    fn fail(&self, turn: &Turn) -> ! {
        panic!("{}", self.report(turn))
    }

    fn report(&self, turn: &Turn) -> String {
        let pages = turn
            .pages_allowed()
            .map_or("any number".to_string(), |most| most.to_string());
        format!(
            "one turn of the daemon's loop made {} calls on files where {} are allowed, and {} on \
             brain's databases where {pages} are allowed, with {} passes and {} looks at the \
             followed memory in it. Every save waits for that turn: move the job off the loop, as \
             `bridge` in daemon.rs is. What the turn did most:\n{}The daemon said:\n{}",
            turn.files,
            turn.allowed(&self.size),
            turn.pages,
            turn.passes,
            turn.follows,
            turn.most(),
            self.said
        )
    }

    fn until_said(&mut self, line: &str) {
        self.until(line, |w| w.said.contains(line));
    }

    /// Takes every turn up to the one that read the note `name`, and one more. The daemon's lines
    /// come by another pipe and can be far ahead of its turns, so a line says nothing of which
    /// turns are judged; a turn that read a note saved after the line does.
    fn past(&mut self, name: &str) {
        self.until(name, |w| {
            let before = w.turns.iter().rev().skip(1);
            before.flat_map(|t| &t.saved).any(|saved| saved == name)
        });
    }
}

/// Judges a daemon's turns from its start to past a saved note and past a new session.
fn watch(d: &mut Watched, mut save: impl FnMut(&str), new_session: impl FnOnce()) {
    d.until("a first pass", |w| w.turns.iter().any(|t| t.passes > 0));
    save(SAVED[0]);
    d.past(SAVED[0]);
    // The session folders are looked through again, on whichever thread does it.
    new_session();
    d.until_said("sessions: read 1 session file");
    save(SAVED[1]);
    d.past(SAVED[1]);
    let from = d.turns.len();
    d.until(
        "the turn of a look at the followed memory, with no pass",
        |w| {
            let mut since = w.turns[from..].iter();
            since.any(|t| t.trims > 0 && t.passes == 0)
        },
    );
    d.end();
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
    watch(
        &mut d,
        |name| h.put(name, "# Saved\n\na note saved while the daemon runs\n"),
        || a_session(&h, sessions, projects),
    );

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
/// a job that makes one call for each is over the bound. The memories are over it in a turn with
/// neither.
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

/// One of each thing there is.
const ONE: Size = Size {
    notes: 1,
    folders: 1,
    sessions: 1,
    projects: 1,
    memories: 1,
};

/// `watch` over turns put in order by hand, the daemon's lines ahead of them as on a slow computer.
/// `reading` is the turn that read the new session, and `after` the two after the last save's pass.
/// A look comes between the session's line and `reading`, so a check that takes the line as proof
/// that `reading` was judged ends at that look.
fn judge(reading: Turn, after: [Turn; 2]) {
    let (send, seen) = channel();
    let turn = |turn| send.send(Seen::Turn(turn)).unwrap();
    let say = |line: &str| send.send(Seen::Said(line.to_string())).unwrap();
    let pass = |name: &str| Turn {
        passes: 1,
        saved: vec![name.to_string()],
        ..Turn::default()
    };
    let mut d = Watched::of(None, ONE, seen);
    turn(Turn::default());
    turn(pass("n0.md"));
    let mut after = Some(after);
    let save = |name: &str| {
        let first = name == SAVED[0];
        say(if first {
            "pass 2: 1 added"
        } else {
            "pass 3: 1 added"
        });
        turn(pass(name));
        if !first {
            after.take().unwrap().into_iter().for_each(turn);
        }
        turn(look());
    };
    watch(&mut d, save, || {
        say("sessions: read 1 session file");
        turn(look());
        turn(reading);
    });
}

fn look() -> Turn {
    Turn {
        follows: 1,
        trims: 1,
        ..Turn::default()
    }
}

fn grown() -> Turn {
    Turn {
        files: SLACK + 1,
        ..Turn::default()
    }
}

#[test]
fn turns_within_the_bound_are_let_through() {
    judge(Turn::default(), <[Turn; 2]>::default());
}

#[test]
#[should_panic(expected = "one turn of the daemon's loop made 151 calls on files")]
fn the_turn_that_read_a_session_is_judged_when_its_line_came_first() {
    judge(grown(), <[Turn; 2]>::default());
}

#[test]
#[should_panic(expected = "one turn of the daemon's loop made 151 calls on files")]
fn the_turn_after_a_saves_pass_is_judged() {
    judge(Turn::default(), [grown(), Turn::default()]);
}

/// The turn after the pass is a look, which would end the check if it read no turn past it.
#[test]
#[should_panic(expected = "one turn of the daemon's loop made 151 calls on files")]
fn a_look_right_after_a_saves_pass_does_not_end_the_check() {
    judge(Turn::default(), [look(), grown()]);
}

#[test]
#[should_panic(expected = "and 101 on brain's databases where 100 are allowed")]
fn a_turn_over_on_database_pages_alone_is_judged() {
    let grown = Turn {
        pages: PAGES + 1,
        ..Turn::default()
    };
    judge(grown, <[Turn; 2]>::default());
}

/// A turn with a pass, one call over what `ONE` allows it.
fn grown_pass() -> Turn {
    Turn {
        passes: 1,
        files: 2 * SLACK + PASS_NOTE + PASS_FOLDER + 1,
        ..Turn::default()
    }
}

/// `judge` holds the sender to its end, so a check that waits for more turns than it was sent to
/// say this one hangs here.
#[test]
#[should_panic(expected = "one turn of the daemon's loop made 308 calls on files where 307")]
fn a_pass_over_its_bound_is_said_with_no_turn_after_it() {
    judge(Turn::default(), [grown_pass(), Turn::default()]);
}

/// Turns the daemon did up to a pass over its bound, `more` after it, and then no more of either
/// pipe. The note waited for is never read.
fn kept_and_never_past(more: usize) {
    let (send, seen) = channel();
    let first = [Turn::default(), grown_pass()];
    let turns = first.into_iter().chain((0..more).map(|_| Turn::default()));
    turns.for_each(|turn| send.send(Seen::Turn(turn)).unwrap());
    drop(send);
    Watched::of(None, ONE, seen).past(SAVED[0]);
}

#[test]
#[should_panic(expected = "one turn of the daemon's loop made 308 calls on files where 307")]
fn a_pass_over_its_bound_is_said_when_the_daemon_ends() {
    kept_and_never_past(0);
}

#[test]
#[should_panic(expected = "one turn of the daemon's loop made 308 calls on files where 307")]
fn a_pass_over_its_bound_is_said_when_the_check_gives_up() {
    kept_and_never_past(TURNS);
}

/// The daemon prints on its standard output too, and a line of that in the middle of a call's
/// would hide the call.
#[test]
fn nothing_the_daemon_prints_is_in_the_trace() {
    let user = tempfile::tempdir().unwrap();
    let (mut c, mut trace) = traced(Path::new("echo"), user.path());
    let mut child = c.arg("glaze").spawn().unwrap();
    drop(c);
    let mut seen = String::new();
    trace.read_to_string(&mut seen).unwrap();
    child.wait().unwrap();
    assert!(
        seen.contains("\nwrite(1</dev/null>, \"glaze\\n\", 6)"),
        "{seen}"
    );
    assert!(
        !seen.lines().any(|line| line.starts_with("glaze")),
        "{seen}"
    );
}

#[test]
fn folders_behind_a_link_are_known_by_their_real_paths() {
    let temp = tempfile::tempdir().unwrap();
    let (real, link) = (temp.path().join("real"), temp.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let folder = || tempfile::tempdir_in(&link).unwrap();
    let h = Home {
        home: folder(),
        vault: folder(),
        user: folder(),
        floors: false,
    };
    let real = real.canonicalize().unwrap();
    let places = places(&h);
    for (path, name) in &places {
        assert!(Path::new(path).starts_with(&real), "{name}: {path}");
    }
    // The daemon is given the same, so what it opens by name is written the same.
    let (c, _trace) = daemon(&places);
    for (var, (path, _)) in [("HOME", &places[1]), ("BRAIN_HOME", &places[2])] {
        let mut envs = c.get_envs();
        assert!(
            envs.any(|(k, v)| k == var && v == Some(path.as_ref())),
            "{var}"
        );
    }
}

/// A pass that no save asked for would read as a turn over its bound. The full size has 20 minutes
/// in `.config/nextest.toml`.
#[test]
fn no_routine_pass_comes_while_the_check_can_run() {
    let (c, _trace) = daemon(&places(&Home::new()));
    for var in ["BRAIN_TEST_BACKSTOP_MS", "BRAIN_TEST_RETRIES_EVERY_MS"] {
        let set = c.get_envs().find(|(k, _)| *k == var).and_then(|(_, v)| v);
        let ms = set.map(|v| v.to_str().unwrap().parse::<u64>().unwrap());
        assert!(ms.is_some_and(|ms| ms >= 2 * 20 * 60_000), "{var}: {ms:?}");
    }
}

const CONFIG: &str = "close(9</b/config/config.toml>) = 0\n";
const LOOK: &str =
    "statx(AT_FDCWD</w>, \"/v\", AT_STATX_SYNC_AS_STAT|AT_SYMLINK_NOFOLLOW, STATX_ALL, {}) = 0\n";
const WAIT: &str = "futex(0x5, FUTEX_WAIT_BITSET_PRIVATE, 4294967295, {tv_sec=7, tv_nsec=6}, FUTEX_BITSET_MATCH_ANY) = -1 ETIMEDOUT\n";
/// A lock another thread held, which no turn waits for with a time.
const LOCKED: &str = "futex(0x5, FUTEX_WAIT_PRIVATE, 2, NULL) = 0\n";
const SHARE: &str =
    "statx(AT_FDCWD</w>, \"/b/data/requests/share.json\", AT_STATX_SYNC_AS_STAT, ) = -1 ENOENT\n";
const STAT: &str = "statx(AT_FDCWD</w>, \"/v/n1.md\", AT_STATX_SYNC_AS_STAT, STATX_ALL, {}) = 0\n";

/// The turns of a daemon that opened its index, did `lines` in its first turn and went on.
fn turns_of(lines: &str) -> Vec<Turn> {
    let index = "openat(AT_FDCWD</w>, \"/b/data/cache.db\", O_RDWR) = 5</b/data/cache.db>\n";
    let text = format!("{index}{CONFIG}{LOOK}{lines}{WAIT}{CONFIG}{LOOK}");
    let places = [("/v", NOTES), ("/u", SESSIONS), ("/b", OWN)].map(|(p, n)| (p.to_string(), n));
    let (send, seen) = channel();
    turns(text.as_bytes(), "/v", &places, &send);
    drop(send);
    seen.iter()
        .skip(1)
        .map(|seen| match seen {
            Seen::Turn(turn) => turn,
            Seen::Said(line) => panic!("{line}"),
        })
        .collect()
}

#[test]
fn a_job_that_waits_or_reads_the_config_for_each_thing_is_one_turn() {
    for each in [
        format!("{WAIT}{STAT}"),
        format!("{CONFIG}{LOOK}{STAT}"),
        format!("{CONFIG}{WAIT}{LOOK}{STAT}"),
        format!("{WAIT}{CONFIG}{STAT}{LOOK}{STAT}"),
        format!("{WAIT}{CONFIG}statx(AT_FDCWD</w>, \"/v\", AT_STATX_SYNC_AS_STAT, ) = 0\n{STAT}"),
        // `Vault::open`, which looks as the loop does and then reads the links of the path.
        format!("{WAIT}{CONFIG}{LOOK}readlink(\"/v\", 0x7f, 1023) = -1 EINVAL\n{STAT}"),
    ] {
        let seen = turns_of(&each.repeat(200));
        assert_eq!(seen.len(), 1, "{each}");
        assert!(seen[0].files >= 200, "{each}");
    }
}

#[test]
fn a_loop_too_busy_to_wait_still_has_turns() {
    let busy = format!("{CONFIG}{LOOK}{SHARE}{STAT}");
    assert_eq!(turns_of(&busy.repeat(200)).len(), 201);
}

#[test]
fn a_call_on_no_file_does_not_hide_where_a_turn_begins() {
    let memory = "mmap(NULL, 4096, PROT_READ, MAP_PRIVATE|MAP_ANONYMOUS, -1, 0) = 0x7f\n";
    for between in [LOCKED, memory] {
        let waited = format!("{STAT}{WAIT}{CONFIG}{between}{LOOK}");
        assert_eq!(turns_of(&waited.repeat(200)).len(), 201, "{between}");
        let busy = format!("{CONFIG}{LOOK}{between}{SHARE}{STAT}");
        assert_eq!(turns_of(&busy.repeat(200)).len(), 201, "{between}");
    }
}

#[test]
fn a_database_is_one_of_brains_own() {
    let stat = |path: &str| format!("statx(AT_FDCWD</w>, \"{path}\", ) = 0\n");
    let counted = |path: &str| {
        let turn = &turns_of(&stat(path))[0];
        // Each turn has the config's call before its end.
        (turn.files - 1, turn.pages)
    };
    assert_eq!(counted("/b/data/brain.db-wal"), (0, 1));
    assert_eq!(counted("/b/data/brain-copies/1"), (0, 1));
    for path in [
        "/v/n.db.md",
        "/v/my-copies/n.md",
        "/u/.claude/projects/-w-a.db/s",
    ] {
        assert_eq!(counted(path), (1, 0), "{path}");
    }
    // Nor does a folder above brain's own make every file in it one.
    let mut turn = Turn::default();
    let own = "/tmp/x.db/b";
    turn.take(&stat(&format!("{own}/data/a.json")), &[(own.into(), OWN)]);
    assert_eq!((turn.files, turn.pages), (1, 0));
}

#[test]
fn a_saved_note_is_read_only_when_that_file_opened() {
    let saved = |path: &str, gave: &str| {
        let line = format!("openat(AT_FDCWD</w>, \"{path}\", O_RDONLY|O_CLOEXEC) = {gave}\n");
        turns_of(&line).remove(0).saved
    };
    let name = SAVED[0];
    let note = format!("/v/{name}");
    assert_eq!(saved(&note, &format!("5<{note}>")), [name]);
    let none: [&str; 0] = [];
    assert_eq!(saved(&note, "-1 ENOENT (No such file or directory)"), none);
    for other in [
        format!("/v/not-{name}"),
        format!("/v/a/{name}"),
        format!("/b/{name}"),
    ] {
        assert_eq!(saved(&other, &format!("5<{other}>")), none, "{other}");
    }
}

#[test]
fn only_the_look_at_the_followed_memory_is_counted_as_one() {
    let open = "openat(AT_FDCWD</w>, \"/u/.claude/projects\", O_RDONLY|O_DIRECTORY) = 8</u/.claude/projects>\n";
    let lock = |name: &str| {
        format!(
            "openat(AT_FDCWD</w>, \"/b/data/{name}\", O_RDWR) = 7</b/data/{name}>\n\
             flock(7</b/data/{name}>, LOCK_EX|LOCK_NB) = 0\n"
        )
    };
    let free = |name: &str| format!("close(7</b/data/{name}>) = 0\n");
    let (import, trim) = ("import.lock", "memory-trim.lock");
    let follows = |lines: &str| turns_of(lines)[0].follows;
    let look = format!("{}{open}{open}{}", lock(import), free(import));
    assert_eq!(follows(&look), 1);
    // A lock another program held: that look did nothing.
    let refused = lock(import).replace(" = 0", " = -1 EAGAIN (Resource temporarily unavailable)");
    assert_eq!(follows(&format!("{refused}{open}{}", free(import))), 0);
    // The trimmer's turn, a rekey, and a listing of the sessions after it.
    assert_eq!(follows(&format!("{}{open}{}", lock(trim), free(trim))), 0);
    assert_eq!(
        follows(&format!("{}{}{open}", lock(import), free(import))),
        0
    );
}

#[test]
fn a_lock_sqlite_tries_again_for_is_not_counted() {
    let lock = |kind: &str, end: &str| {
        format!("fcntl(6</b/data/brain.db-shm>, F_SETLK, {{l_type={kind}}}) = {end}\n")
    };
    let asked = |end: &str| {
        [
            lock("F_RDLCK", "0"),
            "fstat(5</b/data/brain.db>, {}) = 0\n".to_string(),
            lock("F_WRLCK", end),
            lock("F_UNLCK", "0"),
            "clock_nanosleep(CLOCK_REALTIME, 0, {tv_sec=0, tv_nsec=1000000}, NULL) = 0\n"
                .to_string(),
        ]
        .concat()
    };
    let refused = asked("-1 EAGAIN (Resource temporarily unavailable)");
    let pages = |lines: String| turns_of(&(lines + &lock("F_WRLCK", "0")))[0].pages;
    assert_eq!(pages(String::new()), 1);
    assert_eq!(pages(refused.repeat(RETRIES)), 1);
    // A job refused a lock for each thing is still over.
    assert_eq!(pages(refused.repeat(RETRIES + 200)), 1 + 200 * RETRY);
    // No more than a try can make is taken out, so what else was done before the sleep stays.
    let one_more = "fstat(5</b/data/brain.db>, {}) = 0\n".to_string() + &refused;
    assert_eq!(pages(one_more), 1 + 1);
    // One that sleeps for each thing with no lock refused has every call counted, those after a
    // refused try included.
    let granted = asked("0");
    assert_eq!(pages(granted.repeat(RETRIES)), 1 + RETRIES * RETRY);
    assert_eq!(pages(refused.clone() + &granted.repeat(9)), 1 + 9 * RETRY);
    // A refusal before another job's file call is not the reason for the sleep after it.
    let other = lock("F_WRLCK", "-1 EAGAIN (Resource temporarily unavailable)") + STAT;
    assert_eq!(pages(other + &granted), 1 + 1 + RETRY);
}
