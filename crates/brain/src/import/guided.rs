//! `brain import guided`: where each provider keeps a person's history, how to ask for it, and the
//! import run on each file they name. ChatGPT comes first; Claude and Gemini can be skipped. A
//! file that is not there yet is said in one line, and the end names the one command to run again
//! once the email comes. Every word of the steps is here, in `STEPS`.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use brain_platform::dirs::Dirs;

use crate::config::Config;
use crate::import::provider::{self, NotIndexed, Provider};
use crate::out::terminal;

/// One screen: what to do, and what to answer with.
struct Screen {
    title: &'static str,
    lines: &'static [&'static str],
    asks: &'static str,
}

/// One provider: the memories its export leaves out, copied by hand and asked for first, then
/// the export itself.
struct Step {
    provider: Provider,
    memory: Option<Screen>,
    export: Screen,
}

const PLAIN_TEXT: &str = "Save it as plain text (in TextEdit, choose Format, Make Plain Text first; Notepad already is).";
const DROP: &str = "Drag the file into this window, or type its path, then press Enter.";

const STEPS: &[Step] = &[
    Step {
        provider: Provider::ChatGpt,
        memory: Some(Screen {
            title: "ChatGPT, step 1 of 2: what ChatGPT remembers about you",
            lines: &[
                "ChatGPT's export leaves these out, so copy them by hand first.",
                "1. Open https://chatgpt.com/#settings/Personalization",
                "2. Go to Settings, Personalization, Memory, Manage.",
                "3. Copy every line into a new text file.",
                PLAIN_TEXT,
                DROP,
            ],
            asks: "The text file (Enter if not yet, none if it remembers nothing, skip to leave ChatGPT out)",
        }),
        export: Screen {
            title: "ChatGPT, step 2 of 2: your conversations",
            lines: &[
                "1. Open https://chatgpt.com/#settings/DataControls",
                "2. Go to Settings, Data controls, Export data, and confirm.",
                "3. ChatGPT emails you a link. Download the zip it gives.",
                DROP,
            ],
            asks: "The zip (Enter if the email has not come yet)",
        },
    },
    Step {
        provider: Provider::Claude,
        memory: None,
        export: Screen {
            title: "Claude: your conversations, and what Claude remembers",
            lines: &[
                "1. Open https://claude.ai/settings/privacy",
                "2. Go to Settings, Privacy, Export data.",
                "3. Claude emails you a link. Download the zip it gives; it holds Claude's memory too.",
                DROP,
            ],
            asks: "The zip (Enter if the email has not come yet, skip if you do not use Claude)",
        },
    },
    Step {
        provider: Provider::Gemini,
        memory: Some(Screen {
            title: "Gemini, step 1 of 2: what Gemini remembers about you",
            lines: &[
                "Google Takeout leaves this out, so copy it by hand first.",
                "1. Open https://gemini.google.com/saved-info",
                "2. Copy every line into a new text file.",
                PLAIN_TEXT,
                DROP,
            ],
            asks: "The text file (Enter if not yet, none if nothing is saved, skip if you do not use Gemini)",
        }),
        export: Screen {
            title: "Gemini, step 2 of 2: your conversations",
            lines: &[
                "1. Open https://takeout.google.com",
                "2. Click Deselect all, then tick My Activity.",
                "3. Under All activity data included, choose Gemini Apps alone.",
                "4. Under Multiple formats, set My Activity to JSON.",
                "5. Next step, then Create export. Google emails you a link. Download the zip.",
                DROP,
            ],
            asks: "The zip (Enter if the email has not come yet)",
        },
    },
];

/// What a screen adds when an earlier run brought in what it asks for, or only the memories of it.
const ALREADY: &str = "Already in brain: Enter keeps it as it is, or give a newer file.";
const MEMORIES_ALONE: &str = "The memories are already in brain, and no conversation is yet.";

const CHATGPT_APP: &str = "ChatGPT's own app can search brain too, on a plan that allows a \
                           custom MCP server: https://github.com/omit-nz/brain/blob/main/docs/other-tools.md";

/// What one answer comes to.
#[derive(Debug, PartialEq)]
enum Answer {
    Skip,
    /// There is nothing to bring in here, now or later.
    Nothing,
    NotYet,
    /// They named a file that is not there.
    Missing(PathBuf),
    File(PathBuf),
}

