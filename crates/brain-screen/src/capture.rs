use brain_platform::screen::{
    AppType, Frontmost, Privacy, Probe, WalkBudget, WindowText, default_for, domain_rule_matches,
    split_web_url,
};

use crate::Store;
use crate::clean::{scrub_text, scrub_title, scrub_url};
use crate::types::{AppRow, NewSegment, Source};
use std::any::Any;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

pub const SAMPLE_SECS: i64 = 10;
pub const IDLE_SECS: u64 = 120;
pub const OCR_MIN_CHARS: usize = 50;
const WALK_NODES: usize = 3000;
const WALK_TIME: Duration = Duration::from_millis(500);

/// What a sample changed about the loop's health. Never carries what was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tick {
    Same,
    Failed(String),
    Recovered,
}

#[derive(Clone, Debug, Default)]
pub struct Attributor {
    pub domains: Vec<(String, String)>,
}

impl Attributor {
    fn company(&self, host: &str) -> Option<String> {
        self.domains
            .iter()
            .filter(|(domain, _)| domain_rule_matches(domain, host))
            .max_by_key(|(domain, _)| domain.len())
            .map(|(_, id)| id.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    bundle_id: String,
    title: String,
    url: String,
    private: bool,
}

impl Key {
    fn gated(bundle_id: &str) -> Key {
        Key {
            bundle_id: bundle_id.into(),
            title: String::new(),
            url: String::new(),
            private: true,
        }
    }
}

struct Open {
    id: i64,
    key: Key,
    host: Option<String>,
    company_id: Option<String>,
    started: i64,
    last: i64,
    ocr_done: HashSet<u64>,
}

struct Reading {
    key: Key,
    host: Option<String>,
    text: Option<(Source, WindowText)>,
    ocr: Option<u64>,
}

pub struct Capturer<P: Probe> {
    probe: P,
    store: Store,
    attributor: Attributor,
    open: Option<Open>,
    /// What the last sample failed with, so a failure that repeats every sample logs once.
    failing: Option<String>,
}

impl<P: Probe> Capturer<P> {
    pub fn new(probe: P, store: Store) -> Self {
        Capturer {
            probe,
            store,
            attributor: Attributor::default(),
            open: None,
            failing: None,
        }
    }

    pub fn with_attributor(mut self, a: Attributor) -> Self {
        self.attributor = a;
        self
    }

    /// Credits the open segment, and later ones, by the new list.
    pub fn set_attributor(&mut self, a: Attributor) -> rusqlite::Result<()> {
        self.attributor = a;
        self.attribute()
    }

    pub fn probe(&mut self) -> &mut P {
        &mut self.probe
    }

    /// Forgets the open segment when a delete removed its row, so the next sample opens a
    /// fresh one instead of writing text against a row that no longer exists.
    pub fn reset(&mut self) {
        let id = self.open.as_ref().map(|o| o.id);
        if id.is_some_and(|id| !self.store.has_segment(id).unwrap_or(false)) {
            self.open = None;
        }
    }

    /// Samples once. A failure, error or panic alike, never ends the loop: the next sample tries
    /// again from scratch. What comes back says only when the state changed, so a failure that
    /// repeats every sample is said once.
    pub fn tick(&mut self, now: i64) -> Tick {
        let failure = match catch_unwind(AssertUnwindSafe(|| self.sample(now))) {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(panic) => Some(format!("panicked: {}", panic_message(&*panic))),
        };
        if failure == self.failing {
            return Tick::Same;
        }
        let said = match &failure {
            Some(f) => Tick::Failed(f.clone()),
            None => Tick::Recovered,
        };
        self.failing = failure;
        said
    }

    fn sample(&mut self, now: i64) -> anyhow::Result<()> {
        if let Some(last) = self.open.as_ref().map(|o| o.last)
            && now - last > 3 * SAMPLE_SECS
        {
            self.end(last)?;
        }
        if !self.store.enabled() || self.store.paused(now) || self.probe.screen_locked() {
            return Ok(self.close(now)?);
        }
        let idle = self.probe.idle_secs();
        if idle >= IDLE_SECS {
            return Ok(self.end(now - idle as i64)?);
        }
        let Some(app) = self.probe.frontmost() else {
            return Ok(self.close(now)?);
        };
        let row = self.store.seen_app(&app.bundle_id, &app.name)?;
        match self.read(&app, &row)? {
            Some(r) => {
                self.enter(now, r.key, r.host)?;
                if let Some(open) = &mut self.open {
                    open.ocr_done.extend(r.ocr);
                    if let Some((source, w)) = r.text {
                        self.store
                            .add_text(open.id, now, &w.text, source, &w.links)?;
                    }
                }
                Ok(())
            }
            None => Ok(self.enter(now, Key::gated(&app.bundle_id), None)?),
        }
    }

    fn read(&mut self, app: &Frontmost, row: &AppRow) -> anyhow::Result<Option<Reading>> {
        if self.probe.secure_input() || !row.enabled {
            return Ok(None);
        }
        let catalogued = default_for(&app.bundle_id).app_type;
        let browser = catalogued == AppType::Browser;
        if row.app_type == AppType::Browser && !browser {
            return Ok(None);
        }
        let uncatalogued = catalogued == AppType::Other;
        if self.private(app, uncatalogued) {
            return Ok(None);
        }
        let url = if browser {
            let Some((url, host)) = self
                .probe
                .browser_url(app)
                .and_then(|u| web_host(&u).map(|h| (u, h)))
            else {
                return Ok(None);
            };
            if !self.store.domain_enabled(&host).unwrap_or(false) {
                return Ok(None);
            }
            Some((url, host))
        } else {
            None
        };

        let title = self.probe.window_title(app).unwrap_or_default();
        let key = Key {
            bundle_id: app.bundle_id.clone(),
            title: scrub_title(&title),
            url: url.as_ref().map(|(u, _)| scrub_url(u)).unwrap_or_default(),
            private: false,
        };
        let budget = WalkBudget {
            max_nodes: WALK_NODES,
            deadline: Instant::now() + WALK_TIME,
        };
        let mut ocr = None;
        let text = match self.probe.window_text(app, &budget) {
            Some(w) if w.text.chars().count() >= OCR_MIN_CHARS => Some((Source::Ax, w)),
            Some(w) => {
                let hash = hash(&w.text);
                let skip = w.field_focused
                    || self
                        .open
                        .as_ref()
                        .is_some_and(|o| o.key == key && o.ocr_done.contains(&hash));
                ocr = (!skip).then_some(hash);
                ocr.and_then(|_| self.probe.ocr_window(app))
                    .map(|text| (Source::Ocr, WindowText { text, ..w }))
            }
            None => None,
        };

        if !self.unchanged(
            app,
            uncatalogued,
            &title,
            url.as_ref().map(|(u, _)| u.as_str()),
        ) {
            return Ok(None);
        }
        let strict = matches!(row.app_type, AppType::Terminal | AppType::Editor);
        Ok(Some(Reading {
            key,
            host: url.map(|(_, host)| host),
            text: text
                .map(|(source, w)| {
                    let text = scrub_text(&w.text, strict);
                    (source, WindowText { text, ..w })
                })
                .filter(|(_, w)| !w.text.trim().is_empty()),
            ocr,
        }))
    }

    fn private(&mut self, app: &Frontmost, uncatalogued: bool) -> bool {
        self.probe.privacy(app) != Privacy::Normal || (uncatalogued && self.probe.web_area(app))
    }

    fn unchanged(
        &mut self,
        app: &Frontmost,
        uncatalogued: bool,
        title: &str,
        url: Option<&str>,
    ) -> bool {
        self.probe
            .frontmost()
            .is_some_and(|f| f.pid == app.pid && f.bundle_id == app.bundle_id)
            && !self.private(app, uncatalogued)
            && self.probe.window_title(app).unwrap_or_default() == title
            && url.is_none_or(|u| self.probe.browser_url(app).as_deref() == Some(u))
            && !self.probe.secure_input()
    }

    fn enter(&mut self, now: i64, key: Key, host: Option<String>) -> rusqlite::Result<()> {
        if let Some(open) = self.open.as_mut().filter(|o| o.key == key) {
            open.last = now;
            return Ok(());
        }
        self.close(now)?;
        let company_id = host.as_deref().and_then(|h| self.attributor.company(h));
        let id = self.store.open_segment(&NewSegment {
            bundle_id: key.bundle_id.clone(),
            title: key.title.clone(),
            url: key.url.clone(),
            started_at: now,
            private: key.private,
            company_id: company_id.clone(),
        })?;
        self.open = Some(Open {
            id,
            key,
            host,
            company_id,
            started: now,
            last: now,
            ocr_done: HashSet::new(),
        });
        Ok(())
    }

    fn attribute(&mut self) -> rusqlite::Result<()> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let company_id = open
            .host
            .as_deref()
            .and_then(|h| self.attributor.company(h));
        if company_id != open.company_id {
            self.store
                .set_segment_company(open.id, company_id.as_deref())?;
            open.company_id = company_id;
        }
        Ok(())
    }

    fn close(&mut self, now: i64) -> rusqlite::Result<()> {
        let at = self
            .open
            .as_ref()
            .map_or(now, |o| now.min(o.last + SAMPLE_SECS));
        self.end(at)
    }

    fn end(&mut self, at: i64) -> rusqlite::Result<()> {
        match self.open.take() {
            Some(open) => self.store.close_segment(open.id, at.max(open.started)),
            None => Ok(()),
        }
    }
}

fn web_host(url: &str) -> Option<String> {
    let url = url.trim();
    let full = if url.contains("://") {
        url.to_string()
    } else {
        format!("https://{url}")
    };
    let (host, _) = split_web_url(&full)?;
    (host.contains('.') || host == "localhost").then_some(host)
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}
