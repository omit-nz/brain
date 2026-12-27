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
use brain_names::{Edge, NoGitSource, Wanted, full_id, load};
use brain_platform::dirs::Dirs;

const NAMED: u8 = 1;
const USAGE: u8 = 2;
const NO_ANSWER: u8 = 3;

/// Fixed, since an argument may be a folder the shell wrote out from a `*`.
const HOW: &str = "usage: brain names check [--word] [--list <path>]... \
                   [--ref \"$(git rev-parse <branch>)\"] [--only-lists], with the text on stdin";

#[derive(Default)]
struct Asked {
    word: bool,
    lists: Vec<PathBuf>,
    rev: Option<String>,
    only_lists: bool,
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
            "--list" => asked.lists.push(value(&mut args)?.into()),
            "--ref" if asked.rev.is_none() => {
                let rev = value(&mut args)?.into_string().ok()?;
                asked.rev = Some(Some(rev).filter(|rev| full_id(rev))?);
            }
            _ => return None,
        }
    }
    (!asked.only_lists || !asked.lists.is_empty()).then_some(asked)
}

/// The value of an option. One that starts like an option is a value left out, and taking it
/// would lose that option.
fn value(args: &mut impl Iterator<Item = OsString>) -> Option<OsString> {
    args.next()
        .filter(|value| !value.as_encoded_bytes().starts_with(b"-"))
}

fn check(asked: &Asked) -> Result<ExitCode, Failed> {
    let cannot = |why: &str| Failed::Cannot(why.to_string());
    let config = if asked.only_lists {
        None
    } else {
        Some(
            Dirs::resolve()
                .map_err(|_| cannot("brain's folders cannot be told"))?
                .config,
        )
    };
    let wanted = Wanted {
        config: config.as_deref(),
        lists: &asked.lists,
        rev: asked.rev.as_deref(),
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
    // One byte past the most that is read, so a longer text is still refused as too long.
    std::io::stdin()
        .take(brain_names::MOST_BYTES as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|_| cannot("the text cannot be read"))?;
    let edge = if asked.word { Edge::Word } else { Edge::Inside };
    let mut lines = BTreeSet::new();
    for names in matchers {
        lines.extend(names.find(&text, edge).map_err(cannot)?);
    }
    say(&lines).map_err(|_| cannot("the answer cannot be written"))?;
    Ok(if lines.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NAMED)
    })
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
