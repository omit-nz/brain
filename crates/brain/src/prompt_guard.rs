//! Stops a prompt that holds a secret before it is sent, and leaves the clean text on the
//! clipboard. It remembers nothing, so the same prompt is stopped again.

use std::time::{Duration, Instant};

use brain_note::{SecretKind, redact};
use brain_platform::clipboard;
use serde_json::json;

use crate::hook::widened;

/// What a prompt starts with to be sent with what brain took for a secret.
const ANYWAY: &str = "send anyway:";

/// The longest the clipboard is waited for.
const WAIT: Duration = Duration::from_millis(100);

/// Kept of the budget so that the words still go out after the wait.
const TO_SPEAK: Duration = Duration::from_millis(50);

/// The hook's block for `prompt`, or `None` to let it on. `left` is what remains of the budget.
pub fn say(prompt: &str, left: Duration) -> Option<String> {
    let started = Instant::now();
    let found = redact(prompt)?;
    let start = prompt.trim_start().as_bytes().get(..ANYWAY.len());
    if found.may_send && start.is_some_and(|s| s.eq_ignore_ascii_case(ANYWAY.as_bytes())) {
        return None;
    }
    // Reading a large paste for secrets comes out of the same budget.
    let mut wait = left.saturating_sub(started.elapsed() + TO_SPEAK);
    if widened().is_none() {
        wait = wait.min(WAIT);
    }
    let next = if clipboard::copy(&found.clean, wait) {
        "The clean text is on your clipboard: clear the box, paste, press Enter."
    } else {
        "Take it out of the box and send again."
    };
    let mut reason = format!(
        "brain stopped this prompt: it held your {}. Nothing was sent. {next}",
        listed(&found.kinds)
    );
    if found.may_send {
        reason.push_str(&format!(
            " If it is not a secret, start the prompt with \"{ANYWAY}\"."
        ));
    }
    let block = json!({
        "decision": "block",
        "reason": reason,
        "hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "suppressOriginalPrompt": true,
        },
    });
    Some(block.to_string())
}

/// The kinds' names as a sentence lists them: `a`, `a and b`, `a, b and c`.
fn listed(kinds: &[SecretKind]) -> String {
    let names: Vec<_> = kinds.iter().map(|kind| kind.name()).collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}
