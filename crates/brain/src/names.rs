//! `brain names check`: whether a text on stdin names anyone the sources list. A guard lets text
//! through only on exit 0 with `clean` printed, so everything that stops the check exits 3 and
//! none exits 1. Nothing printed holds a name, a folder a `*` stands for or an argument.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{UnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::ExitCode;

use brain::out;
use brain_names::{Edge, Names, NoGitSource, Wanted, load};
use brain_platform::dirs::Dirs;

use crate::names_inputs::{Input, from_batch, from_paths};
use crate::records::records;

const NAMED: u8 = 1;
const USAGE: u8 = 2;
const NO_ANSWER: u8 = 3;

/// Fixed, since an argument may be a folder the shell wrote out from a `*`.
const HOW: &str = "usage: brain names check [--paths | --batch] [--word] [--list <path>]... \
                   [--ref <rev>] [--only-lists], with the text, paths or records on stdin";

#[derive(Default)]
struct Asked {
    word: bool,
    lists: Vec<PathBuf>,
    rev: Option<String>,
    only_lists: bool,
    many: Option<Many>,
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
    guarded(|| {
        let asked = asked(args).ok_or_else(|| Failed::Usage(HOW.into()))?;
        check(&asked)
    })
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
            "--list" => asked.lists.push(args.next()?.into()),
            "--ref" if asked.rev.is_none() => asked.rev = Some(args.next()?.into_string().ok()?),
            _ => return None,
        }
    }
    (!asked.only_lists || !asked.lists.is_empty()).then_some(asked)
}

fn check(asked: &Asked) -> Result<ExitCode, Failed> {
    let cannot = |why: &str| Failed::Cannot(why.to_string());
    let dirs = if asked.only_lists {
        None
    } else {
        Some(Dirs::resolve().map_err(|_| cannot("brain's folders cannot be told"))?)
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
    let mut text = Vec::new();
    std::io::stdin()
        .read_to_end(&mut text)
        .map_err(|_| cannot("the text cannot be read"))?;
    let edge = if asked.word { Edge::Word } else { Edge::Inside };
    let unsaid = |_| cannot("the answer cannot be written");
    let named = match asked.many {
        None => {
            let lines: BTreeSet<u32> = matchers
                .iter()
                .flat_map(|names| names.find(&text, edge))
                .collect();
            say(&lines).map_err(unsaid)?;
            !lines.is_empty()
        }
        Some(many) => {
            let inputs = match many {
                Many::Paths => from_paths(&text),
                Many::Batch => from_batch(&text),
            }
            .map_err(cannot)?;
            let named = judge(&matchers, &inputs, edge);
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

/// Whether each input names an entry, in its label or its content.
fn judge(matchers: &[&Names], inputs: &[Input], edge: Edge) -> Vec<bool> {
    let named = |input: &Input| {
        matchers
            .iter()
            .any(|names| names.is_in(&input.label, edge) || names.is_in(&input.content, edge))
    };
    inputs.iter().map(named).collect()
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
