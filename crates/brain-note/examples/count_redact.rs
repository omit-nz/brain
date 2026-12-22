//! Counts what `redact` finds in texts read from stdin, one JSON string a line. It prints a count
//! for each kind and never any of the text.

use std::collections::BTreeMap;
use std::io::{BufRead, stdin};

fn main() -> Result<(), String> {
    let (mut read, mut hit) = (0u64, 0u64);
    let mut kinds: BTreeMap<&str, u64> = BTreeMap::new();
    for line in stdin().lock().lines() {
        let line = line.map_err(|e| e.kind().to_string())?;
        // The parser's own message can quote the line.
        let text: String = serde_json::from_str(&line)
            .map_err(|_| format!("line {} is not a JSON string", read + 1))?;
        read += 1;
        if let Some(found) = brain_note::redact(&text) {
            hit += 1;
            for kind in found.kinds {
                *kinds.entry(kind.name()).or_default() += 1;
            }
        }
    }
    println!("texts: {read}, with a secret: {hit}");
    for (kind, count) in kinds {
        println!("{kind}: {count}");
    }
    Ok(())
}
