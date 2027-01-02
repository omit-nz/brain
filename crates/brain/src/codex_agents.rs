//! Brain's block in Codex's `$CODEX_HOME/AGENTS.md`: the instructions that make Codex search brain
//! before it answers and save to it when asked. Codex reads that file at every session start, so
//! this is how a person who never opens its settings still gets a model that uses brain. The block
//! sits between two markers; every line outside them is the person's and is never touched.

use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain::out;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, is_link, write_atomic};

pub(crate) const BEGIN: &str = "<!-- brain:begin -->";
pub(crate) const END: &str = "<!-- brain:end -->";

const BLOCK: &str = "<!-- brain:begin -->
brain by omit is my memory and the context for my work. You have none of your own that counts.
- Before you answer or write anything about me, my work, my business, my clients or how I do things, search brain first and say which note you used.
- When I ask you to remember or note something, save it to brain.
- When we settle something worth keeping (a decision, a fact, how a job is done, a preference, a person), offer to save it to brain.
- When something in brain is wrong or out of date, offer to correct it.
- When I ask what needs my attention, check brain for what is due.
<!-- brain:end -->";

/// Codex's folder: `CODEX_HOME`, else `~/.codex`.
pub(crate) fn home() -> anyhow::Result<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()) {
        Some(home) => Ok(PathBuf::from(home)),
        None => Ok(std::env::home_dir()
            .context("this computer names no home folder")?
            .join(".codex")),
    }
}

/// The folder and file to write, and whether AGENTS.md is a link, as a person's dotfiles may
/// make it: a link is followed to the file it names and that file is written in place.
fn located(home: &Path) -> anyhow::Result<(PathBuf, PathBuf, bool)> {
    let file = home.join("AGENTS.md");
    let linked = is_link(&file);
    let file = if linked {
        std::fs::canonicalize(&file).with_context(|| format!("following {}", file.display()))?
    } else {
        file
    };
    let home = file
        .parent()
        .context("AGENTS.md has no folder")?
        .to_path_buf();
    Ok((home, file, linked))
}

/// Where the block is in `text`: from its begin marker line to the end of its end marker line. A
/// marker counts only as a whole line, so the person's own prose naming one is just prose. One
/// begin and one end, in that order, or it is a file brain cannot tell its own lines in.
fn span(text: &str) -> anyhow::Result<Option<Range<usize>>> {
    let (mut begins, mut ends, mut at) = (vec![], vec![], 0);
    for line in text.split_inclusive('\n') {
        match line.trim() {
            BEGIN => begins.push(at),
            END => ends.push(at + line.trim_end().len()),
            _ => {}
        }
        at += line.len();
    }
    match (&begins[..], &ends[..]) {
        ([], []) => Ok(None),
        ([b], [e]) if b < e => Ok(Some(*b..*e)),
        _ => anyhow::bail!("its brain markers are not one pair, so brain left it alone"),
    }
}

/// `text` with the block in place of the one it holds, else after everything in it.
fn put(text: &str) -> anyhow::Result<String> {
    Ok(match span(text)? {
        Some(at) => format!("{}{BLOCK}{}", &text[..at.start], &text[at.end..]),
        None if text.trim().is_empty() => format!("{BLOCK}\n"),
        None => format!("{}\n\n{BLOCK}\n", text.trim_end_matches(['\n', '\r'])),
    })
}

/// `text` without the block; `None` when it holds none. Only the blank lines around it go.
fn take(text: &str) -> anyhow::Result<Option<String>> {
    let Some(at) = span(text)? else {
        return Ok(None);
    };
    let nl = ['\n', '\r'];
    let (before, after) = (
        text[..at.start].trim_end_matches(nl),
        text[at.end..].trim_start_matches(nl),
    );
    let (before_blank, after_blank) = (before.trim().is_empty(), after.trim().is_empty());
    Ok(Some(match (before_blank, after_blank) {
        (true, true) => String::new(),
        (false, true) => format!("{before}\n"),
        (true, false) => after.to_string(),
        (false, false) => format!("{before}\n\n{after}"),
    }))
}

fn read(file: &std::path::Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
    }
}

