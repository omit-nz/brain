//! The lock and idle hints logind keeps for this session, over the system bus.

use jiff::Timestamp;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedValue;

use super::{TIMEOUT, property};

const SERVICE: &str = "org.freedesktop.login1";
/// logind's name for the session of whoever asks.
const SESSION: &str = "/org/freedesktop/login1/session/auto";
const INTERFACE: &str = "org.freedesktop.login1.Session";

#[derive(Clone)]
pub struct Logind {
    bus: Connection,
}

impl Logind {
    /// logind on the system bus.
    pub fn system() -> zbus::Result<Logind> {
        let bus = Builder::system()?.method_timeout(TIMEOUT).build()?;
        Ok(Logind::on(&bus))
    }

    /// logind on `bus`. Nothing is asked until a hint is read.
    pub fn on(bus: &Connection) -> Logind {
        Logind { bus: bus.clone() }
    }

    fn hint<T: TryFrom<OwnedValue>>(&self, name: &str) -> Option<T> {
        T::try_from(property(&self.bus, SERVICE, SESSION, INTERFACE, name)?).ok()
    }

    /// Whether logind answers for this session at all.
    pub fn answers(&self) -> bool {
        self.hint::<bool>("LockedHint").is_some()
    }

    /// Whether the session is locked; `true` when logind cannot say.
    pub fn locked(&self) -> bool {
        self.hint("LockedHint").unwrap_or(true)
    }

    /// Seconds since the session went idle, `0` while it is not; `None` when logind cannot
    /// say, which is no idle signal.
    pub fn idle_secs(&self, now: Timestamp) -> Option<u64> {
        if !self.hint::<bool>("IdleHint")? {
            return Some(0);
        }
        // Microseconds since the epoch, on the wall clock.
        let since: u64 = self.hint("IdleSinceHint")?;
        let now = u64::try_from(now.as_microsecond()).ok()?;
        Some(now.saturating_sub(since) / 1_000_000)
    }
}
