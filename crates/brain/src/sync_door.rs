//! What the daemon calls of team sync, compiled in both builds, so that daemon.rs needs no gate:
//! in a build without `team-sync` each of these is nothing.

#[cfg(feature = "team-sync")]
pub use crate::sync_run::Running;

#[cfg(not(feature = "team-sync"))]
#[derive(Default)]
pub struct Running {}

#[cfg(not(feature = "team-sync"))]
impl Running {
    pub fn turn(&mut self, _: &brain_platform::dirs::Dirs, _: &std::path::Path) {}

    pub fn saved(&self) {}

    pub fn end(&mut self) {}
}
