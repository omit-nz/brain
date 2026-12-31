//! The door to the picked chats.

use brain_report::Door;

/// The doors that may read the chats. Every other one is refused, one brain does not know among
/// them: `--door other` is how a web app connects. A door added here reads the chats and all past
/// sessions.
const DOORS: &[Door] = &[Door::ClaudeCode, Door::ClaudeDesktop];

pub(super) fn may(door: Door) -> bool {
    DOORS.contains(&door)
}
