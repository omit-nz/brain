//! `brain hook pre-write`: a write by hand into the vault or a memory folder, refused before it
//! happens, with the brain command that does it. A memory folder is any `projects/<project>/memory`
//! (every Claude Code config folder keeps its auto-memory there); the vault and any more folders
//! come from the config. There is no way to switch it off: the config only names more folders and
//! the paths inside them that stay open.
//!
//! An `Edit`, and a `Write` over a file that exists, pass and are counted: a correction is never
//! blocked until brain has a command for it. Everything else that writes there is refused: a new
//! file, and from a shell a redirect, `tee`, `sed -i`, `rm`, `mv`, `cp` and the like.

use std::path::Path;

use brain_platform::fs::{Privacy, write_atomic};
use serde::Deserialize;
use serde_json::{Value, json};

/// Where a protected path is, so the refusal names the command that fits it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Memory,
    Vault,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Pass,
    /// Passed, and counted: an edit by hand into a folder of this kind.
    Counted(Kind),
    Deny(Kind),
}

/// What is protected.
pub struct Guard {
    pub home: String,
    pub vault: Vec<String>,
    pub more: Vec<String>,
    pub except: Vec<String>,
}

impl Guard {
    /// The paths as text with `/` between folders, as a shell command writes them. A folder that
    /// is reached through a link stands under both its names.
    pub fn new(
        home: &Path,
        vault: Option<&Path>,
        more: &[impl AsRef<Path>],
        except: &[impl AsRef<Path>],
    ) -> Guard {
        let names = |p: &Path| {
            let text = |p: &Path| {
                slashed(&p.to_string_lossy())
                    .trim_end_matches('/')
                    .to_string()
            };
            let mut names = vec![text(p)];
            names.push(text(Path::new(&resolved(&p.to_string_lossy()))));
            names.dedup();
            names
        };
        let all = |ps: &[&Path]| ps.iter().flat_map(|p| names(p)).collect::<Vec<_>>();
        let more: Vec<&Path> = more.iter().map(AsRef::as_ref).collect();
        let except: Vec<&Path> = except.iter().map(AsRef::as_ref).collect();
        Guard {
            home: names(home).remove(0),
            vault: vault.map(names).unwrap_or_default(),
            more: all(&more),
            except: all(&except),
        }
    }

    fn expand(&self, text: &str) -> String {
        let mut text = slashed(text);
        for var in ["$HOME", "${HOME}"] {
            text = text.replace(var, &self.home);
        }
        if text == "~" || text.starts_with("~/") {
            text.replace_range(..1, &self.home);
        }
        text.replace(" ~/", &format!(" {}/", self.home))
            .replace("=~/", &format!("={}/", self.home))
            .replace("\"~/", &format!("\"{}/", self.home))
            .replace("'~/", &format!("'{}/", self.home))
    }

    fn roots(&self) -> impl Iterator<Item = &String> {
        self.vault
            .iter()
            .chain(&self.more)
            .filter(|r| !r.is_empty())
    }

    /// The kind of folder `text` names anywhere in it, the first it finds.
    fn names(&self, text: &str) -> Option<Kind> {
        let mut text = self.expand(text);
        for open in &self.except {
            text = text.replace(open.as_str(), "");
        }
        let mut found = self
            .roots()
            .filter_map(|root| inside(&text, root))
            .map(|at| (at, Kind::Vault))
            .collect::<Vec<_>>();
        found.extend(memory_at(&text).map(|at| (at, Kind::Memory)));
        found.into_iter().min_by_key(|(at, _)| *at).map(|(_, k)| k)
    }

    /// The kind of folder one path is in.
    fn kind_of(&self, path: &str) -> Option<Kind> {
        let mut path = self.expand(path);
        for open in &self.except {
            path = path.replace(open.as_str(), "");
        }
        if self.roots().any(|root| inside(&path, root) == Some(0)) {
            return Some(Kind::Vault);
        }
        memory_at(&path).map(|_| Kind::Memory)
    }
}

