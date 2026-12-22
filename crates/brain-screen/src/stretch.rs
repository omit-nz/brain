//! Stretches: runs of samples on one window, the unit a later stage decides on. A stretch closes
//! after two minutes on other windows, when capture stops (idle, pause, lock and the rest of the
//! gates before a window is read), or at fifteen minutes.

use crate::gate::{Gated, Window, web_page};

/// Away from a stretch's window this long, the stretch closes.
pub const AWAY_SECS: i64 = 120;
/// No stretch runs longer; the next sample on its window opens another.
pub const LONGEST_SECS: i64 = 15 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub id: i64,
    pub start: i64,
    pub end: Option<i64>,
    pub marked: bool,
}

/// What makes two samples one window: the app and its scrubbed title, or in a browser the app
/// and the page's host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    app: String,
    on: On,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum On {
    Title(String),
    Host(String),
}

impl Place {
    /// `title` is the window's title scrubbed, as its segment keeps it.
    pub fn of(window: &Window, title: &str) -> Place {
        let host = window.url.as_deref().and_then(web_page).map(|(h, _)| h);
        Place {
            app: window.app.bundle_id.clone(),
            on: host.map_or_else(|| On::Title(title.to_string()), On::Host),
        }
    }
}

/// What a sample did: the stretches it closed, and the stretch its window is on.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub closed: Vec<Stretch>,
    pub on: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Stretches {
    open: Vec<Open>,
}

#[derive(Debug)]
struct Open {
    stretch: Stretch,
    place: Place,
    /// The last sample on this window.
    seen: i64,
}

impl Open {
    fn close(mut self, at: i64) -> Stretch {
        self.stretch.end = Some(at);
        self.stretch
    }
}

impl Stretches {
    /// One sample at `now`: the window that passed, or why none did. `new_id` gives the id of a
    /// stretch this sample opens.
    pub fn sample(
        &mut self,
        now: i64,
        seen: Result<&Place, &Gated>,
        new_id: impl FnOnce() -> i64,
    ) -> Step {
        let mut step = Step::default();
        let stops = matches!(
            seen,
            Err(Gated::Off
                | Gated::Paused
                | Gated::NoTray
                | Gated::OtherCapturer
                | Gated::Unreadable
                | Gated::Locked
                | Gated::Idle)
        );
        let (gone, kept) = std::mem::take(&mut self.open)
            .into_iter()
            .partition::<Vec<_>, _>(|o| stops || now - o.seen >= AWAY_SECS);
        self.open = kept;
        step.closed.extend(gone.into_iter().map(|o| {
            let at = o.seen;
            o.close(at)
        }));
        let Ok(place) = seen else { return step };
        if let Some(at) = self.open.iter().position(|o| o.place == *place) {
            if now - self.open[at].stretch.start < LONGEST_SECS {
                self.open[at].seen = now;
                step.on = Some(self.open[at].stretch.id);
                return step;
            }
            // It ends at its last sample, so time away before this one is not in it.
            let open = self.open.remove(at);
            let seen = open.seen;
            step.closed.push(open.close(seen));
        }
        let stretch = Stretch {
            id: new_id(),
            start: now,
            end: None,
            marked: false,
        };
        step.on = Some(stretch.id);
        self.open.push(Open {
            stretch,
            place: place.clone(),
            seen: now,
        });
        step
    }
}
