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

/// The longest under a budget a test widened, which leaves a slow runner time to say the block.
const TEST_WAIT: Duration = Duration::from_secs(2);

/// Kept of the budget so that the words still go out after the wait.
const TO_SPEAK: Duration = Duration::from_millis(50);

/// The hook's block for `prompt`, or `None` to let it on. `left` is what remains of the budget.
/// Once a secret is found, nothing after it may keep the block from being said.
pub fn say(prompt: &str, left: Duration) -> Option<String> {
    let started = Instant::now();
    let found = redact(prompt)?;
    let start = prompt.trim_start().as_bytes().get(..ANYWAY.len());
    if found.may_send && start.is_some_and(|s| s.eq_ignore_ascii_case(ANYWAY.as_bytes())) {
        return None;
    }
    let wait = wait(left, started.elapsed(), widened().is_some());
    let next = if clipboard::copy(&found.clean, wait) {
        "The clean text is on your clipboard: clear the box, paste, press Enter."
    } else {
        "Your clipboard may be empty or still hold what you copied. Take the secret out of the box and send again."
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

/// How long the clipboard gets: what is left of the budget once `spent` reading the prompt for
/// secrets and the time to speak are out of it, and never long.
fn wait(left: Duration, spent: Duration, widened: bool) -> Duration {
    let cap = if widened { TEST_WAIT } else { WAIT };
    left.saturating_sub(spent + TO_SPEAK).min(cap)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_is_waited_on_for_at_most_100_ms() {
        let ms = Duration::from_millis;
        for (left, spent, waited) in [(250, 0, 100), (120, 0, 70), (250, 150, 50), (10, 0, 0)] {
            assert_eq!(
                wait(ms(left), ms(spent), false),
                ms(waited),
                "{left} {spent}"
            );
        }
        assert_eq!(wait(ms(30_000), ms(0), true), ms(2_000));
        assert_eq!(wait(ms(120), ms(0), true), ms(70));
    }
}