/// The guided import, on stdin and stdout.
pub fn run(dirs: &Dirs) -> anyhow::Result<()> {
    // The notes folder comes first: without it there is nowhere to import into.
    let vault = Config::load(dirs)?.vault;
    let home = std::env::home_dir();
    let mut input = std::io::stdin().lock();
    let mut waiting = false;
    println!(
        "Bring your ChatGPT, Claude and Gemini history into brain. Each emails you a link to a \
         zip, which can take from minutes to a day; press Enter at any question to do it later."
    );
    for step in STEPS {
        let (memory_in, export_in) = provider::already_in(&vault, step.provider);
        // An export that holds the memories too, of which only those are in. They may have come
        // from a file of their own, or from an export with no conversation in it, and nothing
        // says which, so both are told as they are: these are in, the conversations are not.
        let memory_alone = step.memory.is_none() && memory_in && !export_in;
        let pasted = match &step.memory {
            Some(screen) => match ask(
                &mut input,
                screen,
                memory_in.then_some(ALREADY),
                home.as_deref(),
            )? {
                Answer::Skip => {
                    println!("{}: left out.", step.provider);
                    continue;
                }
                answer => Some(answer),
            },
            None => None,
        };
        let already = match memory_alone {
            true => Some(MEMORIES_ALONE),
            false => export_in.then_some(ALREADY),
        };
        let export = match ask(&mut input, &step.export, already, home.as_deref())? {
            Answer::Nothing => Answer::Skip,
            answer => answer,
        };
        if matches!(pasted, None | Some(Answer::Nothing)) && export == Answer::Skip {
            println!("{}: left out.", step.provider);
            continue;
        }
        let file = |a: Option<&Answer>| match a {
            Some(Answer::File(p)) => Some(p.clone()),
            _ => None,
        };
        let (pasted_file, export_file) = (file(pasted.as_ref()), file(Some(&export)));
        if pasted_file.is_some() || export_file.is_some() {
            waiting |= !bring_in(
                dirs,
                step.provider,
                export_file.as_deref(),
                pasted_file.as_deref(),
            );
        }
        let parts = [
            (pasted.as_ref(), memory_in, "the memories"),
            (
                Some(&export),
                export_in,
                if memory_alone {
                    "the conversations"
                } else {
                    "the export"
                },
            ),
        ];
        let asked = parts.iter().filter(|(a, ..)| a.is_some()).count();
        let mut later = Vec::new();
        let mut kept = Vec::new();
        let mut missing = String::new();
        for (answer, already, what) in parts {
            match answer {
                Some(Answer::NotYet) if already => kept.push(what),
                Some(Answer::NotYet) => later.push(what),
                Some(Answer::Missing(p)) => {
                    later.push(what);
                    missing.push_str(&format!("; nothing is at {}", p.display()));
                }
                _ => {}
            }
        }
        if later.is_empty() {
            // A skip at the export, after a memory file, leaves the rest out as any skip does.
            if export == Answer::Skip {
                println!("{}: left out.", step.provider);
            } else if kept.len() == asked {
                println!("{}: already in.", step.provider);
            } else if !kept.is_empty() {
                println!("{}: {} already in.", step.provider, kept.join(" and "));
            }
            continue;
        }
        waiting = true;
        if memory_alone {
            kept.push("the memories");
        }
        let line = match later.len() == asked && kept.is_empty() {
            true => format!("{}: not yet{missing}.", step.provider),
            false => format!(
                "{}: {} not yet{missing}{}.",
                step.provider,
                later.join(" and "),
                match kept.is_empty() {
                    true => String::new(),
                    false => format!("; {} already in", kept.join(" and ")),
                }
            ),
        };
        println!("{}", terminal(&line));
    }
    println!();
    if waiting {
        println!(
            "{}",
            terminal(&format!(
                "When the email comes, run this to bring in the rest:\n  {}",
                this_brain("import guided")
            ))
        );
    }
    println!("{CHATGPT_APP}");
    Ok(())
}

/// Imports what the person named, saying what comes of it; whether all of it is in. One file that
/// cannot be brought in does not keep the other out.
fn bring_in(dirs: &Dirs, provider: Provider, export: Option<&Path>, pasted: Option<&Path>) -> bool {
    let Err(e) = provider::run(dirs, provider, export, pasted) else {
        return true;
    };
    // Notes that are written are in, whatever the index made of them.
    if e.is::<NotIndexed>() {
        println!("{}", terminal(&format!("{provider}: {e:#}")));
        return true;
    }
    if export.is_some() && pasted.is_some() {
        let memories = bring_in(dirs, provider, None, pasted);
        return bring_in(dirs, provider, export, None) && memories;
    }
    let line = format!("{provider}: not brought in: {e:#}");
    println!("{}", terminal(&line));
    false
}