fn slashed(text: &str) -> String {
    text.replace('\\', "/")
}

/// Where `root` first stands in `text` as a whole folder: followed by `/`, a quote, a space or the
/// end, and not the tail of a longer name.
fn inside(text: &str, root: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find(root).map(|i| i + from) {
        let before = text[..at].chars().next_back();
        let after = text[at + root.len()..].chars().next();
        let whole_before =
            before.is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.'));
        let whole_after = after
            .is_none_or(|c| matches!(c, '/' | ' ' | '"' | '\'' | ';' | '&' | '|' | ')' | '\n'));
        if whole_before && whole_after {
            return Some(at);
        }
        from = at + root.len();
    }
    None
}

/// Where a `projects/<project>/memory` folder first stands in `text`.
fn memory_at(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find("projects/").map(|i| i + from) {
        let rest = &text[at + "projects/".len()..];
        let mut parts = rest.splitn(3, '/');
        let (project, folder) = (parts.next()?, parts.next().unwrap_or(""));
        let folder_end = folder
            .split(|c: char| c.is_whitespace() || "\"';&|)".contains(c))
            .next()
            .unwrap_or("");
        if !project.is_empty() && !project.contains(char::is_whitespace) && folder_end == "memory" {
            return Some(at);
        }
        from = at + "projects/".len();
    }
    None
}

/// What Claude Code passes a `PreToolUse` hook.
#[derive(Deserialize)]
struct Payload {
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    cwd: String,
}

/// The decision on one call. `exists` says whether a path is a file, for a `Write`. A payload of
/// another shape, or a tool it does not know, passes: it cannot refuse what it cannot read.
pub fn decide(
    guard: &Guard,
    payload: &str,
    exists: impl Fn(&str) -> bool,
    resolve: impl Fn(&str) -> String,
) -> Decision {
    let Ok(p) = serde_json::from_str::<Payload>(payload) else {
        return Decision::Pass;
    };
    let path = p
        .tool_input
        .get("file_path")
        .and_then(Value::as_str)
        .map(&resolve);
    let path = path.as_deref();
    match (p.tool_name.as_str(), path) {
        ("Write", Some(path)) => match guard.kind_of(path) {
            None => Decision::Pass,
            Some(kind) if exists(path) => Decision::Counted(kind),
            Some(kind) => Decision::Deny(kind),
        },
        ("Edit", Some(path)) => guard
            .kind_of(path)
            .map_or(Decision::Pass, Decision::Counted),
        ("Bash", _) => match p.tool_input.get("command").and_then(Value::as_str) {
            Some(command) => shell(guard, command, &p.cwd).map_or(Decision::Pass, Decision::Deny),
            None => Decision::Pass,
        },
        _ => Decision::Pass,
    }
}

const COUNTS: &str = "hand-edits.json";

/// Adds one to how many edits by hand passed into a folder of this kind: only the count, never
/// a path or a word. Two hooks at once can lose a count; nothing reads it for more than a rate.
pub fn count(data: &Path, kind: Kind) {
    let mut counts: serde_json::Map<String, Value> = std::fs::read(data.join(COUNTS))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let key = match kind {
        Kind::Memory => "memory",
        Kind::Vault => "vault",
    };
    let n = counts.get(key).and_then(Value::as_u64).unwrap_or(0) + 1;
    counts.insert(key.into(), n.into());
    if let Ok(bytes) = serde_json::to_vec(&counts) {
        let _ = write_atomic(data, Path::new(COUNTS), &bytes, Privacy::Private);
    }
}

/// The hook's answer for a refusal.
pub fn deny_json(kind: Kind) -> String {
    let reason = match kind {
        Kind::Memory => {
            "brain keeps this memory folder: write a memory with `brain memory add` (--type, --name, --title, --description, --folder, the words on standard input), which also puts its line in the right index. Do not write the file or an index by hand."
        }
        Kind::Vault => {
            "brain keeps this vault: add a note with `brain add` or the capture tool, and change one with the correct tool. Do not write into it by hand."
        }
    };
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
    .to_string()
}

