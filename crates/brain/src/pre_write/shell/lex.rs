//! A command line cut into its commands: quotes taken off, here-documents kept with the command
//! that reads them, and a command inside another (`(..)`, `$(..)`, backticks) as one of its own.

use std::mem;

#[derive(Debug, Default)]
pub struct Command {
    pub words: Vec<String>,
    /// The files its output goes to.
    pub redirects: Vec<String>,
    /// The words of its here-documents and here-strings.
    pub bodies: Vec<String>,
    /// The command whose output it reads through `|`.
    piped: Option<usize>,
}

pub enum Item {
    /// A shell of its own starts: what it changes is gone at its `Close`.
    Open,
    Close,
    Command(Command),
}

enum Mark {
    Open,
    Close,
    Command(usize),
}

/// What the next word is.
#[derive(Clone, Copy)]
enum Next {
    Word,
    /// A file written.
    File,
    /// After `>&`: a stream's number, or a file written.
    Stream,
    /// A file read, which is no argument.
    Input,
    HereString,
    /// The word that ends a here-document; `true` for `<<-`.
    Delimiter(bool),
}

struct Lexer<'a> {
    text: &'a str,
    at: usize,
    commands: Vec<Command>,
    marks: Vec<Mark>,
    /// Here-documents whose bodies start at the next line: delimiter, `<<-`, and whose they are.
    waiting: Vec<(String, bool, usize)>,
    depth: usize,
}

/// The command a level of the shell is in the middle of.
struct Open {
    id: usize,
    word: Option<String>,
    next: Next,
}

/// Commands nested deeper than this are read as words.
const DEPTH: usize = 32;