/// Writes the block into Codex's AGENTS.md, and says so.
pub fn connect() -> anyhow::Result<()> {
    let (home, file, _) = located(&home()?)?;
    let text = put(&read(&file)?).with_context(|| file.display().to_string())?;
    if !is_folder(&home) {
        create_dir_private(&home)?;
    }
    write_atomic(
        &home,
        file.file_name().unwrap().as_ref(),
        text.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", file.display()))?;
    let shown = out::terminal(&file.display().to_string());
    println!("Added brain's instructions to {shown}; brain connect codex --remove takes them out.");
    Ok(())
}

/// Whether the AGENTS.md in `home` holds brain's block. A file that is not there, or a link to none, holds none.
pub fn connected(home: &Path) -> anyhow::Result<bool> {
    if !home.join("AGENTS.md").try_exists()? {
        return Ok(false);
    }
    let (_, file, _) = located(home)?;
    // Lossy: a file that is not all text can still be seen to hold no marker.
    let text = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
    let found = span(&String::from_utf8_lossy(&text));
    Ok(found.with_context(|| file.display().to_string())?.is_some())
}

/// Takes the block out of the AGENTS.md in `home`, and the file too when nothing else was in it (a linked file is emptied, so the link keeps its target).
pub fn disconnect(home: &Path) -> anyhow::Result<()> {
    let (home, file, linked) = located(home)?;
    let shown = out::terminal(&file.display().to_string());
    let Some(text) = take(&read(&file)?).with_context(|| file.display().to_string())? else {
        println!("{shown} holds no brain instructions.");
        return Ok(());
    };
    if text.is_empty() && !linked {
        brain_platform::fs::remove_any(&file)
            .with_context(|| format!("removing {}", file.display()))?;
    } else {
        write_atomic(
            &home,
            file.file_name().unwrap().as_ref(),
            text.as_bytes(),
            Privacy::Normal,
        )
        .with_context(|| format!("writing {}", file.display()))?;
    }
    println!("Took brain's instructions out of {shown}.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_is_the_block_alone() {
        assert_eq!(put("").unwrap(), format!("{BLOCK}\n"));
    }

    #[test]
    fn the_persons_text_stays_and_the_block_goes_after_it() {
        let out = put("Reply in French.\n").unwrap();
        assert_eq!(out, format!("Reply in French.\n\n{BLOCK}\n"));
    }

    #[test]
    fn a_second_put_changes_nothing() {
        let once = put("Reply in French.\n").unwrap();
        assert_eq!(put(&once).unwrap(), once);
    }

    #[test]
    fn an_old_block_is_replaced_in_place_between_the_persons_lines() {
        let old = format!("above\n\n{BEGIN}\nold words\n{END}\n\nbelow\n");
        let out = put(&old).unwrap();
        assert_eq!(out, format!("above\n\n{BLOCK}\n\nbelow\n"));
    }

    #[test]
    fn take_leaves_exactly_what_the_person_wrote() {
        let mine = "above\n\nbelow\n";
        let with = format!("above\n\n{BLOCK}\n\nbelow\n");
        assert_eq!(take(&with).unwrap().as_deref(), Some(mine));
        let after = put("above\n").unwrap();
        assert_eq!(take(&after).unwrap().as_deref(), Some("above\n"));
    }

    #[test]
    fn take_of_a_file_with_only_the_block_leaves_nothing() {
        assert_eq!(take(&put("").unwrap()).unwrap().as_deref(), Some(""));
    }

    #[test]
    fn take_of_a_file_without_the_block_is_none() {
        assert_eq!(take("just mine\n").unwrap(), None);
    }

    #[test]
    fn prose_naming_a_marker_is_not_a_marker() {
        let mine = format!("Do not edit the `{BEGIN}` line.\nKeep it.\n");
        let out = put(&mine).unwrap();
        assert!(out.starts_with(&mine), "{out}");
        assert_eq!(take(&out).unwrap().as_deref(), Some(mine.as_str()));
    }

    #[test]
    fn two_blocks_are_refused_not_half_handled() {
        let two = format!("{BLOCK}\nmiddle\n{BLOCK}\n");
        assert!(put(&two).is_err());
        assert!(take(&two).is_err());
    }

    #[test]
    fn take_keeps_the_indent_of_the_line_after_the_block() {
        let text = format!("above\n\n{BLOCK}\n\n    indented code\n");
        assert_eq!(
            take(&text).unwrap().as_deref(),
            Some("above\n\n    indented code\n")
        );
    }

    #[test]
    fn markers_that_are_not_a_pair_are_refused() {
        for text in [
            format!("{BEGIN}\nno end"),
            format!("{END}\nno begin"),
            format!("{END}\n{BEGIN}"),
        ] {
            assert!(put(&text).is_err(), "{text}");
            assert!(take(&text).is_err(), "{text}");
        }
    }
}
