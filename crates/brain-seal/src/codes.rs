//! What a person reads and types: the recovery kit's text, the two codes of a join, and the names
//! a computer and a person carry. None of it prints, and none of it is `Debug`.

use crate::{Device, DeviceSeed, Id, Result, WrapPublic};

/// The recovery kit as a person holds it: the seed of the kit's computer, the organisation, the
/// genesis hash and the relay address and ticket the team was made with.
pub struct RecoveryCode {
    pub seed: DeviceSeed,
    pub org: Id,
    pub genesis: [u8; 32],
    pub relay: String,
    pub ticket: String,
}

impl RecoveryCode {
    /// The kit in groups of four, which a person writes down and types back.
    pub fn to_text(&self) -> String {
        todo!("Task 10")
    }

    /// The kit from what was typed, ignoring case, spaces and dashes, or why it is not one.
    pub fn parse(typed: &str) -> Result<RecoveryCode> {
        let _ = typed;
        todo!("Task 10")
    }
}

/// A code one side shows and the other types.
pub struct JoinCode {
    _text: String,
}

impl JoinCode {
    pub fn text(&self) -> &str {
        todo!("Task 10")
    }

    /// Whether what a person typed is this code, ignoring case, spaces and dashes.
    pub fn matches(&self, typed: &str) -> bool {
        let _ = typed;
        todo!("Task 10")
    }
}

/// The two codes of a join: `approve` is shown by the new computer and typed on the approving
/// one, `finish` is shown by the approver and typed on the new one.
pub struct JoinCodes {
    pub approve: JoinCode,
    pub finish: JoinCode,
}

/// A number each side of a join picks. Its width and how it is made are Task 10's, so nothing
/// outside this crate can make or read one yet.
pub struct Number {
    _layout: (),
}

/// What a joining computer commits to before it learns the approver's number: the `Device` it
/// will reveal, the reply key its reveal is sealed to, the name the person went by before, if any,
/// and its own number.
pub fn commit(
    device: &Device,
    reply: &WrapPublic,
    old_name: Option<&str>,
    number: &Number,
) -> [u8; 32] {
    let _ = (device, reply, old_name, number);
    todo!("Task 10")
}

/// The two codes, each covering the organisation, the new computer's keys, the reply key and
/// both numbers.
pub fn join_codes(
    org: Id,
    joiner: &Device,
    reply: &WrapPublic,
    number_new: &Number,
    number_approver: &Number,
) -> JoinCodes {
    let _ = (org, joiner, reply, number_new, number_approver);
    todo!("Task 10")
}

/// A computer's name as the team holds it: lower case letters, digits and dashes, at most 30,
/// made unique among `taken` with `-2` and on.
pub fn computer_name(raw: &str, taken: &[String]) -> String {
    let _ = (raw, taken);
    todo!("Task 10")
}

/// A person's name: one clean line of 1 to 60 characters.
pub fn check_name(name: &str) -> Result<()> {
    let _ = name;
    todo!("Task 10")
}
