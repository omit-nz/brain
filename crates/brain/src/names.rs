//! `brain names check`: whether a text on stdin names anyone the sources list. A guard lets text
//! through only on exit 0 with `clean` printed, so everything that stops the check exits 3 and
//! none exits 1. Nothing printed holds a name, a folder a `*` stands for or an argument.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{UnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brain::out;
use brain_names::{Allow, Edge, Judge, NoGitSource, Wanted, full_id, load};
use brain_platform::dirs::Dirs;
use brain_platform::input;

use crate::names_inputs::{from_batch, from_paths};
use crate::names_seen;
use crate::records::records;

const NAMED: u8 = 1;
const USAGE: u8 = 2;
const NO_ANSWER: u8 = 3;

/// Fixed, since an argument may be a folder the shell wrote out from a `*`.
const HOW: &str = "usage: brain names check [--paths | --batch] [--word] [--list <path>]... \
                   [--allow <file>] [--ref \"$(git rev-parse <branch>)\"] [--only-lists], with the text, paths or records on \
                   stdin, or brain names status, or brain names accept";

#[derive(Default)]
struct Asked {
    word: bool,
    lists: Vec<PathBuf>,
    rev: Option<String>,
    only_lists: bool,
    many: Option<Many>,
    allow: Option<PathBuf>,
}

#[derive(Clone, Copy)]
enum Many {
    Paths,
    Batch,
}

enum Failed {
    Usage(String),
    Cannot(String),
}

pub fn main(args: Vec<OsString>) -> ExitCode {
    // A panic's own message can quote what it was reading.
    std::panic::set_hook(Box::new(|_| {}));
    guarded(|| match args.first().and_then(|a| a.to_str()) {
        Some("status") if args.len() == 1 => status(),
        Some("accept") if args.len() == 1 => accept(),
        _ => {
            let asked = asked(args).ok_or_else(|| Failed::Usage(HOW.into()))?;
            check(&asked)
        }
    })
}

fn folders() -> Result<Dirs, Failed> {
    Dirs::resolve().map_err(|_| Failed::Cannot("brain's folders cannot be told".into()))
}

fn print(lines: &[String]) -> Result<(), Failed> {
    let mut out = std::io::stdout().lock();
    lines
        .iter()
        .try_for_each(|line| writeln!(out, "{}", out::terminal(line)))
        .and_then(|()| out.flush())
        .map_err(|_| Failed::Cannot("the answer cannot be written".into()))
}

fn status() -> Result<ExitCode, Failed> {
    let dirs = folders()?;
    let (lines, ready) = names_seen::state(&dirs.config, &dirs.data);
    if ready {
        print(&["ready".into()])?;
        return Ok(ExitCode::SUCCESS);
    }
    print(&lines)?;
    Ok(ExitCode::from(NO_ANSWER))
}

fn accept() -> Result<ExitCode, Failed> {
    let asked = names_seen::ask_again(&folders()?).map_err(Failed::Cannot)?;
    let said = if asked {
        "brain is asking in a window on your screen"
    } else {
        "nothing waits for an answer"
    };
    print(&[said.into()])?;
    Ok(ExitCode::SUCCESS)
}

fn guarded(call: impl FnOnce() -> Result<ExitCode, Failed> + UnwindSafe) -> ExitCode {
    let (code, why) = match catch_unwind(call) {
        Ok(Ok(code)) => return code,
        Ok(Err(Failed::Usage(why))) => (USAGE, why),
        Ok(Err(Failed::Cannot(why))) => (NO_ANSWER, why),
        Err(_) => (NO_ANSWER, "the check stopped part way".into()),
    };
    let why = out::terminal(&format!("brain: {why}")).to_string();
    // Nothing is left to do about a stderr that cannot be written.
    let _ = writeln!(std::io::stderr(), "{why}");
    ExitCode::from(code)
}

fn asked(args: Vec<OsString>) -> Option<Asked> {
    let mut args = args.into_iter();
    if args.next()? != "check" {
        return None;
    }
    let mut asked = Asked::default();
    while let Some(arg) = args.next() {
        match arg.to_str()? {
            "--word" => asked.word = true,
            "--only-lists" => asked.only_lists = true,
            "--paths" if asked.many.is_none() => asked.many = Some(Many::Paths),
            "--batch" if asked.many.is_none() => asked.many = Some(Many::Batch),
            "--list" => asked.lists.push(value(&mut args)?.into()),
            "--allow" if asked.allow.is_none() => asked.allow = Some(value(&mut args)?.into()),
            "--ref" if asked.rev.is_none() => {
                let rev = value(&mut args)?.into_string().ok()?;
                asked.rev = Some(full_id(&rev).then_some(rev)?);
            }
            _ => return None,
        }
    }
    let lists = !asked.only_lists || !asked.lists.is_empty();
    // One text on stdin has no label for an allow line to name.
    let labelled = asked.allow.is_none() || asked.many.is_some();
    (lists && labelled).then_some(asked)
}

