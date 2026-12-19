//! What the commands of a command line write into, each judged in the folder it runs in.

mod lex;
mod script;
mod words;

use std::collections::HashMap;

use lex::{Command, Item};

use super::{Guard, Kind, absolute, normalise, slashed};
use words::{args, assignment, base, substitute, unwrapped};

const REMOVES: &[&str] = &[
    "rm", "mv", "touch", "mkdir", "rmdir", "truncate", "ln", "unlink", "shred",
];
const COPIES: &[&str] = &["cp", "install", "rsync"];
const INTERPRETERS: &[&str] = &[
    "python",
    "node",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "osascript",
];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "fish"];
/// The words that open or join commands and are none themselves.
const KEYWORDS: &[&str] = &[
    "{", "then", "do", "else", "elif", "if", "while", "until", "!",
];
/// Shells and `eval` inside one another past this are not read.
const DEPTH: usize = 8;

/// The kind of folder a command line writes into by hand, none when it does not.
pub fn judge(
    guard: &Guard,
    line: &str,
    cwd: &str,
    resolve: &dyn Fn(&str) -> String,
) -> Option<Kind> {
    let mut state = State {
        dir: Some(normalise(&slashed(cwd))).filter(|d| !d.is_empty()),
        ..State::default()
    };
    let shell = Shell {
        guard,
        resolve,
        depth: 0,
    };
    shell.run(line, &mut state)
}

/// Where a shell is, and what it was told.
#[derive(Clone, Default)]
struct State {
    /// The current folder; none once it is not known.
    dir: Option<String>,
    pushed: Vec<Option<String>>,
    vars: HashMap<String, String>,
}

#[derive(Clone, Copy)]
struct Shell<'a> {
    guard: &'a Guard,
    /// A path as the file system names it.
    resolve: &'a dyn Fn(&str) -> String,
    depth: usize,
}

