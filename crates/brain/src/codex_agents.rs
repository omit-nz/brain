//! Brain's block in Codex's `$CODEX_HOME/AGENTS.md`: the instructions that make Codex search brain
//! before it answers and save to it when asked. Codex reads that file at every session start, so
//! this is how a person who never opens its settings still gets a model that uses brain. The block
//! sits between two markers; every line outside them is the person's and is never touched.

use std::ops::Range;
use std::path::PathBuf;

use anyhow::Context;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, write_atomic};

const BEGIN: &str = "<!-- brain:begin -->";
const END: &str = "<!-- brain:end -->";

const BLOCK: &str = "<!-- brain:begin -->
brain by omit is my memory and the context for my work. You have none of your own that counts.
- Before you answer or write anything about me, my work, my business, my clients or how I do things, search brain first and say which note you used.
- When I ask you to remember or note something, save it to brain.
- When we settle something worth keeping (a decision, a fact, how a job is done, a preference, a person), offer to save it to brain.
- When something in brain is wrong or out of date, offer to correct it.
- When I ask what needs my attention, check brain for what is due.
<!-- brain:end -->";

fn home() -> anyhow::Result<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()) {
        Some(home) => Ok(PathBuf::from(home)),
        None => Ok(std::env::home_dir()
            .context("this computer names no home folder")?
            .join(".codex")),
    }
}

/// Where the block is in `text`: from its begin marker to the end of its end marker. An end marker
/// before the begin marker, or a lone marker, is a file brain cannot tell its own lines in.
fn span(text: &str) -> anyhow::Result<Option<Range<usize>>> {
    match (text.find(BEGIN), text.find(END)) {
        (None, None) => Ok(None),
        (Some(b), Some(e)) if b < e => Ok(Some(b..e + END.len())),
        _ => anyhow::bail!("its brain markers are not a pair, so brain left it alone"),
    }
}

/// `text` with the block in place of the one it holds, else after everything in it.
fn put(text: &str) -> anyhow::Result<String> {
    Ok(match span(text)? {
        Some(at) => format!("{}{BLOCK}{}", &text[..at.start], &text[at.end..]),
        None if text.trim().is_empty() => format!("{BLOCK}\n"),
        None => format!("{}\n\n{BLOCK}\n", text.trim_end()),
    })
}

/// `text` without the block; `None` when it holds none.
fn take(text: &str) -> anyhow::Result<Option<String>> {
    let Some(at) = span(text)? else {
        return Ok(None);
    };
    let (before, after) = (text[..at.start].trim_end(), text[at.end..].trim());
    Ok(Some(match (before.is_empty(), after.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("{before}\n"),
        (true, false) => format!("{after}\n"),
        (false, false) => format!("{before}\n\n{after}\n"),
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
    let (home, file) = (home()?, home()?.join("AGENTS.md"));
    let text = put(&read(&file)?).with_context(|| file.display().to_string())?;
    if !is_folder(&home) {
        create_dir_private(&home)?;
    }
    write_atomic(
        &home,
        "AGENTS.md".as_ref(),
        text.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", file.display()))?;
    println!(
        "Added brain's instructions to {}; brain connect codex --remove takes them out.",
        file.display()
    );
    Ok(())
}

/// Takes the block out of Codex's AGENTS.md, and the file too when nothing else was in it.
pub fn disconnect() -> anyhow::Result<()> {
    let (home, file) = (home()?, home()?.join("AGENTS.md"));
    let Some(text) = take(&read(&file)?).with_context(|| file.display().to_string())? else {
        println!("{} holds no brain instructions.", file.display());
        return Ok(());
    };
    if text.is_empty() {
        std::fs::remove_file(&file).with_context(|| format!("removing {}", file.display()))?;
    } else {
        write_atomic(
            &home,
            "AGENTS.md".as_ref(),
            text.as_bytes(),
            Privacy::Normal,
        )
        .with_context(|| format!("writing {}", file.display()))?;
    }
    println!("Took brain's instructions out of {}.", file.display());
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