/// The value of an option. One that starts like an option is a value left out, and taking it
/// would lose that option.
fn value(args: &mut impl Iterator<Item = OsString>) -> Option<OsString> {
    args.next()
        .filter(|value| !value.as_encoded_bytes().starts_with(b"-"))
}

fn check(asked: &Asked) -> Result<ExitCode, Failed> {
    let cannot = |why: &str| Failed::Cannot(why.to_string());
    let dirs = if asked.only_lists {
        None
    } else {
        Some(folders()?)
    };
    let config = dirs.as_ref().map(|dirs| dirs.config.clone());
    let read = || {
        let dirs = dirs.as_ref().ok_or("cannot read the client records")?;
        records(&dirs.data)
    };
    let wanted = Wanted {
        config: config.as_deref(),
        lists: &asked.lists,
        rev: asked.rev.as_deref(),
        records: &read,
    };
    let sources = load(&wanted).map_err(|e| {
        if e.is::<NoGitSource>() {
            Failed::Usage(e.to_string())
        } else {
            Failed::Cannot(e.to_string())
        }
    })?;
    let mut matchers = Vec::new();
    for source in &sources {
        let names = source
            .names
            .as_ref()
            .map_err(|why| Failed::Cannot(format!("{} {why}", source.shown)))?;
        matchers.push(names);
    }
    for gap in sources.iter().filter_map(|source| source.gap()) {
        // Beside the answer, which a guard reads: a pipe no one reads must not change it.
        let _ = writeln!(std::io::stderr(), "{gap}");
    }
    if let Some(dirs) = &dirs {
        names_seen::gate(&dirs.data, &sources).map_err(cannot)?;
    }
    let allow = allowed(asked.allow.as_deref()).map_err(Failed::Cannot)?;
    let mut text = Vec::new();
    // One byte past the most that is read, so a longer text is still refused as too long. Many
    // inputs are read whole: the limit is on each, and a stream cut at it would pass some over.
    let most = match asked.many {
        None => brain_names::MOST_BYTES as u64 + 1,
        Some(_) => u64::MAX,
    };
    std::io::stdin()
        .take(most)
        .read_to_end(&mut text)
        .map_err(|_| cannot("the text cannot be read"))?;
    let edge = if asked.word { Edge::Word } else { Edge::Inside };
    let unsaid = |_| cannot("the answer cannot be written");
    let named = match asked.many {
        None => {
            let mut lines = BTreeSet::new();
            for names in matchers {
                lines.extend(names.find(&text, edge).map_err(cannot)?);
            }
            say(&lines).map_err(unsaid)?;
            !lines.is_empty()
        }
        Some(many) => {
            let inputs: Box<dyn Iterator<Item = _> + '_> = match many {
                Many::Paths => Box::new(from_paths(&text)),
                Many::Batch => Box::new(from_batch(&text).map_err(cannot)?.into_iter().map(Ok)),
            };
            let judge = Judge::new(&sources, &allow, edge).map_err(cannot)?;
            // Every input is judged before a line is printed: one too long to read ends the call.
            let named = inputs
                .map(|input| input.and_then(|input| judge.named(&input.label, &input.content)))
                .collect::<Result<Vec<bool>, _>>()
                .map_err(cannot)?;
            say_each(&named).map_err(unsaid)?;
            named.contains(&true)
        }
    };
    Ok(if named {
        ExitCode::from(NAMED)
    } else {
        ExitCode::SUCCESS
    })
}

/// The allow file of a call, or one that allows nothing.
fn allowed(file: Option<&Path>) -> Result<Allow, String> {
    let Some(file) = file else {
        return Allow::parse("").map_err(String::from);
    };
    let bytes = input::read_regular(file).map_err(|_| "the --allow file cannot be read")?;
    let text = String::from_utf8(bytes).map_err(|_| "the --allow file is not UTF-8")?;
    Allow::parse(&text).map_err(|why| format!("the --allow file {why}"))
}

fn say_each(named: &[bool]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for (index, named) in named.iter().enumerate() {
        let how = if *named { "named" } else { "clean" };
        writeln!(out, "{index} {how}")?;
    }
    writeln!(out, "checked {}", named.len())?;
    out.flush()
}

fn say(lines: &BTreeSet<u32>) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    if lines.is_empty() {
        writeln!(out, "clean")?;
    }
    for line in lines {
        writeln!(out, "{line}")?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_exits_3() {
        let code = guarded(|| panic!("zorblat"));
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::from(3)));
    }
}
