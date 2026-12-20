//! Counting brain's own use: kinds of event and the door they came through, per day, in the
//! activity store, and each closed day's counts sent to omit, signed and ledgered. Nothing here
//! takes text. A count is never the reason an action fails.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use brain_index::Asker;
use brain_index::activity::{self, Activity};
use brain_index::infer::InferBusy;
use brain_index::rerank::Reranker;
use brain_index::{Found, Index, is_gap};
use brain_note::Place;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_new};
use brain_report::{Count, Door, Event, Refused, Report, SIGNATURE_HEADER, sign};
use ed25519_dalek::SigningKey;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};

use crate::config::Config;
use crate::gaps;
use crate::out::terminal;

/// The install's signing key, in the data folder; its public half names the install's reports.
const KEY: &str = "usage.key";
const SEND_LOCK: &str = "usage.lock";
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How far back a run sends days it missed.
const CATCH_UP_DAYS: i64 = 7;

/// Runs `record` against the activity of the data folder `data`; what cannot be saved prints one line and is dropped.
fn record(data: &Path, record: impl FnOnce(&Activity) -> anyhow::Result<()>) {
    if let Err(e) = Activity::open(data).and_then(|a| record(&a)) {
        // Nothing is counted until a writer has made the store.
        if e.is::<brain_index::store::Updating>() {
            return;
        }
        eprintln!(
            "{}",
            terminal(&format!("brain: a usage count was not saved: {e:#}"))
        );
    }
}

/// Adds one to `event` today.
pub fn count(data: &Path, today: Date, event: Event, door: Option<Door>) {
    record(data, |a| a.count(today, event, door));
}

/// A search's time as one of four buckets, so the count says how fast without saying when.
pub fn latency(ms: u128) -> Event {
    match ms {
        0..100 => Event::SearchUnder100ms,
        100..300 => Event::SearchUnder300ms,
        300..1000 => Event::SearchUnder1s,
        _ => Event::SearchOver1s,
    }
}

/// A gap this process logged, kept so a save that answers it can take it back.
#[derive(Clone)]
pub struct Logged {
    pub id: i64,
    pub day: Date,
    pub at: Timestamp,
    pub query: String,
}

/// The gap a search fell in: one it logged, or one already open that it asked again.
pub struct Asked {
    gap: Logged,
    new: bool,
}

impl Asked {
    /// Keeps the gap in `held` if this process logged it. Asked again, a gap it holds was last
    /// asked now, so a save soon after the latest asking still takes it back; one another
    /// process logged is not this one's to take back.
    pub fn hold(self, held: &mut Vec<Logged>) {
        match held.iter_mut().find(|h| h.id == self.gap.id) {
            Some(h) => h.at = self.gap.at,
            None if self.new => held.push(self.gap),
            None => {}
        }
    }
}

/// Lets go of the gaps a save `judged` and did not keep. The save judged a copy, so a gap asked
/// meanwhile is still in `held`, as it was asked.
pub fn let_go(held: &mut Vec<Logged>, judged: &[i64], kept: &[Logged]) {
    held.retain(|h| !judged.contains(&h.id) || kept.iter().any(|k| k.id == h.id));
}

/// What every door records after a search: the question and its speed, and either the gap (its
/// question kept in the gap log, never in a count) or, when a kept note answered, the answer.
pub fn searched(
    data: &Path,
    clock: &dyn Clock,
    door: Door,
    query: &str,
    found: &Found,
    ms: u128,
    by: &Asker,
) -> Option<Asked> {
    let today = clock.today();
    let mut asked = None;
    record(data, |a| {
        a.count(today, Event::Question, Some(door))?;
        a.count(today, latency(ms), Some(door))?;
        if is_gap(found) {
            let shown = if found.hits.is_empty() {
                &found.near
            } else {
                &found.hits
            };
            let area = gaps::area(shown);
            let at = clock.now();
            let (id, new) = a.log_gap(at, door, query, area.as_deref(), by)?;
            asked = Some(Asked {
                gap: Logged {
                    id,
                    day: today,
                    at,
                    query: query.to_string(),
                },
                new,
            });
            // A question whose gap is already open is that gap asked again, not a new one.
            if new {
                a.count(today, Event::GapLogged, Some(door))?;
            }
            Ok(())
        } else if found
            .hits
            .iter()
            .any(|h| h.place == Place::Kept && !h.added)
        {
            a.count(today, Event::AnswerKept, Some(door))
        } else {
            Ok(())
        }
    });
    asked
}