impl Shell<'_> {
    fn run(self, line: &str, state: &mut State) -> Option<Kind> {
        let mut outer = Vec::new();
        for item in lex::items(line) {
            match item {
                Item::Open => outer.push(state.clone()),
                Item::Close => *state = outer.pop().unwrap_or_default(),
                Item::Command(command) => {
                    if let Some(kind) = self.command(&command, state) {
                        return Some(kind);
                    }
                }
            }
        }
        None
    }

    /// The same shell, one inside the other.
    fn inner(self, line: &str, state: &mut State) -> Option<Kind> {
        let depth = self.depth + 1;
        (depth < DEPTH)
            .then(|| Shell { depth, ..self }.run(line, state))
            .flatten()
    }

    fn command(self, command: &Command, state: &mut State) -> Option<Kind> {
        if let Some(kind) = command.redirects.iter().find_map(|t| self.kept(t, state)) {
            return Some(kind);
        }
        let mut words: Vec<&str> = command.words.iter().map(String::as_str).collect();
        let keywords = words.iter().take_while(|w| KEYWORDS.contains(w)).count();
        words.drain(..keywords);
        if let ["for", name, "in", items @ ..] = words.as_slice() {
            match items.iter().find(|i| self.kept(i, state).is_some()) {
                Some(item) => {
                    let item = substitute(item, &state.vars);
                    state.vars.insert(name.to_string(), item);
                }
                None => {
                    state.vars.remove(*name);
                }
            }
            return None;
        }
        let assignments = words.iter().take_while(|w| assignment(w).is_some()).count();
        let mut local = state.clone();
        for (name, value) in words.drain(..assignments).filter_map(assignment) {
            let value = substitute(value, &local.vars);
            local.vars.insert(name.to_string(), value);
        }
        if words.is_empty() {
            state.vars = local.vars;
            return None;
        }
        self.words(&words, &command.bodies, state, &local)
    }

    /// One command by its name. `state` is what it may change, `local` what it was given.
    fn words(
        self,
        words: &[&str],
        bodies: &[String],
        state: &mut State,
        local: &State,
    ) -> Option<Kind> {
        let words = unwrapped(words)?;
        let (first, rest) = words.split_first()?;
        let cmd = base(first);
        match cmd {
            "brain" => None,
            "cd" => {
                state.dir = self.folder(rest, state);
                None
            }
            "pushd" => {
                state.pushed.push(state.dir.clone());
                state.dir = self.folder(rest, state);
                None
            }
            "popd" => {
                state.dir = state.pushed.pop().flatten();
                None
            }
            "export" | "declare" | "typeset" | "local" | "readonly" => {
                for (name, value) in rest.iter().copied().filter_map(assignment) {
                    let value = substitute(value, &state.vars);
                    state.vars.insert(name.to_string(), value);
                }
                None
            }
            "eval" => self.inner(&substitute(&rest.join(" "), &local.vars), state),
            "find" => self.find(rest, local),
            "dd" => rest
                .iter()
                .filter_map(|a| a.strip_prefix("of="))
                .find_map(|a| self.kept(a, local)),
            "tee" => self.any(&args(cmd, rest).operands, local),
            c if REMOVES.contains(&c) => {
                let args = args(c, rest);
                self.any(&args.operands, local)
                    .or_else(|| self.kept(args.target?, local))
            }
            c if COPIES.contains(&c) => {
                let args = args(c, rest);
                self.kept(args.target.or(args.operands.last().copied())?, local)
            }
            c if SHELLS.contains(&c) => self.shell(rest, bodies, local),
            c => {
                let c = c.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
                let args = args(c, rest);
                let skipped = usize::from(!args.scripted);
                let edited = args
                    .in_place
                    .then(|| self.any(args.operands.get(skipped..)?, local))
                    .flatten();
                edited.or_else(|| {
                    INTERPRETERS
                        .contains(&c)
                        .then(|| self.script(rest, bodies, local))
                        .flatten()
                })
            }
        }
    }

    /// The kind of folder one argument is in.
    fn kept(self, arg: &str, state: &State) -> Option<Kind> {
        let text = self.guard.expand(&substitute(arg, &state.vars));
        // What a command or an unknown name starts is no path yet: any folder it names counts.
        if text.is_empty() {
            return None;
        }
        if text.starts_with(['$', '`']) {
            return self.guard.names(&text);
        }
        let path = match &state.dir {
            Some(dir) if !absolute(&text) => format!("{dir}/{text}"),
            _ => text,
        };
        let path = normalise(&path);
        // The config holds the folder a link leads to, so a path through the link is followed.
        let followed = || {
            let real = absolute(&path).then(|| (self.resolve)(&path))?;
            self.guard.kind_of(&slashed(&real))
        };
        self.guard.kind_of(&path).or_else(followed)
    }

    fn any(self, args: &[&str], state: &State) -> Option<Kind> {
        args.iter().find_map(|a| self.kept(a, state))
    }

    /// Where `cd` or `pushd` with these arguments goes.
    fn folder(self, rest: &[&str], state: &State) -> Option<String> {
        let to = rest
            .iter()
            .find(|a| !a.starts_with('-') || a.len() == 1)
            .copied()
            .unwrap_or("~");
        let to = self.guard.expand(&substitute(to, &state.vars));
        if to == "-" || to.starts_with(['$', '`']) {
            return None;
        }
        if absolute(&to) {
            return Some(normalise(&to));
        }
        let dir = state.dir.as_ref()?;
        Some(normalise(&format!("{dir}/{to}")))
    }

    /// `find` writes by `-delete`, and by the command it runs on what it finds.
    fn find(self, rest: &[&str], state: &State) -> Option<Kind> {
        let flags = rest
            .iter()
            .take_while(|a| matches!(**a, "-H" | "-L" | "-P"))
            .count();
        let rest = &rest[flags..];
        let starts = rest
            .iter()
            .take_while(|a| !(a.starts_with('-') || matches!(**a, "(" | "!")))
            .count();
        let (mut paths, mut rest) = rest.split_at(starts);
        if paths.is_empty() {
            paths = &["."];
        }
        while let Some((word, after)) = rest.split_first() {
            rest = after;
            match *word {
                "-delete" => {
                    if let Some(kind) = self.any(paths, state) {
                        return Some(kind);
                    }
                }
                "-exec" | "-execdir" | "-ok" | "-okdir" => {
                    let end = rest.iter().position(|a| matches!(*a, ";" | "+"));
                    let (run, after) = rest.split_at(end.unwrap_or(rest.len()));
                    rest = after;
                    for path in paths {
                        let mut state = state.clone();
                        let mut found = *path;
                        if word.ends_with("dir") {
                            state.dir = self.folder(&[path], &state);
                            found = ".";
                        }
                        let words: Vec<String> =
                            run.iter().map(|w| w.replace("{}", found)).collect();
                        let words: Vec<&str> = words.iter().map(String::as_str).collect();
                        let local = state.clone();
                        if let Some(kind) = self.words(&words, &[], &mut state, &local) {
                            return Some(kind);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// A shell run by the command: its `-c` words, or the here-document it reads.
    fn shell(self, rest: &[&str], bodies: &[String], state: &State) -> Option<Kind> {
        let (mut at, mut command, mut stdin) = (0, false, false);
        while let Some(flag) = rest
            .get(at)
            .filter(|a| a.len() > 1 && a.starts_with(['-', '+']))
        {
            at += 1;
            if *flag == "--" {
                break;
            }
            if flag.starts_with("--") {
                at += usize::from(matches!(*flag, "--rcfile" | "--init-file"));
                continue;
            }
            command |= flag.starts_with('-') && flag.contains('c');
            stdin |= flag.contains('s');
            at += usize::from(flag.ends_with(['o', 'O']));
        }
        let mut child = state.clone();
        if command {
            let line = substitute(rest.get(at)?, &state.vars);
            let given: Vec<String> = rest
                .iter()
                .skip(at + 1)
                .map(|a| substitute(a, &state.vars))
                .collect();
            for (n, value) in given.iter().enumerate() {
                child.vars.insert(n.to_string(), value.clone());
            }
            let all = given.get(1..).unwrap_or_default().join(" ");
            child.vars.insert("@".into(), all);
            return self.inner(&line, &mut child);
        }
        if at < rest.len() && !stdin {
            return None;
        }
        bodies
            .iter()
            .find_map(|body| self.inner(body, &mut child.clone()))
    }

    /// An interpreter's script writes into a folder when it says it writes and it, its
    /// here-document or a variable it reads names the folder.
    fn script(self, rest: &[&str], bodies: &[String], state: &State) -> Option<Kind> {
        let said = [rest.join(" "), bodies.join("\n")].join("\n");
        if !script::writes(&said) {
            return None;
        }
        let mut read = substitute(&said, &state.vars);
        if ["environ", "getenv", "process.env"]
            .iter()
            .any(|e| said.contains(e))
        {
            for (name, value) in &state.vars {
                if said.contains(name.as_str()) {
                    read = format!("{read}\n{value}");
                }
            }
        }
        self.guard.names(&read).or_else(|| {
            script::opened_to_write(&said)
                .into_iter()
                .find_map(|path| self.kept(path, state))
        })
    }
}
