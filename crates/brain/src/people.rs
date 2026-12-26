//! `brain people may-record` and `brain people note-decline`: what the call recorder, which cannot
//! link brain, asks of it. One JSON object on stdin, so a name never shows in a process list, and
//! nothing a caller sent is ever said back in a failure.

use std::ffi::OsString;
use std::io::Read;
use std::process::ExitCode;
use std::time::Duration;

use brain_index::people::{Name, Scope, Source, Verdict, may_record, note_decline};
use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use serde::{Deserialize, Serialize};

/// The recorder gives a question a second, so a locked store is given up on well before that.
const BUSY: Duration = Duration::from_millis(300);
const _: () = assert!(BUSY.as_millis() < 1000);
/// A no is a write, and one given up on is lost. The recorder waits ten seconds for it, and the
/// lock is taken twice: once to keep the no, once to copy it beside the words.
const KEEPING: Duration = Duration::from_secs(4);
const _: () = assert!(KEEPING.as_secs() * 2 < 10);

const DENY: u8 = 1;
const USAGE: u8 = 2;
/// Neither yes nor no: the recorder records nothing, and says brain did not answer.
const NO_ANSWER: u8 = 3;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Question {
    scope: String,
    who: Vec<Who>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Told {
    scope: String,
    source: String,
    evidence: String,
    who: Vec<Who>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Who {
    pid: Option<String>,
    names: Vec<String>,
}

#[derive(Serialize)]
struct Answer<'a> {
    verdict: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pids: Option<Vec<String>>,
}

/// Each entry's pid, when it has one, and the names it goes by.
type Entries = Vec<(Option<String>, Vec<Name>)>;

/// What a command does with its input.
type Command = fn(&str) -> Result<ExitCode, Failed>;

/// Why there is no answer. It holds nothing the caller sent.
enum Failed {
    Question,
    Record,
}

pub fn main(args: Vec<OsString>) -> ExitCode {
    let command: Option<Command> = match args.as_slice() {
        [only] if only == "may-record" => Some(ask),
        [only] if only == "note-decline" => Some(tell),
        _ => None,
    };
    let Some(command) = command else {
        eprintln!("brain: usage: brain people may-record|note-decline, with the question on stdin");
        return ExitCode::from(USAGE);
    };
    let mut input = String::new();
    let done = std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|_| Failed::Question)
        .and_then(|_| command(&input));
    done.unwrap_or_else(|failed| {
        eprintln!(
            "brain: {}",
            match failed {
                Failed::Question => "the question about people could not be read",
                Failed::Record => "brain's record of people could not be read or written",
            }
        );
        ExitCode::from(NO_ANSWER)
    })
}

fn ask(input: &str) -> Result<ExitCode, Failed> {
    let question: Question = serde_json::from_str(input).map_err(|_| Failed::Question)?;
    let scope: Scope = question.scope.parse().map_err(|_| Failed::Question)?;
    let who = named(question.who)?;
    let store = store(BUSY)?;
    let mut declined = false;
    let mut pids = Vec::new();
    for (pid, names) in who {
        match may_record(&store, &names, scope) {
            Verdict::Allow => {}
            Verdict::Declined => {
                declined = true;
                pids.extend(pid);
            }
            Verdict::Unreadable => return Err(Failed::Record),
        }
    }
    Ok(if declined {
        say("deny", Some(pids));
        ExitCode::from(DENY)
    } else {
        say("allow", None);
        ExitCode::SUCCESS
    })
}

fn tell(input: &str) -> Result<ExitCode, Failed> {
    let told: Told = serde_json::from_str(input).map_err(|_| Failed::Question)?;
    let scope: Scope = told.scope.parse().map_err(|_| Failed::Question)?;
    let source: Source = told.source.parse().map_err(|_| Failed::Question)?;
    let who = named(told.who)?;
    let names: Vec<Name> = who.into_iter().flat_map(|(_, names)| names).collect();
    // A no about nobody is a question that cannot be read, not a success.
    if names.is_empty() {
        return Err(Failed::Question);
    }
    let store = store(KEEPING)?;
    note_decline(
        &store,
        &names,
        scope,
        source,
        &told.evidence,
        SystemClock.now(),
    )
    .map_err(|_| Failed::Record)?;
    Ok(ExitCode::SUCCESS)
}

/// Each entry's pid and names, read whole before anything is asked or written. An entry nobody can
/// be matched by is a question that cannot be read.
fn named(who: Vec<Who>) -> Result<Entries, Failed> {
    who.into_iter()
        .map(|entry| {
            let names: Option<Vec<Name>> = entry.names.iter().map(|n| Name::new(n)).collect();
            let names = names.filter(|n| !n.is_empty()).ok_or(Failed::Question)?;
            Ok((entry.pid, names))
        })
        .collect()
}

fn store(busy: Duration) -> Result<Store, Failed> {
    Dirs::resolve()
        .and_then(|dirs| Store::open_current(&dirs.data, busy))
        .map_err(|_| Failed::Record)
}

fn say(verdict: &str, pids: Option<Vec<String>>) {
    let answer = serde_json::to_string(&Answer { verdict, pids });
    println!("{}", answer.expect("strings are always JSON"));
}
