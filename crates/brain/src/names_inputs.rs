//! What `--paths` and `--batch` read from stdin: many inputs, each a label and a content. One
//! that cannot be read fails them all, so no input is passed over. No message holds a path.

use brain_names::MOST_BYTES;
use brain_platform::input;

pub struct Input {
    pub label: Vec<u8>,
    pub content: Vec<u8>,
}

const UNREADABLE: &str = "a path cannot be read as a regular file";
const CUT: &str = "a batch record is cut off or its first line is not two lengths";

/// The files of NUL separated paths, each labelled with its path as given.
/// Each is read as it is asked for, so one file at a time is held.
pub fn from_paths(stdin: &[u8]) -> impl Iterator<Item = Result<Input, &'static str>> {
    let paths = stdin.strip_suffix(b"\0").unwrap_or(stdin);
    (!stdin.is_empty())
        .then(|| paths.split(|&byte| byte == 0))
        .into_iter()
        .flatten()
        .map(|label| {
            // An empty path cannot be read, so two NULs together are an error here.
            // One byte past the most that is judged, so a longer file is refused as too long.
            let content = input::path(label)
                .and_then(|path| input::read_regular_at_most(&path, MOST_BYTES as u64 + 1).ok())
                .ok_or(UNREADABLE)?;
            Ok(Input {
                label: label.to_vec(),
                content,
            })
        })
}

/// Records of `<label bytes> <content bytes>\n`, the label and the content.
pub fn from_batch(mut stdin: &[u8]) -> Result<Vec<Input>, &'static str> {
    let mut inputs = Vec::new();
    while !stdin.is_empty() {
        let end = stdin.iter().position(|&byte| byte == b'\n').ok_or(CUT)?;
        let header = std::str::from_utf8(&stdin[..end]).map_err(|_| CUT)?;
        let (label, content) = header.split_once(' ').ok_or(CUT)?;
        let rest = &stdin[end + 1..];
        let (label, rest) = rest.split_at_checked(length(label)?).ok_or(CUT)?;
        let (content, rest) = rest.split_at_checked(length(content)?).ok_or(CUT)?;
        inputs.push(Input {
            label: label.to_vec(),
            content: content.to_vec(),
        });
        stdin = rest;
    }
    Ok(inputs)
}

/// Digits alone: `parse` would also take a sign.
fn length(text: &str) -> Result<usize, &'static str> {
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CUT);
    }
    text.parse().map_err(|_| CUT)
}