/// How long after a search a save still takes its gap back: a longer wait was a real miss.
const BEFORE_A_SAVE: SignedDuration = SignedDuration::from_hours(1);

/// Takes back each recent one of `logged` that the note just saved answers: the search before a
/// save finds nothing because the thing is new, which is no miss.
pub fn withdraw(
    data: &Path,
    now: Timestamp,
    door: Door,
    logged: &mut Vec<Logged>,
    (title, body): &(String, String),
    reranker: Option<&dyn Reranker>,
) {
    logged.retain(|gap| now.duration_since(gap.at) <= BEFORE_A_SAVE);
    let Some(reranker) = reranker else {
        return;
    };
    // A host with no room is asked once: the rest wait for the recheck with it.
    let mut busy = false;
    logged.retain(|gap| {
        if busy {
            return true;
        }
        match brain_index::answers(&gap.query, title, body, reranker) {
            Ok(true) => {
                record(data, |a| a.withdraw_gap(gap.id, gap.day, door));
                false
            }
            Ok(false) => true,
            // The hourly recheck takes it back once the host has room.
            Err(e) if e.downcast_ref::<InferBusy>().is_some() => {
                busy = true;
                true
            }
            Err(e) => {
                eprintln!("{}", terminal(&format!("brain: a gap was kept: {e:#}")));
                true
            }
        }
    });
}

/// `brain usage`: whether sending is on, then today's counts.
/// What is counted today and what was sent. The bytes sent count every note due, one tagged
/// `no-ai` too, so they are shown to the `person` alone; anyone else is told when each left and
/// what came of it.
pub fn show(dirs: &Dirs, today: Date, person: bool) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let mut lines = vec![if config.usage.send {
        format!("Usage sending: on, to {}", config.usage.endpoint)
    } else {
        "Usage sending: off".into()
    }];
    lines.push("Today so far:".into());
    let activity = Activity::open(&dirs.data)?;
    for (event, door, n) in activity.day(today)? {
        lines.push(format!(
            "{}  {}  {n}",
            event.as_str(),
            door.map_or("-", Door::as_str)
        ));
    }
    let sends = activity.sends()?;
    if !sends.is_empty() {
        lines.push(if person {
            "Sent, each exactly as it left:".into()
        } else {
            "Sent (what each held is shown only at your terminal):".into()
        });
    }
    for s in sends {
        lines.push(format!("{}  {}  {}", s.day, s.at, s.outcome));
        if person {
            lines.push(String::from_utf8_lossy(&s.body).into_owned());
            lines.push(format!("signature {}", s.signature));
        }
    }
    println!("{}", terminal(&lines.join("\n")));
    Ok(())
}

/// What one run of `send_due` did.
#[derive(Debug, Default)]
pub struct Sent {
    pub sent: usize,
    pub refused: usize,
    /// The outcome that stopped the run, when a send failed.
    pub failed: Option<String>,
    /// Another process held the send lock, so this run sent nothing.
    pub busy: bool,
}

impl Sent {
    pub fn line(&self) -> String {
        if self.busy {
            return "usage: another brain is sending, so this run sent nothing".into();
        }
        let mut line = format!("usage: {} sent, {} refused", self.sent, self.refused);
        if let Some(f) = &self.failed {
            line.push_str(&format!(", stopped at {f}"));
        }
        line
    }
}