// ---- the shell

/// A word of a command line, or what ends a command.
#[derive(Debug, PartialEq)]
enum Tok {
    Word(String),
    /// `&&`, `||`, `;`, `|`, `&` or a new line.
    End,
    /// `>`, `>>` or `&>`: the next word is a file.
    Redirect,
}

/// The words and ends of `command`, quotes taken off.
fn tokens(command: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = command.chars().peekable();
    macro_rules! flush {
        () => {
            if let Some(w) = word.take() {
                out.push(Tok::Word(w));
            }
        };
    }
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => flush!(),
            '\n' => {
                flush!();
                out.push(Tok::End);
            }
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    w.push(c);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => w.extend(chars.next()),
                        c => w.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_with(String::new).extend(chars.next()),
            '#' if word.is_none() => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push(Tok::End);
                        break;
                    }
                }
            }
            ';' => {
                flush!();
                out.push(Tok::End);
            }
            '|' | '&' => {
                if c == '&' && chars.peek() == Some(&'>') {
                    chars.next();
                    flush!();
                    out.push(Tok::Redirect);
                    continue;
                }
                if matches!(chars.peek(), Some('|' | '&')) {
                    chars.next();
                }
                flush!();
                out.push(Tok::End);
            }
            '>' => {
                // `2>`: the digits before it name a stream, not a word.
                if word
                    .as_deref()
                    .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                flush!();
                match chars.peek() {
                    Some('&') => {
                        chars.next();
                        // `>&2` copies a stream; `>&file` writes one.
                        if chars
                            .peek()
                            .is_some_and(|c| !c.is_ascii_digit() && *c != '-')
                        {
                            out.push(Tok::Redirect);
                        }
                    }
                    Some('>' | '|') => {
                        chars.next();
                        out.push(Tok::Redirect);
                    }
                    _ => out.push(Tok::Redirect),
                }
            }
            '<' => flush!(),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    flush!();
    out
}

/// `command` with the bodies of its here-documents taken out.
fn without_bodies(command: &str) -> String {
    let mut out = String::new();
    let mut waiting: Vec<(String, bool)> = Vec::new();
    for line in command.split_inclusive('\n') {
        if let Some((delim, dash)) = waiting.first() {
            let l = line.trim_end_matches('\n');
            if (if *dash { l.trim_start_matches('\t') } else { l }) == delim {
                waiting.remove(0);
            }
            continue;
        }
        out.push_str(line);
        let mut rest = line;
        while let Some(at) = rest.find("<<") {
            rest = &rest[at + 2..];
            if rest.starts_with('<') {
                rest = &rest[1..];
                continue;
            }
            let dash = rest.starts_with('-');
            let body = rest.trim_start_matches('-').trim_start();
            let delim: String = body
                .chars()
                .take_while(|c| !c.is_whitespace() && !";&|<>".contains(*c))
                .filter(|c| !matches!(c, '\'' | '"' | '\\'))
                .collect();
            if !delim.is_empty() {
                waiting.push((delim, dash));
            }
        }
    }
    out
}

const REMOVES: &[&str] = &[
    "rm", "mv", "touch", "mkdir", "rmdir", "truncate", "ln", "unlink", "shred",
];
const COPIES: &[&str] = &["cp", "install", "rsync"];
const INTERPRETERS: &[&str] = &[
    "python",
    "python3",
    "node",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "osascript",
];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "fish"];
const WRAPPERS: &[&str] = &["sudo", "env", "command", "nohup", "time", "exec", "nice"];
/// What a script of another language says when it writes.
const WRITES: &[&str] = &[
    ".write(",
    "write_text",
    "write_bytes",
    "writeFile",
    "appendFile",
    "'w'",
    "\"w\"",
    "'a'",
    "\"a\"",
    "'w+'",
    "'wb'",
    "'ab'",
    "unlink(",
    "os.remove",
    "os.rename",
    "rmtree",
    "shutil.",
    "makedirs",
    "mkdir(",
    "symlink(",
    ".truncate(",
    "fs.rm",
    "fs.rename",
    "fs.copy",
];