/// Shows `screen` and reads one answer; no more input is not yet. A line that is not UTF-8 (a
/// Windows console on an older code page) is read as near as it can be, never as an error.
fn ask(
    input: &mut impl BufRead,
    screen: &Screen,
    already: Option<&str>,
    home: Option<&Path>,
) -> anyhow::Result<Answer> {
    println!("\n{}", screen.title);
    for line in screen.lines {
        println!("  {line}");
    }
    if let Some(already) = already {
        println!("  {already}");
    }
    print!("{}: ", screen.asks);
    std::io::stdout().flush()?;
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line)?;
    Ok(answer(&String::from_utf8_lossy(&line), home, windows()))
}

/// What a typed line comes to: skip, none, not yet, or a path.
fn answer(line: &str, home: Option<&Path>, windows: bool) -> Answer {
    let typed = line.trim();
    if typed.is_empty() {
        return Answer::NotYet;
    }
    if typed.eq_ignore_ascii_case("skip") {
        return Answer::Skip;
    }
    if typed.eq_ignore_ascii_case("none") {
        return Answer::Nothing;
    }
    let paths = typed_paths(typed, windows);
    let at = |p: &String| match home {
        Some(home) => crate::setup::typed(home, PathBuf::from(p)),
        None => PathBuf::from(p),
    };
    match paths.iter().map(at).find(|p| p.exists()) {
        Some(found) => Answer::File(found),
        None => Answer::Missing(at(&paths[0])),
    }
}

/// The spellings a pasted path may stand for, most likely first. Windows' Copy as path and a
/// file dropped into PowerShell come in quotes; a file dropped into a Unix terminal comes with
/// each space behind a backslash, which on Windows separates folders, or as its shell quotes it.
/// PowerShell doubles a single quote inside single quotes.
fn typed_paths(typed: &str, windows: bool) -> Vec<String> {
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|q| {
            typed
                .strip_prefix(*q)
                .and_then(|t| t.strip_suffix(*q))
                .filter(|_| typed.len() >= 2)
        })
        .unwrap_or(typed)
        .to_string();
    let mut paths = vec![unquoted.clone()];
    let other = if windows {
        typed.starts_with('\'').then(|| undoubled(&unquoted))
    } else {
        // Left open by an apostrophe typed as it is, it is no shell's word, and only its
        // backslashes are read.
        shell_word(typed).or_else(|| Some(unescaped(&unquoted)))
    };
    paths.extend(other.filter(|p| *p != unquoted));
    paths
}

/// `typed` with each character behind a backslash as it is.
fn unescaped(typed: &str) -> String {
    let mut plain = String::new();
    let mut chars = typed.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => plain.extend(chars.next()),
            c => plain.push(c),
        }
    }
    plain
}

/// `typed` as a Unix shell reads one word: nothing is special in single quotes, a backslash in
/// double quotes only before what is special there, and outside them it keeps the next character.
/// `None` when a quote is left open. A space outside quotes stays, since a typed path may hold one.
fn shell_word(typed: &str) -> Option<String> {
    let mut word = String::new();
    let mut quote = None;
    let mut chars = typed.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\') => word.extend(chars.next()),
            (Some('"'), '\\') => match chars.next_if(|n| "\\\"$`".contains(*n)) {
                Some(special) => word.push(special),
                None => word.push('\\'),
            },
            (_, c) => word.push(c),
        }
    }
    quote.is_none().then_some(word)
}

/// Whether paths and commands are Windows' own.
fn windows() -> bool {
    std::env::consts::FAMILY == "windows"
}

/// This brain running `args`, by its whole path: straight after an install, `brain` may not be on
/// PATH yet (a new Terminal or PowerShell window finds it).
pub(crate) fn this_brain(args: &str) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("brain"));
    command_line(&exe, windows(), args)
}

/// `path` inside PowerShell's single quotes, which a typographic single quote ends as the plain
/// one does: each is doubled.
fn doubled(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        out.push(c);
        if is_powershell_quote(c) {
            out.push(c);
        }
    }
    out
}

/// What `doubled` made of a path, read back.
fn undoubled(quoted: &str) -> String {
    let mut out = String::new();
    let mut chars = quoted.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if is_powershell_quote(c) {
            chars.next_if(|n| is_powershell_quote(*n));
        }
    }
    out
}

fn is_powershell_quote(c: char) -> bool {
    c == '\'' || ('\u{2018}'..='\u{201B}').contains(&c)
}