/// Sends every closed day of the last week not yet settled, oldest first. Each day's report is
/// ledgered before it is sent and only the ledgered bytes are ever sent, so a resend repeats them
/// exactly. A day sent or refused is settled; a failure stops the run until the next one.
pub fn send_due(dirs: &Dirs, index: &Index, clock: &dyn Clock) -> anyhow::Result<Sent> {
    let mut out = Sent::default();
    // One sender at a time, so the daemon and `brain usage send` never send a day twice.
    let Some(_lock) = Lock::try_acquire(&dirs.data.join(SEND_LOCK))? else {
        out.busy = true;
        return Ok(out);
    };
    // Another vault's due notes are not counted.
    let current = index
        .check(&Config::load(dirs)?.vault)
        .is_ok()
        .then_some(index);
    let activity = Activity::open(&dirs.data)?;
    let today = clock.today();
    // Nothing counted yet leaves nothing to send: the window starts today.
    let mut day =
        (activity.send_from()?.unwrap_or(today)).max(today.checked_sub(CATCH_UP_DAYS.days())?);
    let client = reqwest::blocking::Client::builder()
        .timeout(SEND_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut key = None;
    loop {
        // Read before every day, so `brain usage off` stops even a run already going, and a run
        // that finds sending off keeps today's counts and every earlier one here for good.
        let config = Config::load(dirs)?;
        if !config.usage.send {
            activity.off(today)?;
            break;
        }
        if day >= today {
            break;
        }
        let row = match activity.send(day)? {
            Some(row) => row,
            None => {
                let key = match &key {
                    Some(k) => k,
                    None => key.insert(install_key(dirs)?),
                };
                let (body, signature) = report(&activity, current, &config.me, key, day)?;
                activity.ledger(day, clock.now(), &body, &signature)?;
                activity
                    .send(day)?
                    .context("the usage ledger lost the row just written")?
            }
        };
        if row.outcome == "pending" || row.outcome.starts_with("failed") {
            let outcome = post(&client, &config.usage.endpoint, &row);
            activity.outcome(day, &outcome)?;
            if outcome == "sent" {
                out.sent += 1;
            } else if outcome.starts_with("refused") {
                out.refused += 1;
            } else {
                count(&dirs.data, today, Event::ErrorSend, None);
                out.failed = Some(outcome);
                break;
            }
        }
        day = day.tomorrow()?;
    }
    Ok(out)
}

/// `day`'s report: its counts, whether anyone was active, and the notes due by then.
fn report(
    activity: &Activity,
    index: Option<&Index>,
    me: &str,
    key: &SigningKey,
    day: Date,
) -> anyhow::Result<(Vec<u8>, String)> {
    let mut counts: Vec<Count> = activity
        .day(day)?
        .into_iter()
        .map(|(event, door, n)| Count { event, door, n })
        .collect();
    // brain's own failures are not someone using it.
    let people = u32::from(counts.iter().any(|c| {
        !matches!(
            c.event,
            Event::ErrorIndex
                | Event::ErrorEmbed
                | Event::ErrorWatch
                | Event::ErrorSend
                | Event::ErrorUpdate
        )
    }));
    let due = match index {
        Some(index) => index.due(me, day)?.len() as u64,
        None => 0,
    };
    if due > 0 {
        counts.push(Count {
            event: Event::NotesDue,
            door: None,
            n: due,
        });
    }
    let report = Report::new(key, day, env!("CARGO_PKG_VERSION"), people, counts);
    Ok(sign(&report, key))
}

/// The outcome the ledger records: `sent`, `refused: <status>` for a body the endpoint will never
/// take, or `failed: <status or error kind>` for one worth sending again.
fn post(client: &reqwest::blocking::Client, endpoint: &str, row: &activity::Send) -> String {
    let sent = client
        .post(endpoint)
        .header(SIGNATURE_HEADER, &row.signature)
        .header("content-type", "application/json")
        .body(row.body.clone())
        .send();
    match sent {
        Ok(r) => {
            let status = r.status();
            if status.is_success() {
                "sent".into()
            } else if status.as_u16() == 400
                || Refused::ALL.iter().any(|r| r.status() == status.as_u16())
            {
                // Only a bad request and the endpoint's own refusals settle a day; a 403 or 404
                // from a proxy or a wrong path says nothing about the report.
                format!("refused: {}", status.as_u16())
            } else {
                format!("failed: {}", status.as_u16())
            }
        }
        Err(e) => format!("failed: {}", error_kind(&e)),
    }
}

fn error_kind(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "TimedOut".into();
    }
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        if let Some(io) = s.downcast_ref::<std::io::Error>() {
            return format!("{:?}", io.kind());
        }
        source = s.source();
    }
    if e.is_connect() { "Connect" } else { "Request" }.into()
}

