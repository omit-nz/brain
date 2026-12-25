//! Asking, about a node that something outside can prove, the program the person named for its
//! kind in `work-programs.toml` beside the config. brain reads that file and never writes it: no
//! node, post, tool or command names a program. It is a file of its own because a release that
//! does not know a key of `config.toml` drops it when it saves one.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use brain_index::records::WriteError;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::process::output_within;
use brain_work::Work;
use brain_work::asks::{Answer, due, settle};
use brain_work::open::OpenNode;

use crate::daemon::{cancel_posts, test_ms};
use crate::out::terminal;

pub(crate) const FILE: &str = "work-programs.toml";

/// How long between two askings about one node.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a program may take over one answer.
const LIMIT: Duration = Duration::from_secs(30);
/// The most a program may say, in bytes.
const CAP: u64 = 4096;

/// The program of each kind, or why nobody can tell.
struct Programs(Result<BTreeMap<String, PathBuf>, String>);

impl Programs {
    fn load(config_dir: &Path) -> Programs {
        let text = match std::fs::read_to_string(config_dir.join(FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Programs(Ok(BTreeMap::new())),
            Err(e) => return Programs(Err(format!("{FILE} cannot be read: {}", e.kind()))),
        };
        // The parser's own words quote the file, and what is said here is shown to any session.
        Programs(toml::from_str(&text).map_err(|e| {
            let line = e
                .span()
                .map_or(1, |s| 1 + text[..s.start].matches('\n').count());
            format!("{FILE} cannot be used: line {line} is not a kind = 'program'")
        }))
    }

    fn ask(&self, kind: &str, reference: &str, limit: Duration) -> Result<Answer, String> {
        let programs = self.0.as_ref().map_err(String::clone)?;
        let program = programs
            .get(kind)
            .ok_or_else(|| format!("{FILE} names no program for {kind}"))?;
        if !program.is_absolute() {
            return Err(format!("{FILE} names no full path for {kind}"));
        }
        // Windows hands one of these to a shell.
        let batch =
            |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd");
        if program.extension().is_some_and(batch) {
            return Err(format!(
                "{FILE} names a batch file for {kind}, which needs a shell"
            ));
        }
        let mut command = Command::new(program);
        command.arg(reference);
        match output_within(command, limit, CAP) {
            Ok((status, out)) if status.success() => read(&out),
            Ok((status, _)) => Err(format!("its program failed, {status}")),
            Err(e) if e.kind() == ErrorKind::TimedOut => {
                Err(format!("its program took over {} seconds", limit.as_secs()))
            }
            Err(e) => Err(format!("its program did not run through: {e}")),
        }
    }
}

/// A program's answer: one line, `done: <what it read>`, `not yet` or `never: <what it read>`.
fn read(out: &[u8]) -> Result<Answer, String> {
    let text = std::str::from_utf8(out).map_err(|_| "its program's answer is not text")?;
    let line = text.trim();
    let (word, read) = line.split_once(':').unwrap_or((line, ""));
    let read = read.trim();
    match word {
        _ if line.contains('\n') => Err("its program said more than one line".into()),
        "done" if !read.is_empty() => Ok(Answer::Done(read.into())),
        "never" if !read.is_empty() => Ok(Answer::Never(read.into())),
        "not yet" => Ok(Answer::NotYet),
        _ => Err("its program said neither done, not yet nor never, with what it read".into()),
    }
}

/// Asks about each node that is due, one at a time. What newly could not be settled is said; what
/// failed as a whole is returned.
pub(crate) fn sweep(dirs: &Dirs, root: &Path, clock: &dyn Clock) -> anyhow::Result<()> {
    let every = test_ms("BRAIN_TEST_ASK_EVERY_MS").unwrap_or(EVERY);
    let limit = test_ms("BRAIN_TEST_ASK_LIMIT_MS").unwrap_or(LIMIT);
    let mut work = Work::open_in(&dirs.data)?;
    let now_ms = clock.now().as_millisecond();
    let due = due(work.conn(), now_ms, i64::try_from(every.as_millis())?)?;
    if due.is_empty() {
        return Ok(());
    }
    let programs = Programs::load(&dirs.config);
    for due in due {
        let answer = programs.ask(&due.kind, &due.reference, limit);
        let settled = match settle(work.conn(), clock.now().as_millisecond(), &due, answer) {
            Ok(settled) => settled,
            // Someone changed the node while its program ran; the next sweep asks anew.
            Err(WriteError::Stale { .. }) => continue,
            Err(why) => return Err(why.into()),
        };
        if let Some(why) = settled.trouble {
            eprintln!(
                "{}",
                terminal(&format!("programs: {} stays open: {why}", due.node))
            );
        }
        if let Some(closed) = settled.closed {
            cancel_posts(dirs, root, "programs", closed.cancel_follow_ups);
        }
    }
    Ok(())
}

/// What an open node closes on and how the last asking went, for one a program is asked about.
pub(crate) fn standing(n: &OpenNode, when: impl Fn(i64) -> String) -> Option<(String, String)> {
    let asks = n.asks.as_ref()?;
    let last = match asks.asked_at {
        _ if n.state != "locked" && n.state != "active" => format!("not asked while {}", n.state),
        None => "not asked yet".into(),
        Some(at) if asks.trouble.is_empty() => format!("said not yet, asked {}", when(at)),
        Some(at) => format!("{}, asked {}", asks.trouble, when(at)),
    };
    Some((format!("{}:{}", asks.kind, asks.reference), last))
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    #[test]
    fn an_answer_is_one_line_that_says_what_was_read() {
        let done = |s: &str| Ok(Answer::Done(s.into()));
        assert_eq!(
            read(b"done: paid at 4: in cash\n"),
            done("paid at 4: in cash")
        );
        assert_eq!(read(b"done: paid\r\n"), done("paid"));
        assert_eq!(
            read(b"never: sold out"),
            Ok(Answer::Never("sold out".into()))
        );
        assert_eq!(read(b"not yet\n"), Ok(Answer::NotYet));
        assert_eq!(read(b"not yet: on its way\n"), Ok(Answer::NotYet));
        for bad in [
            &b""[..],
            b"done",
            b"done:",
            b"never: ",
            b"Done: paid",
            b"undone: paid",
            b"yes",
            b"done: paid\nnot yet\n",
            b"done: \xff",
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_program_that_cannot_be_named_could_not_tell() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |text: Option<&str>| {
            if let Some(text) = text {
                write_atomic(
                    dir.path(),
                    Path::new(FILE),
                    text.as_bytes(),
                    Privacy::Normal,
                )
                .unwrap();
            }
            Programs::load(dir.path())
                .ask("shop", "17", LIMIT)
                .unwrap_err()
        };
        assert!(ask(None).contains("names no program for shop"));
        assert!(ask(Some("till = '/bin/till'")).contains("names no program for shop"));
        assert!(ask(Some("shop = 'brain-shop'")).contains("no full path"));
        let secret = ask(Some("till = '/bin/till'\nshop = [secret"));
        assert!(
            secret.contains("line 2") && !secret.contains("secret"),
            "{secret}"
        );
        let batch = dir.path().join("shop.CMD");
        let batch = ask(Some(&format!("shop = '{}'", batch.display())));
        assert!(batch.contains("shell"), "{batch}");
        let gone = dir.path().join("gone");
        let gone = ask(Some(&format!("shop = '{}'", gone.display())));
        assert!(gone.contains("did not run through"), "{gone}");
    }
}