/// The kind of folder a command writes into by hand, none when it does not.
fn shell(guard: &Guard, command: &str, cwd: &str) -> Option<Kind> {
    let whole = without_bodies(command);
    let mut here = guard.kind_of(cwd);
    let mut words: Vec<String> = Vec::new();
    let mut redirects: Vec<String> = Vec::new();
    let mut after_redirect = false;
    let mut segments: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for tok in tokens(&whole) {
        match tok {
            Tok::Word(w) if after_redirect => {
                redirects.push(w);
                after_redirect = false;
            }
            Tok::Word(w) => words.push(w),
            Tok::Redirect => after_redirect = true,
            Tok::End => {
                after_redirect = false;
                segments.push((std::mem::take(&mut words), std::mem::take(&mut redirects)));
            }
        }
    }
    segments.push((words, redirects));
    // A variable stands for what the same command put in it: one it never assigns is unknown, and
    // an unknown name is no write into the folders.
    let assigned: std::collections::HashMap<&str, Kind> = segments
        .iter()
        .flat_map(|(words, _)| words)
        .filter_map(|w| {
            let (name, value) = w.split_once('=')?;
            Some((name, guard.names(value)?))
        })
        .collect();
    let names = |arg: &str, here: Option<Kind>| {
        guard
            .names(arg)
            .or_else(|| variables(arg).find_map(|v| assigned.get(v).copied()))
            .or_else(|| {
                let local = !(arg.starts_with('/')
                    || arg.starts_with('~')
                    || arg.starts_with('$')
                    || arg.starts_with('-'));
                here.filter(|_| local && !arg.is_empty())
            })
    };
    for (words, redirects) in &segments {
        let mut args = words.iter().map(String::as_str).peekable();
        while args
            .next_if(|w| {
                w.contains('=')
                    && !w.starts_with('=')
                    && !w.starts_with('-')
                    && w.split('=')
                        .next()
                        .is_some_and(|k| k.chars().all(|c| c.is_alphanumeric() || c == '_'))
            })
            .is_some()
        {}
        let Some(mut cmd) = args.next() else { continue };
        while WRAPPERS.contains(&base(cmd)) {
            let Some(next) = args.find(|a| !a.starts_with('-') && !a.contains('=')) else {
                break;
            };
            cmd = next;
        }
        let cmd = base(cmd);
        if cmd == "brain" {
            continue;
        }
        let rest: Vec<&str> = args.collect();
        if cmd == "cd" {
            here = rest.first().and_then(|d| guard.kind_of(d)).or(here);
            continue;
        }
        let plain: Vec<&str> = rest
            .iter()
            .copied()
            .filter(|a| !a.starts_with('-'))
            .collect();
        let hit = redirects
            .iter()
            .find_map(|t| names(t, here))
            .or_else(|| match cmd {
                c if REMOVES.contains(&c) => plain.iter().find_map(|a| names(a, here)),
                c if COPIES.contains(&c) => plain.last().and_then(|a| names(a, here)),
                "tee" => plain.iter().find_map(|a| names(a, here)),
                "sed" | "perl" | "ruby"
                    if rest.iter().any(|a| {
                        a.starts_with("-i") || a.starts_with("-pi") || *a == "--in-place"
                    }) =>
                {
                    plain.iter().find_map(|a| names(a, here))
                }
                "dd" => rest
                    .iter()
                    .filter_map(|a| a.strip_prefix("of="))
                    .find_map(|a| names(a, here)),
                "find"
                    if rest
                        .iter()
                        .any(|a| matches!(*a, "-delete" | "-exec" | "-execdir")) =>
                {
                    plain.iter().find_map(|a| names(a, here))
                }
                c if SHELLS.contains(&c) => {
                    let at = rest.iter().position(|a| *a == "-c")?;
                    shell(guard, rest.get(at + 1)?, cwd)
                }
                c if INTERPRETERS.contains(&c) => {
                    // The folder may be named before the interpreter (`F=<path>; python3 ...`);
                    // only what the script says counts as writing.
                    let script = command.find(c).map_or(command, |at| &command[at..]);
                    guard
                        .names(command)
                        .filter(|_| WRITES.iter().any(|w| script.contains(w)))
                }
                _ => None,
            });
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// The names of the variables `text` reads: `$NAME` and `${NAME}`.
fn variables(text: &str) -> impl Iterator<Item = &str> {
    text.split('$').skip(1).map(|rest| {
        let rest = rest.strip_prefix('{').unwrap_or(rest);
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        &rest[..end]
    })
}

fn base(word: &str) -> &str {
    word.rsplit('/')
        .next()
        .unwrap_or(word)
        .trim_end_matches(".exe")
}

/// `path` as the file system names it: the nearest folder that exists, with what is below it as
/// it was, so a folder reached through a link is the folder it is.
pub fn resolved(path: &str) -> String {
    let mut rest = Vec::new();
    let mut at = Path::new(path);
    while let Some(parent) = at.parent() {
        if let Ok(real) = at.canonicalize() {
            return rest
                .iter()
                .rev()
                .fold(real, |p, part| p.join(part))
                .to_string_lossy()
                .into_owned();
        }
        rest.extend(at.file_name());
        at = parent;
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEM: &str = "/home/pat/.claude/projects/-home-pat-shop/memory";
    const VAULT: &str = "/home/pat/notes";

    fn guard() -> Guard {
        Guard::new(
            Path::new("/home/pat"),
            Some(Path::new(VAULT)),
            &[Path::new("/home/pat/extra")],
            &[Path::new("/home/pat/notes/scratch")],
        )
    }

    fn call(tool: &str, input: Value) -> String {
        json!({"tool_name": tool, "tool_input": input, "cwd": "/home/pat/shop"}).to_string()
    }

    fn bash(command: &str) -> Decision {
        decide(
            &guard(),
            &call("Bash", json!({ "command": command })),
            |_| false,
            str::to_owned,
        )
    }

    fn write(path: &str, exists: bool) -> Decision {
        decide(
            &guard(),
            &call("Write", json!({ "file_path": path })),
            |_| exists,
            str::to_owned,
        )
    }

    #[test]
    fn a_new_file_in_a_memory_folder_or_the_vault_is_refused() {
        assert_eq!(
            write(&format!("{MEM}/x.md"), false),
            Decision::Deny(Kind::Memory)
        );
        assert_eq!(
            write(&format!("{VAULT}/a/x.md"), false),
            Decision::Deny(Kind::Vault)
        );
        assert_eq!(
            write("/home/pat/extra/x.md", false),
            Decision::Deny(Kind::Vault)
        );
    }

    #[test]
    fn a_write_over_a_file_and_an_edit_pass_and_are_counted() {
        assert_eq!(
            write(&format!("{MEM}/x.md"), true),
            Decision::Counted(Kind::Memory)
        );
        let edit = call("Edit", json!({ "file_path": format!("{VAULT}/x.md") }));
        assert_eq!(
            decide(&guard(), &edit, |_| true, str::to_owned),
            Decision::Counted(Kind::Vault)
        );
    }

    #[test]
    fn a_write_elsewhere_or_in_an_open_path_passes() {
        assert_eq!(write("/home/pat/shop/x.md", false), Decision::Pass);
        assert_eq!(write("/home/pat/notes-old/x.md", false), Decision::Pass);
        assert_eq!(write("/home/pat/notes/scratch/x.md", false), Decision::Pass);
        assert_eq!(
            write("/home/pat/.claude/projects/p/other/x.md", false),
            Decision::Pass
        );
    }

    #[test]
    fn a_payload_it_cannot_read_passes() {
        let g = guard();
        assert_eq!(
            decide(&g, "not json", |_| false, str::to_owned),
            Decision::Pass
        );
        assert_eq!(
            decide(
                &g,
                &call("Glob", json!({ "pattern": MEM })),
                |_| false,
                str::to_owned
            ),
            Decision::Pass
        );
        assert_eq!(
            decide(&g, &call("Write", json!({})), |_| false, str::to_owned),
            Decision::Pass
        );
    }

    #[test]
    fn a_shell_write_into_the_folders_is_refused_in_every_form() {
        for command in [
            format!("echo x > {MEM}/MEMORY.md"),
            format!("echo x >> {MEM}/_index_a.md"),
            format!("cat > {MEM}/x.md <<'EOF'\nhello\nEOF"),
            "echo x > ~/.claude/projects/p/memory/x.md".to_string(),
            "echo x > $HOME/notes/x.md".to_string(),
            format!("printf x | tee {MEM}/x.md"),
            format!("sed -i 's/a/b/' {MEM}/x.md"),
            format!("rm {MEM}/x.md"),
            format!("mv {MEM}/x.md /tmp/x.md"),
            format!("cp /tmp/x.md {MEM}/x.md"),
            format!("cd {MEM} && rm x.md"),
            format!("M={MEM}; echo x > $M/x.md"),
            format!("bash -c 'echo x > {MEM}/x.md'"),
            format!("python3 - <<'EOF'\nopen('{MEM}/x.md','w').write('x')\nEOF"),
            format!("find {MEM} -name '*.md' -delete"),
            format!("dd if=/tmp/x of={MEM}/x.md"),
        ] {
            assert!(matches!(bash(&command), Decision::Deny(_)), "{command}");
        }
    }

    #[test]
    fn a_variable_the_command_never_pointed_at_the_folders_is_no_write_there() {
        for command in [
            format!("cat {VAULT}/x.md; echo x > $JOB/out.txt"),
            format!("ls {MEM} && tee $OTHER/x.md"),
        ] {
            assert_eq!(bash(&command), Decision::Pass, "{command}");
        }
        assert!(matches!(
            bash(&format!("D={VAULT}/a; echo x > ${{D}}/x.md")),
            Decision::Deny(Kind::Vault)
        ));
    }

    #[test]
    fn a_script_run_on_a_path_named_before_it_is_a_write_when_it_writes() {
        let write = format!(
            "F={VAULT}/a.md; python3 - \"$F\" <<'EOF'\nopen(__import__('sys').argv[1],'w').write('x')\nEOF"
        );
        assert!(matches!(bash(&write), Decision::Deny(Kind::Vault)));
        let read = format!("F={VAULT}/a.md; python3 -c \"print(open('$F').read())\"");
        assert_eq!(bash(&read), Decision::Pass);
    }

    #[test]
    fn a_read_and_a_brain_command_pass() {
        for command in [
            format!("cat {MEM}/x.md"),
            format!("grep -rn word {MEM} 2>/dev/null"),
            format!("ls {MEM} | head -5"),
            format!("cat {MEM}/x.md > /tmp/copy.md"),
            format!("cp {MEM}/x.md /tmp/x.md"),
            format!("echo \"a > b\" && cat {VAULT}/x.md"),
            format!(
                "printf 'words' | brain memory add --type user --name pat --title T --description D --folder {MEM}"
            ),
            format!("brain add --text x && cat {VAULT}/x.md"),
            format!("cat <<'EOF' | brain memory add --folder {MEM}\nrm {MEM}/x.md\nEOF"),
            format!("python3 -c \"print(open('{MEM}/x.md').read())\""),
        ] {
            assert_eq!(bash(&command), Decision::Pass, "{command}");
        }
    }

    #[test]
    fn the_refusal_names_the_command_to_use() {
        let memory: Value = serde_json::from_str(&deny_json(Kind::Memory)).unwrap();
        let out = &memory["hookSpecificOutput"];
        assert_eq!(out["permissionDecision"], "deny");
        assert!(
            out["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("brain memory add")
        );
    }
}
