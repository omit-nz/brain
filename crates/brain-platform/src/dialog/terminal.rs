//! The question at a terminal, for a system with no window: the person runs a command and answers
//! there.

use std::io::{self, BufRead, IsTerminal, Write};

use zeroize::Zeroizing;

use super::{Ask, unsupported};

/// The same question at a terminal: refuses to run unless standard input and output are one. A
/// yes or no question takes the word `yes`, words to copy down take Enter when copied, and a line
/// to type is returned as typed. `None` is a no, an empty line or a closed input.
pub fn terminal_prompt(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    let (input, output) = (io::stdin(), io::stdout());
    if !input.is_terminal() || !output.is_terminal() {
        return Err(unsupported(
            "this question is answered at a terminal; run the command in one yourself",
        ));
    }
    converse(ask, &mut input.lock(), &mut output.lock())
}

/// Words from elsewhere, such as a teammate's folder name, without what would drive a terminal.
fn printable(words: &str) -> String {
    words
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn converse(
    ask: &Ask<'_>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<Option<Zeroizing<String>>> {
    let [title, text, label] = ask.words().map(printable);
    writeln!(output, "{title}\n\n{text}\n")?;
    match ask {
        Ask::Confirm { .. } => write!(output, "Type yes for \"{label}\", anything else is no: ")?,
        Ask::Show { .. } => write!(output, "Press Enter for \"{label}\": ")?,
        Ask::Type { .. } => write!(output, "Type it, then press Enter: ")?,
    }
    output.flush()?;
    // Sized before the read, so a code is not left behind in a buffer that grew.
    let mut line = Zeroizing::new(String::with_capacity(4096));
    if input.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let said = line.trim();
    let answered = match ask {
        Ask::Confirm { .. } => said.eq_ignore_ascii_case("yes"),
        Ask::Show { .. } => true,
        Ask::Type { .. } => !said.is_empty(),
    };
    Ok(answered.then(|| Zeroizing::new(said.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(ask: &Ask<'_>, typed: &str) -> (Option<String>, String) {
        let mut shown = Vec::new();
        let got = converse(ask, &mut typed.as_bytes(), &mut shown).unwrap();
        (
            got.map(|s| s.to_string()),
            String::from_utf8(shown).unwrap(),
        )
    }

    const CONFIRM: Ask<'static> = Ask::Confirm {
        title: "Share a folder",
        text: "Share work\u{1b}[2J?",
        yes: "Share",
    };
    const SHOW: Ask<'static> = Ask::Show {
        title: "Your kit",
        text: "WORDS TO COPY",
        done: "Done",
    };
    const TYPE: Ask<'static> = Ask::Type {
        title: "Your code",
        text: "from the other computer",
        ok: "Continue",
    };

    #[test]
    fn only_the_word_yes_is_a_yes_at_a_terminal() {
        assert_eq!(said(&CONFIRM, "Yes\n").0.as_deref(), Some("Yes"));
        for no in ["y\n", "\n", "Share\n", ""] {
            assert_eq!(said(&CONFIRM, no).0, None, "{no:?}");
        }
    }

    #[test]
    fn a_typed_line_comes_back_without_its_ends() {
        assert_eq!(said(&TYPE, "  abc def \n").0.as_deref(), Some("abc def"));
        assert_eq!(said(&TYPE, "\n").0, None);
        assert_eq!(said(&SHOW, "\n").0.as_deref(), Some(""));
        assert_eq!(said(&SHOW, "").0, None);
    }

    #[test]
    fn words_cannot_drive_the_terminal() {
        let shown = said(&CONFIRM, "no\n").1;
        assert!(shown.contains("Share work[2J?"), "{shown:?}");
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
    }
}
