//! The capture's writes, from the port's `Capturer`, metadata only. A sample is read in two
//! halves: [`Capturer::before`] reads the store before any probe call, and [`Capturer::write`]
//! writes what the probe gave in one transaction that reads the store again, so a pause, an off
//! or a delete made while the probe was asked holds over that sample. Only the daemon calls
//! these; a mark is a row a command writes, folded onto its stretch here.

use brain_hours::Directory;

use crate::gate::{Context, Gated, Window};
use crate::rules::{Rules, Unreadable};
use crate::scrub::scrub_title;
use crate::store::Store;
use crate::stretch::{Place, Stretches};
use crate::types::NewSegment;

/// Seconds between samples.
pub const SAMPLE_SECS: i64 = 10;
/// How long a segment is kept: 90 days.
pub const KEEP_SECS: i64 = 90 * 86_400;

/// The store's count of changes a sample must see, as it was before the probe was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen(i64);

/// What a sample read of the store before it asked the probe.
#[derive(Debug)]
pub struct Before {
    pub ctx: Context,
    pub rules: Result<Rules, Unreadable>,
    pub seen: Seen,
}

/// The segment being written.
#[derive(Clone)]
struct Open {
    id: i64,
    /// The window it is on, and its stretch; `None` for a gated window, which keeps its times only.
    place: Option<Place>,
    stretch: Option<i64>,
    started: i64,
    last: i64,
}

pub struct Capturer {
    store: Store,
    open: Option<Open>,
    stretches: Stretches,
    /// The store's count at the last write that held; `None` after one that failed.
    wrote: Option<Seen>,
}

impl Capturer {
    pub fn new(store: Store) -> Capturer {
        Capturer {
            store,
            open: None,
            stretches: Stretches::default(),
            wrote: None,
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn before(
        &self,
        now: i64,
        tray_held: bool,
        directory: &anyhow::Result<Directory>,
    ) -> rusqlite::Result<Before> {
        let store = &self.store;
        let seen = Seen(store.changes()?);
        // A pause with no end holds until it is resumed.
        let paused_until = match store.paused(now) {
            true => Some(store.paused_until(now)?.unwrap_or(i64::MAX)),
            false => None,
        };
        let ctx = Context {
            on: store.enabled(),
            paused_until,
            tray_held,
            other_capturer: false,
        };
        Ok(Before {
            ctx,
            rules: Rules::load(store, directory),
            seen,
        })
    }

    /// Writes what a sample read at `now`, unless the store changed since `seen`: then the sample
    /// is dropped and the next one reads afresh. A write that fails rolls back, and what this
    /// capturer holds goes back with it.
    pub fn write(
        &mut self,
        seen: Seen,
        read: Result<Window, Gated>,
        now: i64,
    ) -> rusqlite::Result<()> {
        let kept = self.open.clone();
        let wrote = self.write_in(seen, read, now);
        if wrote.is_err() {
            self.open = kept;
        }
        self.wrote = wrote.is_ok().then_some(seen);
        wrote
    }

    fn write_in(
        &mut self,
        seen: Seen,
        read: Result<Window, Gated>,
        now: i64,
    ) -> rusqlite::Result<()> {
        let Capturer {
            store,
            open,
            stretches,
            wrote,
        } = self;
        let tx = store.begin()?;
        // A change since the last write may have deleted what this holds: so it starts afresh.
        if *wrote != Some(seen) {
            close(store, open, now)?;
            *stretches = Stretches::default();
        }
        if Seen(store.changes()?) != seen {
            return tx.commit();
        }
        if let Some(last) = open.as_ref().map(|o| o.last)
            && now - last > 3 * SAMPLE_SECS
        {
            end(store, open, last)?;
        }
        match &read {
            Ok(window) => {
                let place = Place::of(window, &scrub_title(&window.title));
                let step = stretches.sample(now, Ok(&place), || store.next_stretch());
                enter(store, open, now, Some((window, place)), step.on)?;
            }
            // A window that changed while it was read is no sample at all.
            Err(Gated::Changed) => {}
            Err(gated) => {
                stretches.sample(now, Err(gated), || 0);
                match gated {
                    // The tray went: the segment ends at the last sample it saw.
                    Gated::NoTray => {
                        let last = open.as_ref().map_or(now, |o| o.last);
                        end(store, open, last)?;
                    }
                    Gated::Off
                    | Gated::Paused
                    | Gated::OtherCapturer
                    | Gated::Unreadable
                    | Gated::Locked
                    | Gated::Idle => close(store, open, now)?,
                    // A gated window keeps its times only.
                    _ => enter(store, open, now, None, None)?,
                }
            }
        }
        store.fold_marks(now)?;
        tx.commit()
    }
}

/// Opens a segment for the window at `now`, or carries on the open one when it is the same
/// window.
fn enter(
    store: &Store,
    open: &mut Option<Open>,
    now: i64,
    window: Option<(&Window, Place)>,
    stretch_id: Option<i64>,
) -> rusqlite::Result<()> {
    let (window, place) = window.unzip();
    // A window carries on only within its stretch: a stretch past its longest starts a segment.
    if let Some(open) = open
        .as_mut()
        .filter(|o| o.place == place && o.stretch == stretch_id)
    {
        open.last = now;
        return Ok(());
    }
    close(store, open, now)?;
    let id = store.open_segment(&NewSegment {
        bundle_id: window.map(|w| w.app.bundle_id.clone()).unwrap_or_default(),
        title: window.map(|w| w.title.clone()).unwrap_or_default(),
        url: window.and_then(|w| w.url.clone()).unwrap_or_default(),
        started_at: now,
        private: window.is_none(),
        stretch_id,
    })?;
    // A segment on a stretch a mark already fell on is marked too.
    store.carry_mark(id, stretch_id)?;
    *open = Some(Open {
        id,
        place,
        stretch: stretch_id,
        started: now,
        last: now,
    });
    Ok(())
}

/// Ends the open segment where the next sample would have, or at `now` if sooner.
fn close(store: &Store, open: &mut Option<Open>, now: i64) -> rusqlite::Result<()> {
    let at = open.as_ref().map_or(now, |o| now.min(o.last + SAMPLE_SECS));
    end(store, open, at)
}

fn end(store: &Store, open: &mut Option<Open>, at: i64) -> rusqlite::Result<()> {
    match open.take() {
        Some(open) => store.close_segment(open.id, at.max(open.started)),
        None => Ok(()),
    }
}
