//! A note's text apart from its code: what a heading or a marker is looked for in.

/// The lines of `body` outside its fenced code blocks. A fence opens on three or more backticks or
/// tildes, after a list marker or not, and closes on at least as many of the same.
pub fn prose(body: &str) -> impl Iterator<Item = &str> {
    prose_lines(body).map(|(_, line)| line)
}

/// `prose`, each line with where it sits in `body`, the first at 0.
pub fn prose_lines(body: &str) -> impl Iterator<Item = (usize, &str)> {
    // The open block's marks, the column they sit at, and the column of the list item holding them.
    let mut block: Option<(&str, usize, Option<usize>)> = None;
    // The column the content of the list item the line sits in starts at.
    let mut item: Option<usize> = None;
    body.lines().enumerate().filter(move |(_, line)| {
        let text = line.trim_start();
        let indent = column_of(line, text);
        if let Some((marks, column, held)) = block {
            // In a list item, or four or more columns in, the block is over where a line falls
            // back left of the item's content or of its marks.
            if held.map_or(column < 4 || indent >= column, |held| indent >= held) || text.is_empty()
            {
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
        let marker = marker(line);
        if !text.is_empty() {
            item = marker
                .map(|(column, _)| column)
                .or(item.filter(|held| indent >= *held));
        }
        block = opens(marker.map_or(text, |(_, rest)| rest), line)
            .map(|(marks, column)| (marks, column, item));
        block.is_none()
    })
}

/// The column a list item's content starts at, and that content, where `line` begins an item.
fn marker(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start();
    let number = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = match number.len() < text.len() {
        true => number.strip_prefix(['.', ')']),
        false => text.strip_prefix(['-', '*', '+']),
    };
    let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))?;
    let content = rest.trim_start();
    // An item with nothing after its marker holds what follows from one column past it.
    let column = match content.is_empty() {
        true => column_of(line, text) + (text.len() - rest.len()) + 1,
        false => column_of(line, content),
    };
    Some((column, content))
}

/// The marks `text`, the end of `line`, opens a code block with, and their column.
fn opens<'a>(text: &'a str, line: &str) -> Option<(&'a str, usize)> {
    let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = text.trim_start_matches(mark);
    let marks = &text[..text.len() - after.len()];
    // Three backticks with another later on the line are code inside a sentence.
    (marks.len() >= 3 && !(mark == '`' && after.contains('`')))
        .then(|| (marks, column_of(line, text)))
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
