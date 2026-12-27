//! The Wayland backend. A Wayland compositor tells no client which window is in front, so the
//! accessibility tree does: the window whose state is active, its app's process, and the
//! desktop id that process was started under. Idle comes from GNOME's idle monitor, or from
//! logind's hint where GNOME is absent.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use zbus::blocking::Connection;

use super::{Atspi, Backend, Front, Frontmost, Logind, Unavailable, WALK, cgroup};
use crate::clock::{Clock, SystemClock};

const MUTTER: &str = "org.gnome.Mutter.IdleMonitor";
const MUTTER_PATH: &str = "/org/gnome/Mutter/IdleMonitor/Core";

pub struct Wayland {
    tree: Atspi,
    /// The session bus, where GNOME's idle monitor answers.
    session: Option<Connection>,
    logind: Option<Logind>,
    /// Where each process's files are, `/proc` outside a test.
    procs: PathBuf,
}

impl Wayland {
    /// A backend over these sources; one that is `None` is not asked. The `Option`s and the
    /// `/proc` root are for tests, which leave out a bus or point at a fake `/proc`; outside a
    /// test the backend comes from [`Wayland::open`].
    pub fn new(
        tree: Atspi,
        session: Option<Connection>,
        logind: Option<Logind>,
        procs: PathBuf,
    ) -> Wayland {
        Wayland {
            tree,
            session,
            logind,
            procs,
        }
    }

    /// The backend for this desktop, or why there can be none: a session that gives no idle
    /// signal could never say that its person left, so it keeps capture off.
    pub fn open(
        tree: Atspi,
        session: &Connection,
        logind: Option<Logind>,
    ) -> Result<Wayland, Unavailable> {
        let wayland = Wayland::new(tree, Some(session.clone()), logind, "/proc".into());
        wayland.idle_secs().ok_or(Unavailable::NoIdleSignal)?;
        Ok(wayland)
    }

    /// Milliseconds since the last input, as GNOME's idle monitor counts them.
    fn mutter_idle_ms(&self) -> Option<u64> {
        let reply = self
            .session
            .as_ref()?
            .call_method(Some(MUTTER), MUTTER_PATH, Some(MUTTER), "GetIdletime", &())
            .ok()?;
        reply.body().deserialize().ok()
    }

    /// The app id of the process `pid`, as [`app_kind`](super::super::app_kind) reads it.
    fn app_id(&self, pid: i32) -> Option<String> {
        let dir = self.procs.join(pid.to_string());
        // A cgroup that cannot be read leaves the app unknown, so the window is gated: its
        // command name is no stand in for the desktop id the catalogue would gate it by.
        if let Some(id) = cgroup::started_as(&dir).ok()? {
            return Some(id);
        }
        let name = fs::read_to_string(dir.join("comm")).ok()?;
        let name = name.trim_end_matches('\n');
        (!name.is_empty()).then(|| name.to_owned())
    }
}

impl Backend for Wayland {
    fn front(&mut self) -> Option<Front> {
        let window = self.tree.active_window(Instant::now() + WALK)?;
        let bundle_id = self.app_id(window.pid)?;
        Some(Front {
            app: Frontmost {
                name: window.app_name.clone().unwrap_or_else(|| bundle_id.clone()),
                bundle_id,
                pid: window.pid,
            },
            window_id: Some(window.id),
            title: window.title,
        })
    }

    fn idle_secs(&self) -> Option<u64> {
        if let Some(ms) = self.mutter_idle_ms() {
            return Some(ms / 1000);
        }
        self.logind.as_ref()?.idle_secs(SystemClock.now())
    }
}