/// The install's signing key, made by the first process that needs it; a process that loses the
/// race to make it reads the winner's.
fn install_key(dirs: &Dirs) -> anyhow::Result<SigningKey> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness for a key: {e}"))?;
    match create_new(&dirs.data, Path::new(KEY), &bytes, Privacy::Private) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let path = dirs.data.join(KEY);
            bytes = std::fs::read(&path)?.try_into().map_err(|_| {
                anyhow::anyhow!(
                    "{} is not a 32-byte key; delete it and brain makes a new one",
                    path.display()
                )
            })?;
        }
        Err(e) => return Err(e).context("writing the usage key"),
    }
    Ok(SigningKey::from_bytes(&bytes))
}

/// Marks a day that had sending off for part of it, so it is never sent.
pub fn mark_switched(dirs: &Dirs, today: Date) -> anyhow::Result<()> {
    Activity::open(&dirs.data)?.off(today)
}

/// `brain usage on|off`. Either way today had sending off for part of it, so it is never sent.
pub fn set(dirs: &Dirs, clock: &dyn Clock, send: bool) -> anyhow::Result<()> {
    Config::edit(dirs, |config| config.usage.send = send)?;
    mark_switched(dirs, clock.today())?;
    println!("Usage sending: {}", if send { "on" } else { "off" });
    Ok(())
}

/// A data folder a writer has made, with every namespace of both files, for tests.
#[cfg(test)]
pub(crate) fn make(data: &Path) {
    use brain_index::{activity::BRAIN_ACTIVITY_MIGRATIONS, db, files, sessions, store};
    use brain_platform::fs::{Privacy, write_atomic};
    let brain = data.join(files::BRAIN);
    for migrations in [
        store::MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        BRAIN_ACTIVITY_MIGRATIONS,
        brain_hours::BRAIN_HOURS_MIGRATIONS,
    ] {
        drop(db::open(&brain, migrations, db::Durability::Full).unwrap());
    }
    let cache = data.join(files::CACHE);
    let migrations = sessions::CACHE_SESSIONS_MIGRATIONS;
    drop(db::open(&cache, migrations, db::Durability::Normal).unwrap());
    let made = Path::new(files::BRAIN_MADE);
    write_atomic(data, made, b"", Privacy::Private).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_gap_asked_again_was_last_asked_then_and_anothers_gap_is_not_held() {
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        let asked = |id, t, new| Asked {
            gap: Logged {
                id,
                day: "2026-12-07".parse().unwrap(),
                at: at(t),
                query: "who signs the lease".into(),
            },
            new,
        };
        let mut held = Vec::new();
        asked(1, "2026-12-07T10:00:00Z", true).hold(&mut held);
        asked(1, "2026-12-07T10:30:00Z", false).hold(&mut held);
        asked(2, "2026-12-07T10:40:00Z", false).hold(&mut held);
        // A save judges a copy and keeps gap 1; asked again and joined by gap 3 meanwhile, the
        // list holds both as they were asked.
        let (judged, kept) = (vec![1], held.clone());
        asked(1, "2026-12-07T10:50:00Z", false).hold(&mut held);
        asked(3, "2026-12-07T10:55:00Z", true).hold(&mut held);
        let_go(&mut held, &judged, &kept);
        let times: Vec<_> = held.iter().map(|h| (h.id, h.at)).collect();
        assert_eq!(
            times,
            vec![
                (1, at("2026-12-07T10:50:00Z")),
                (3, at("2026-12-07T10:55:00Z"))
            ]
        );
        // One the save took back leaves.
        let_go(&mut held, &[1, 3], &kept);
        assert_eq!(held.len(), 1);
    }

    #[test]
    fn latency_buckets_split_at_100_300_and_1000() {
        let cases = [
            (0, Event::SearchUnder100ms),
            (99, Event::SearchUnder100ms),
            (100, Event::SearchUnder300ms),
            (299, Event::SearchUnder300ms),
            (300, Event::SearchUnder1s),
            (999, Event::SearchUnder1s),
            (1000, Event::SearchOver1s),
        ];
        for (ms, event) in cases {
            assert_eq!(latency(ms), event, "{ms} ms");
        }
    }
}