pub fn items(text: &str) -> Vec<Item> {
    let mut lexer = Lexer {
        text,
        at: 0,
        commands: Vec::new(),
        marks: Vec::new(),
        waiting: Vec::new(),
        depth: 0,
    };
    lexer.list(None);
    let piped: Vec<Vec<String>> = lexer
        .commands
        .iter()
        .map(|c| {
            let from = c.piped.map(|i| lexer.commands[i].bodies.clone());
            from.unwrap_or_default()
        })
        .collect();
    for (command, more) in lexer.commands.iter_mut().zip(piped) {
        command.bodies.extend(more);
    }
    let commands = &mut lexer.commands;
    lexer
        .marks
        .into_iter()
        .map(|mark| match mark {
            Mark::Open => Item::Open,
            Mark::Close => Item::Close,
            Mark::Command(id) => Item::Command(mem::take(&mut commands[id])),
        })
        .collect()
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.bump();
        }
        found
    }

    fn start(&mut self, piped: Option<usize>) -> Open {
        self.commands.push(Command {
            piped,
            ..Command::default()
        });
        Open {
            id: self.commands.len() - 1,
            word: None,
            next: Next::Word,
        }
    }

    fn flush(&mut self, open: &mut Open) {
        let Some(word) = open.word.take() else { return };
        let command = &mut self.commands[open.id];
        match mem::replace(&mut open.next, Next::Word) {
            Next::Word => command.words.push(word),
            Next::File => command.redirects.push(word),
            Next::Stream => {
                if !word.chars().all(|c| c.is_ascii_digit() || c == '-') {
                    command.redirects.push(word);
                }
            }
            Next::Input => {}
            Next::HereString => command.bodies.push(word),
            Next::Delimiter(dash) => self.waiting.push((word, dash, open.id)),
        }
    }

    fn end(&mut self, open: &mut Open, pipe: bool) {
        self.flush(open);
        self.marks.push(Mark::Command(open.id));
        *open = self.start(pipe.then_some(open.id));
    }

    /// The commands up to `close`, or to the end of the text.
    fn list(&mut self, close: Option<char>) {
        let mut open = self.start(None);
        while let Some(c) = self.bump() {
            if Some(c) == close {
                break;
            }
            match c {
                ' ' | '\t' => self.flush(&mut open),
                '\n' => {
                    self.end(&mut open, false);
                    self.bodies();
                }
                '#' if open.word.is_none() => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.bump();
                    }
                }
                '\'' => {
                    let word = open.word.get_or_insert_default();
                    while let Some(c) = self.bump().filter(|c| *c != '\'') {
                        word.push(c);
                    }
                }
                '"' => self.double(&mut open),
                '\\' => match self.bump() {
                    Some('\n') | None => {}
                    Some(c) => open.word.get_or_insert_default().push(c),
                },
                '$' if self.peek() == Some('(') => self.dollar(&mut open),
                '$' if self.eat('\'') => self.ansi(&mut open),
                '`' => self.substitution(&mut open, self.at - 1, '`'),
                ';' => self.end(&mut open, false),
                '&' if self.eat('>') => {
                    self.eat('>');
                    self.flush(&mut open);
                    open.next = Next::File;
                }
                '&' => {
                    self.eat('&');
                    self.end(&mut open, false);
                }
                '|' => {
                    let or = self.eat('|');
                    if !or {
                        self.eat('&');
                    }
                    self.end(&mut open, !or);
                }
                '>' | '<' => self.redirect(&mut open, c),
                '(' => {
                    if let Some(end) = self.arithmetic(self.at - 1) {
                        self.at = end;
                    } else {
                        self.end(&mut open, false);
                        self.nested(')');
                    }
                }
                ')' => self.end(&mut open, false),
                c => open.word.get_or_insert_default().push(c),
            }
        }
        self.flush(&mut open);
        self.marks.push(Mark::Command(open.id));
    }

    fn nested(&mut self, close: char) {
        if self.depth == DEPTH {
            return;
        }
        self.depth += 1;
        self.marks.push(Mark::Open);
        self.list(Some(close));
        self.marks.push(Mark::Close);
        self.depth -= 1;
    }

    /// A command whose output stands in a word. A word that starts with it keeps its text, so
    /// the folder it names can be seen; later in a word it stands as `$()`, a part not known.
    fn substitution(&mut self, open: &mut Open, from: usize, close: char) {
        self.nested(close);
        match &mut open.word {
            Some(word) if !word.is_empty() => word.push_str("$()"),
            word => *word = Some(self.text[from..self.at].to_string()),
        }
    }

    /// At the `(` after a `$`: arithmetic, or a command.
    fn dollar(&mut self, open: &mut Open) {
        let from = self.at - 1;
        if let Some(end) = self.arithmetic(self.at) {
            self.at = end;
            let word = open.word.get_or_insert_default();
            word.push_str(&self.text[from..end]);
        } else {
            self.bump();
            self.substitution(open, from, ')');
        }
    }

    /// Where the `((..))` that starts at `from` ends.
    fn arithmetic(&self, from: usize) -> Option<usize> {
        let rest = &self.text[from..];
        if !rest.starts_with("((") {
            return None;
        }
        let mut depth = 0;
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 1 {
                        return rest[i + 1..].starts_with(')').then_some(from + i + 2);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn double(&mut self, open: &mut Open) {
        open.word.get_or_insert_default();
        while let Some(c) = self.bump() {
            match c {
                '"' => break,
                '\\' => {
                    let word = open.word.get_or_insert_default();
                    match self.bump() {
                        Some('\n') => {}
                        Some(c @ ('$' | '`' | '"' | '\\')) => word.push(c),
                        Some(c) => word.extend(['\\', c]),
                        None => word.push('\\'),
                    }
                }
                '$' if self.peek() == Some('(') => self.dollar(open),
                '`' => self.substitution(open, self.at - 1, '`'),
                c => open.word.get_or_insert_default().push(c),
            }
        }
    }

    /// After `$'`: a quote that a backslash escapes in, so `\'` does not end it.
    fn ansi(&mut self, open: &mut Open) {
        let word = open.word.get_or_insert_default();
        while let Some(c) = self.text[self.at..].chars().next() {
            self.at += c.len_utf8();
            match c {
                '\'' => break,
                '\\' => {
                    let Some(c) = self.text[self.at..].chars().next() else {
                        break;
                    };
                    self.at += c.len_utf8();
                    word.push(match c {
                        'n' => '\n',
                        't' => '\t',
                        c => c,
                    });
                }
                c => word.push(c),
            }
        }
    }

    fn redirect(&mut self, open: &mut Open, c: char) {
        // `2>`: the digits before it name a stream, not a word.
        let digits = |w: &String| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit());
        if open.word.as_ref().is_some_and(digits) {
            open.word = None;
        }
        self.flush(open);
        if self.eat('(') {
            return self.nested(')');
        }
        open.next = if c == '>' {
            if self.eat('&') {
                Next::Stream
            } else {
                let _ = self.eat('>') || self.eat('|');
                Next::File
            }
        } else if self.eat('<') {
            if self.eat('<') {
                Next::HereString
            } else {
                Next::Delimiter(self.eat('-'))
            }
        } else {
            self.eat('&');
            Next::Input
        };
    }

    /// Reads the bodies of the here-documents the line just ended declared.
    fn bodies(&mut self) {
        for (delimiter, dash, id) in mem::take(&mut self.waiting) {
            let mut body = String::new();
            while self.at < self.text.len() {
                let rest = &self.text[self.at..];
                let line = &rest[..rest.find('\n').map_or(rest.len(), |i| i + 1)];
                self.at += line.len();
                let bare = line.trim_end_matches('\n');
                let bare = if dash {
                    bare.trim_start_matches('\t')
                } else {
                    bare
                };
                if bare == delimiter {
                    break;
                }
                body.push_str(line);
            }
            self.commands[id].bodies.push(body);
        }
    }
}