/// `exe` running `args`, as the person's own shell takes it: PowerShell runs a quoted path only
/// behind `&`, and doubles a single quote inside one.
fn command_line(exe: &Path, windows: bool, args: &str) -> String {
    let path = exe.display().to_string();
    if windows {
        return format!("& '{}' {args}", doubled(&path));
    }
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    match plain {
        true => format!("{path} {args}"),
        false => format!("'{}' {args}", path.replace('\'', r"'\''")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_windows_path_loses_its_quotes_and_keeps_its_backslashes() {
        for typed in [
            r#""C:\Users\Ann Example\Downloads\export.zip""#,
            r"'C:\Users\Ann Example\Downloads\export.zip'",
            r"C:\Users\Ann Example\Downloads\export.zip",
        ] {
            assert_eq!(
                typed_paths(typed, true),
                [r"C:\Users\Ann Example\Downloads\export.zip"]
            );
        }
    }

    #[test]
    fn a_path_powershell_quoted_has_its_apostrophe_back() {
        assert_eq!(
            typed_paths(r"'C:\Users\Ann O''Neil\export.zip'", true),
            [
                r"C:\Users\Ann O''Neil\export.zip",
                r"C:\Users\Ann O'Neil\export.zip"
            ]
        );
        assert_eq!(
            typed_paths("'C:\\Ann O\u{2019}\u{2019}Neil\\x.zip'", true)[1],
            "C:\\Ann O\u{2019}Neil\\x.zip"
        );
        // Nothing is doubled in double quotes, or in none.
        for typed in [r#""C:\Ann''s\x.zip""#, r"C:\Ann''s\x.zip"] {
            assert_eq!(typed_paths(typed, true), [r"C:\Ann''s\x.zip"]);
        }
    }

    #[test]
    fn a_backslash_a_unix_shell_would_keep_is_kept() {
        assert_eq!(typed_paths(r"'/tmp/a\ b'", false), [r"/tmp/a\ b"]);
    }

    #[test]
    fn a_path_dropped_into_a_unix_terminal_has_its_spaces_back() {
        assert_eq!(
            typed_paths(r"/Users/ann/My\ Export.zip", false),
            [r"/Users/ann/My\ Export.zip", "/Users/ann/My Export.zip"]
        );
    }

    #[test]
    fn a_path_a_unix_terminal_quoted_is_read_as_its_shell_would() {
        let last = |typed| typed_paths(typed, false).pop().unwrap();
        for (typed, path) in [
            (r"'/home/a/Ann'\''s/export.zip'", "/home/a/Ann's/export.zip"),
            (
                r"'/home/a/Ann'\''s My Files/x.zip'",
                "/home/a/Ann's My Files/x.zip",
            ),
            (
                r#"'/home/a/Ann'"'"'s/export.zip'"#,
                "/home/a/Ann's/export.zip",
            ),
            (r"/home/a/Ann\'s\ zips/x.zip", "/home/a/Ann's zips/x.zip"),
            (r#""/home/a/Ann's \$1/x.zip""#, "/home/a/Ann's $1/x.zip"),
            (r"/home/a/Ann's\ zips/x.zip", "/home/a/Ann's zips/x.zip"),
            ("/home/a/Ann's/x.zip", "/home/a/Ann's/x.zip"),
        ] {
            assert_eq!(last(typed), path, "{typed}");
        }
    }

    #[test]
    fn skip_and_enter_and_a_missing_file() {
        assert_eq!(answer("  SKIP \n", None, false), Answer::Skip);
        assert_eq!(answer("\n", None, false), Answer::NotYet);
        let gone = std::env::temp_dir().join("brain-guided-no-such-folder/gone.zip");
        assert_eq!(
            answer(&format!("\"{}\"\n", gone.display()), None, false),
            Answer::Missing(gone)
        );
    }

    #[test]
    fn the_command_to_run_again_names_the_whole_path() {
        assert_eq!(
            command_line(
                Path::new("/Users/ann/.local/bin/brain"),
                false,
                "import guided"
            ),
            "/Users/ann/.local/bin/brain import guided"
        );
        assert_eq!(
            command_line(Path::new("/opt/my apps/brain"), false, "import guided"),
            "'/opt/my apps/brain' import guided"
        );
        assert_eq!(
            command_line(
                Path::new(r"C:\Users\Ann O'Neil\brain\brain.exe"),
                true,
                "import guided"
            ),
            r"& 'C:\Users\Ann O''Neil\brain\brain.exe' import guided"
        );
        for quote in '\u{2018}'..='\u{201B}' {
            assert_eq!(
                command_line(
                    Path::new(&format!("C:\\O{quote}Neil\\brain.exe")),
                    true,
                    "x"
                ),
                format!("& 'C:\\O{quote}{quote}Neil\\brain.exe' x")
            );
        }
    }
}
