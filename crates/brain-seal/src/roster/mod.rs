//! Who may write a log, and the operations that change it.

mod ops;

pub use ops::{ActorKind, Device, FolderOp, Held, Member, Op, Proposable, Role, TeamOp};
