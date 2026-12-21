//! The capture's writes, from the port's `Capturer`, metadata only. A sample is read in two
//! halves: [`Capturer::before`] reads the store before any probe call, and [`Capturer::write`]
//! writes what the probe gave in one transaction that reads the store again, so a pause, an off
//! or a delete made while the probe was asked holds over that sample. Only the daemon calls
//! these; a mark is a row a command writes, folded onto its stretch here.

use brain_hours::Directory;
use brain_platform::screen::Probe;
use rusqlite::{OptionalExtension, Transaction, params};

use crate::gate::{Context, Gated, Window, read};
use crate::rules::{Rules, Unreadable};
use crate::scrub::{scrub_title, scrub_url};
use crate::store::Store;
use crate::stretch::{Place, Stretches};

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

impl Before {
    /// The gate this sample stops at before the probe is asked, if any: then no probe is opened.
    pub fn gate(&self) -> Option<Gated> {
        let ctx = &self.ctx;
        [
            (!ctx.on, Gated::Off),
            (ctx.paused_until.is_some(), Gated::Paused),
            (!ctx.tray_held, Gated::NoTray),
            (ctx.other_capturer, Gated::OtherCapturer),
            (self.rules.is_err(), Gated::Unreadable),
        ]
        .into_iter()
        .find_map(|(gated, why)| gated.then_some(why))
    }
}

/// The segment being written.
struct Open {
    id: i64,
    /// The window it is on; `None` for a gated window, which keeps its times only.
    place: Option<Place>,
    started: i64,
    last: i64,
}

pub struct Capturer {
    store: Store,
    open: Option<Open>,
    stretches: Stretches,
}

impl Capturer {
    pub fn new(store: Store) -> Capturer {
        Capturer {
            store,
            open: None,
            stretches: Stretches::default(),
        }
    }

    /// One whole sample on this thread, for a caller that needs no timeout.
    pub fn tick(
        &mut self,
        probe: &mut dyn Probe,
        now: i64,
        tray_held: bool,
        directory: &anyhow::Result<Directory>,
    ) -> rusqlite::Result<()> {
        let before = self.before(now, tray_held, directory)?;
        let read = read(probe, &before.ctx, &before.rules);
        self.write(before.seen, read, now)
    }

    pub fn before(
        &self,
        now: i64,
        tray_held: bool,
        directory: &anyhow::Result<Directory>,
    ) -> rusqlite::Result<Before> {
        let tx = self.store.begin()?;
        let seen = Seen(changes(&tx)?);
        tx.commit()?;
        let ctx = Context {
            on: self.store.enabled(),
            paused_until: self.store.paused_until(now)?,
            tray_held,
            other_capturer: false,
        };
        Ok(Before {
            ctx,
            rules: Rules::load(&self.store, directory),
            seen,
        })
    }

    /// Writes what a sample read at `now`, unless the store changed since `seen`: then the sample
    /// is dropped and the next one reads afresh.
    pub fn write(
        &mut self,
        seen: Seen,
        read: Result<Window, Gated>,
        now: i64,
    ) -> rusqlite::Result<()> {
        let tx = self.store.begin()?;
        if Seen(changes(&tx)?) != seen {
            if let Some(open) = &self.open
                && !has_segment(&tx, open.id)?
            {
                self.open = None;
                self.stretches = Stretches::default();
            }
            return tx.commit();
        }
        if let Some(last) = self.open.as_ref().map(|o| o.last)
            && now - last > 3 * SAMPLE_SECS
        {
            end(&tx, &mut self.open, last)?;
        }
        match &read {
            Ok(window) => {
                let place = Place::of(window, &scrub_title(&window.title));
                let step = self.stretches.sample(now, Ok(&place), || next_stretch(&tx));
                enter(&tx, &mut self.open, now, Some((window, place)), step.on)?;
            }
            // A window that changed while it was read is no sample at all.
            Err(Gated::Changed) => {}
            Err(gated) => {
                self.stretches.sample(now, Err(gated), || 0);
                match gated {
                    // The tray went: the segment ends at the last sample it saw.
                    Gated::NoTray => {
                        let last = self.open.as_ref().map_or(now, |o| o.last);
                        end(&tx, &mut self.open, last)?;
                    }
                    Gated::Off
                    | Gated::Paused
                    | Gated::OtherCapturer
                    | Gated::Unreadable
                    | Gated::Locked
                    | Gated::Idle => close(&tx, &mut self.open, now)?,
                    // A gated window keeps its times only.
                    _ => enter(&tx, &mut self.open, now, None, None)?,
                }
            }
        }
        fold_marks(&tx, now)?;
        tx.commit()
    }

