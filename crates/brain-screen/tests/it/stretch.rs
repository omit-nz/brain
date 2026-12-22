use brain_screen::{AWAY_SECS, Gated, LONGEST_SECS, Place, Stretch, Stretches, Window};

use crate::{app, browser, editor};

fn window(id: &str, url: Option<&str>) -> Window {
    Window {
        app: app(id),
        window_id: Some(11),
        title: "raw title".into(),
        url: url.map(Into::into),
    }
}

fn titled(title: &str) -> Place {
    Place::of(&window(editor(), None), title)
}

fn page(url: &str, title: &str) -> Place {
    Place::of(&window(browser(), Some(url)), title)
}

/// Stretches that hand out ids from 1, as the store would.
struct Run {
    stretches: Stretches,
    next: i64,
    closed: Vec<Stretch>,
}

impl Run {
    fn new() -> Run {
        Run {
            stretches: Stretches::default(),
            next: 0,
            closed: Vec::new(),
        }
    }

    fn at(&mut self, now: i64, place: &Place) -> i64 {
        let next = &mut self.next;
        let step = self.stretches.sample(now, Ok(place), || {
            *next += 1;
            *next
        });
        self.closed.extend(step.closed);
        step.on.expect("a window that passed is on a stretch")
    }

    fn gated(&mut self, now: i64, gated: Gated) {
        let step = self.stretches.sample(now, Err(&gated), || unreachable!());
        assert_eq!(step.on, None);
        self.closed.extend(step.closed);
    }
}

fn closed(id: i64, start: i64, end: i64) -> Stretch {
    Stretch {
        id,
        start,
        end: Some(end),
        marked: false,
    }
}

#[test]
fn a_stretch_is_one_window() {
    assert_eq!(titled("plan.md - notes"), titled("plan.md - notes"));
    assert_ne!(titled("plan.md - notes"), titled("quote.md - notes"));
    // In a browser the host is the window, whatever the page and its title.
    assert_eq!(
        page("https://docs.made-up-wiki.example/a", "A"),
        page("https://docs.made-up-wiki.example/b?q=1", "B"),
    );
    assert_ne!(
        page("https://docs.made-up-wiki.example/a", "A"),
        page("https://made-up-news.example/a", "A"),
    );
    // A browser's host is not an editor's title that reads the same.
    assert_ne!(
        page("https://docs.made-up-wiki.example/a", "A"),
        titled("docs.made-up-wiki.example"),
    );

    let mut run = Run::new();
    let a = run.at(0, &titled("plan.md"));
    assert_eq!(run.at(10, &titled("plan.md")), a);
    let b = run.at(20, &titled("quote.md"));
    assert_ne!(a, b);
    assert_eq!(run.at(30, &titled("plan.md")), a, "back within two minutes");
    assert!(run.closed.is_empty());
}

#[test]
fn a_stretch_closes_after_two_minutes_away() {
    let mut run = Run::new();
    let a = run.at(0, &titled("plan.md"));
    run.at(10, &titled("plan.md"));
    let mut now = 20;
    while now < 10 + AWAY_SECS {
        run.at(now, &titled("quote.md"));
        now += 10;
    }
    assert!(run.closed.is_empty(), "still open at {now}");
    run.at(now, &titled("quote.md"));
    assert_eq!(run.closed, vec![closed(a, 0, 10)]);
    assert_ne!(run.at(now + 10, &titled("plan.md")), a);

    // Gated windows are other windows too.
    let mut run = Run::new();
    let a = run.at(0, &titled("plan.md"));
    run.gated(60, Gated::Password);
    assert!(run.closed.is_empty());
    run.gated(AWAY_SECS, Gated::Sensitive);
    assert_eq!(run.closed, vec![closed(a, 0, 0)]);
}

#[test]
fn a_stretch_closes_on_idle_pause_and_lock() {
    // Every gate that stops capture before a window is read.
    for gated in [
        Gated::Off,
        Gated::Paused,
        Gated::NoTray,
        Gated::OtherCapturer,
        Gated::Unreadable,
        Gated::Locked,
        Gated::Idle,
    ] {
        let mut run = Run::new();
        let a = run.at(0, &titled("plan.md"));
        let b = run.at(10, &titled("quote.md"));
        run.at(20, &titled("quote.md"));
        run.gated(30, gated.clone());
        assert_eq!(
            run.closed,
            vec![closed(a, 0, 0), closed(b, 10, 20)],
            "{gated:?}"
        );
        assert_ne!(run.at(40, &titled("quote.md")), b, "{gated:?}");
    }
    // A window gated or dropped is another window, which closes nothing before two minutes.
    for gated in [Gated::Password, Gated::Changed, Gated::NoTitle] {
        let mut run = Run::new();
        let a = run.at(0, &titled("plan.md"));
        run.gated(10, gated.clone());
        assert!(run.closed.is_empty(), "{gated:?}");
        assert_eq!(run.at(20, &titled("plan.md")), a, "{gated:?}");
    }
}

#[test]
fn a_stretch_closes_at_fifteen_minutes() {
    let mut run = Run::new();
    let a = run.at(0, &titled("plan.md"));
    let mut now = 10;
    while now < LONGEST_SECS {
        assert_eq!(run.at(now, &titled("plan.md")), a);
        now += 10;
    }
    let b = run.at(now, &titled("plan.md"));
    assert_ne!(a, b);
    // It ends at its last sample, as every closed stretch does.
    assert_eq!(run.closed, vec![closed(a, 0, LONGEST_SECS - 10)]);

    // Away for under two minutes across the limit: the time away is not in the stretch.
    let mut run = Run::new();
    let a = run.at(0, &titled("plan.md"));
    let mut now = 10;
    while now < LONGEST_SECS {
        run.at(now, &titled("plan.md"));
        now += 10;
    }
    while now < LONGEST_SECS + AWAY_SECS - 20 {
        run.at(now, &titled("quote.md"));
        now += 10;
    }
    assert!(run.closed.is_empty());
    assert_ne!(run.at(now, &titled("plan.md")), a);
    assert_eq!(run.closed, vec![closed(a, 0, LONGEST_SECS - 10)]);
}