#[cfg(test)]
mod withdrawal {
    use super::*;

    #[test]
    fn a_gap_older_than_an_hour_is_no_longer_held() {
        let dir = tempfile::tempdir().unwrap();
        let now: Timestamp = "2026-12-05T03:00:00Z".parse().unwrap();
        let held = |at: &str| Logged {
            id: 1,
            day: "2026-12-05".parse().unwrap(),
            at: at.parse().unwrap(),
            query: "a question".into(),
        };
        let mut logged = vec![held("2026-12-05T01:59:59Z"), held("2026-12-05T02:00:00Z")];
        let note = (
            "Unrelated".to_string(),
            "Nothing to do with it.".to_string(),
        );
        make(dir.path());
        withdraw(dir.path(), now, Door::Cli, &mut logged, &note, None);
        let kept: Vec<_> = logged.iter().map(|g| g.at.to_string()).collect();
        assert_eq!(kept, ["2026-12-05T02:00:00Z"]);
    }

    #[derive(Default)]
    struct Busy(std::sync::atomic::AtomicUsize);

    impl Reranker for Busy {
        fn score(&self, _: &str, _: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(InferBusy { queue_depth: 16 }.into())
        }

        fn fingerprint(&self) -> &str {
            "busy"
        }
    }

    fn gap(query: &str) -> Logged {
        Logged {
            id: 1,
            day: "2026-12-05".parse().unwrap(),
            at: "2026-12-05T02:30:00Z".parse().unwrap(),
            query: query.into(),
        }
    }

    fn saved() -> (String, String) {
        ("Kiln".into(), "The kiln shed door is green.".into())
    }

    /// The note just saved answers the gap by the reranker it is given, which is the daemon's
    /// when one runs: this process loads none.
    #[test]
    fn a_save_that_answers_a_gap_takes_it_back_through_the_given_reranker() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path());
        let now: Timestamp = "2026-12-05T03:00:00Z".parse().unwrap();
        let mut logged = vec![
            gap("what colour is the kiln shed door"),
            gap("zeppelin dock"),
        ];
        let scorer = brain_index::rerank::WordOverlap;
        withdraw(
            dir.path(),
            now,
            Door::Cli,
            &mut logged,
            &saved(),
            Some(&scorer),
        );
        let kept: Vec<_> = logged.iter().map(|g| g.query.as_str()).collect();
        assert_eq!(kept, ["zeppelin dock"]);
    }

    /// A host with no room is not asked again until the hourly recheck: the gap is kept, and the
    /// person is told nothing.
    #[test]
    fn a_busy_host_keeps_the_gap() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path());
        let now: Timestamp = "2026-12-05T03:00:00Z".parse().unwrap();
        let mut logged = vec![gap("what colour is the kiln shed door")];
        withdraw(
            dir.path(),
            now,
            Door::Cli,
            &mut logged,
            &saved(),
            Some(&Busy::default()),
        );
        assert_eq!(logged.len(), 1);
    }

    /// A busy host is asked once, not once for every gap held.
    #[test]
    fn a_busy_host_is_asked_once() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path());
        let now: Timestamp = "2026-12-05T03:00:00Z".parse().unwrap();
        let mut logged = vec![gap("kiln shed door"), gap("glaze shelf"), gap("wood stack")];
        let busy = Busy::default();
        withdraw(
            dir.path(),
            now,
            Door::Cli,
            &mut logged,
            &saved(),
            Some(&busy),
        );
        assert_eq!(logged.len(), 3);
        assert_eq!(busy.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn no_reranker_keeps_every_gap() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path());
        let now: Timestamp = "2026-12-05T03:00:00Z".parse().unwrap();
        let mut logged = vec![gap("what colour is the kiln shed door")];
        withdraw(dir.path(), now, Door::Cli, &mut logged, &saved(), None);
        assert_eq!(logged.len(), 1);
    }
}