    /// Removes the segments past [`KEEP_SECS`].
    pub fn expire(&self, now: i64) -> rusqlite::Result<usize> {
        self.store.expire(now - KEEP_SECS)
    }
}

impl Store {
    /// How many marks fell on a gated window since the tray was last told, and from now told.
    pub fn take_gated_marks(&self) -> rusqlite::Result<usize> {
        let tx = self.begin()?;
        let n = tx.execute(
            "UPDATE screen_marks SET told = 1 WHERE outcome = 'gated' AND told = 0",
            [],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// The times of the marks within `[from, to)` that carry no tag, oldest first; a mark on a
    /// gated window marked nothing and is left out.
    pub fn untagged_marks(&self, from: i64, to: i64) -> rusqlite::Result<Vec<i64>> {
        let tx = self.begin()?;
        let times = tx
            .prepare(
                "SELECT at FROM screen_marks
                 WHERE at >= ?1 AND at < ?2 AND (tag IS NULL OR tag = '')
                   AND outcome IS NOT 'gated'
                 ORDER BY at",
            )?
            .query_map([from, to], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        tx.commit()?;
        Ok(times)
    }
}

/// Opens a segment for the window at `now`, or carries on the open one when it is the same
/// window.
fn enter(
    tx: &Transaction,
    open: &mut Option<Open>,
    now: i64,
    window: Option<(&Window, Place)>,
    stretch: Option<i64>,
) -> rusqlite::Result<()> {
    let (window, place) = window.unzip();
    if let Some(open) = open.as_mut().filter(|o| o.place == place) {
        open.last = now;
        return Ok(());
    }
    close(tx, open, now)?;
    let (app, title, url) = match window {
        Some(w) => (
            w.app.bundle_id.as_str(),
            scrub_title(&w.title),
            w.url.as_deref().map(scrub_url).unwrap_or_default(),
        ),
        None => ("", String::new(), String::new()),
    };
    // A segment on a stretch a mark already fell on is marked too.
    tx.execute(
        "INSERT INTO screen_segments
         (bundle_id, title, url, started_at, private, stretch_id, marked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(max(marked), 0)
                 FROM screen_segments WHERE stretch_id = ?6))",
        params![app, title, url, now, window.is_none(), stretch],
    )?;
    *open = Some(Open {
        id: tx.last_insert_rowid(),
        place,
        started: now,
        last: now,
    });
    Ok(())
}

/// Ends the open segment where the next sample would have, or at `now` if sooner.
fn close(tx: &Transaction, open: &mut Option<Open>, now: i64) -> rusqlite::Result<()> {
    let at = open.as_ref().map_or(now, |o| now.min(o.last + SAMPLE_SECS));
    end(tx, open, at)
}

fn end(tx: &Transaction, open: &mut Option<Open>, at: i64) -> rusqlite::Result<()> {
    if let Some(open) = open.take() {
        tx.execute(
            "UPDATE screen_segments SET ended_at = ?2 WHERE id = ?1",
            [open.id, at.max(open.started)],
        )?;
    }
    Ok(())
}

/// Puts each mark not yet folded on the stretch its time falls in, or on nothing when a gated
/// window or no window was in front then.
fn fold_marks(tx: &Transaction, now: i64) -> rusqlite::Result<()> {
    let marks = tx
        .prepare("SELECT id, at FROM screen_marks WHERE outcome IS NULL AND at <= ?1")?
        .query_map([now], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (mark, at) in marks {
        let stretch: Option<Option<i64>> = tx
            .query_row(
                "SELECT CASE WHEN private THEN NULL ELSE stretch_id END FROM screen_segments
                 WHERE started_at <= ?1 AND COALESCE(ended_at, ?2) >= ?1
                 ORDER BY started_at DESC, id DESC LIMIT 1",
                [at, now],
                |r| r.get(0),
            )
            .optional()?;
        let outcome = match stretch.flatten() {
            Some(id) => {
                tx.execute(
                    "UPDATE screen_segments SET marked = 1 WHERE stretch_id = ?1",
                    [id],
                )?;
                "marked"
            }
            None => "gated",
        };
        tx.execute(
            "UPDATE screen_marks SET outcome = ?2 WHERE id = ?1",
            params![mark, outcome],
        )?;
    }
    Ok(())
}

/// An id no stretch in the store has.
fn next_stretch(tx: &Transaction) -> i64 {
    tx.query_row(
        "SELECT COALESCE(max(stretch_id), 0) + 1 FROM screen_segments",
        [],
        |r| r.get(0),
    )
    .unwrap_or(1)
}

fn changes(tx: &Transaction) -> rusqlite::Result<i64> {
    tx.query_row("SELECT n FROM screen_changes", [], |r| r.get(0))
}

fn has_segment(tx: &Transaction, id: i64) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM screen_segments WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )
}
