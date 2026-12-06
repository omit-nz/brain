//! A note's text apart from its code: what a heading or a marker is looked for in.

/// The lines of `body` outside its fenced code blocks. A fence opens on three or more backticks or
/// tildes, after a list marker or not, and closes on at least as many of the same.
pub fn prose(body: &str) -> impl Iterator<Item = &str> {
    prose_lines(body).map(|(_, line)| line)
}

/// `prose`, each line with where it sits in `body`, the first at 0.
pub fn prose_lines(body: &str) -> impl Iterator<Item = (usize, &str)> {
    // The open block's marks, the column they sit at, and whether a list item holds them.
    let mut block: Option<(&str, usize, bool)> = None;
    body.lines().enumerate().filter(move |(_, line)| {
        let text = line.trim_start();
        let indent = column_of(line, text);
        if let Some((marks, column, item)) = block {
            // In a list item, or four or more columns in, the block is over where a line falls
            // back left of its marks.
            if (column < 4 && !item) || indent >= column || text.is_empty() {
                let text = text.trim_end();
                let closes = text.starts_with(marks)
                    && text.trim_start_matches(&marks[..1]).is_empty()
                    && indent <= column + 3;
                if closes {
                    block = None;
                }
                return false;
            }
        }
        block = opens(line);
        block.is_none()
    })
}

/// The marks `line` opens a code block with, and their column.
fn opens(line: &str) -> Option<(&str, usize, bool)> {
    let mut text = line.trim_start();
    let number = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let item = match number.len() < text.len() {
        true => number.strip_prefix(['.', ')']),
        false => text.strip_prefix(['-', '*', '+']),
    };
    let item = item.filter(|rest| rest.starts_with([' ', '\t']));
    if let Some(rest) = item {
        text = rest.trim_start();
    }
    let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = text.trim_start_matches(mark);
    let marks = &text[..text.len() - after.len()];
    // Three backticks with another later on the line are code inside a sentence.
    (marks.len() >= 3 && !(mark == '`' && after.contains('`'))).then_some((
        marks,
        column_of(line, text),
        item.is_some(),
    ))
}

/// The column `text`, the end of `line`, starts at: a tab runs to the next fourth one.
fn column_of(line: &str, text: &str) -> usize {
    line[..line.len() - text.len()]
        .chars()
        .fold(0, |column, c| match c {
            '\t' => (column / 4 + 1) * 4,
            _ => column + 1,
        })
}
