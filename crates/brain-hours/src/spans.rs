//! Spans of time placed on a client, and a day's minutes per client from them: where spans of
//! several clients overlap, each instant goes to one, so no minute counts twice.

use std::collections::BTreeMap;

use brain_platform::clock::{day_after, week_start};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{OptionalExtension, params};

use crate::store::Hours;

/// The kind of app a span's time was in front of the person; the app itself is never kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppType {
    Terminal,
    Editor,
    Browser,
    Other,
}

impl AppType {
    pub fn as_str(self) -> &'static str {
        match self {
            AppType::Terminal => "terminal",
            AppType::Editor => "editor",
            AppType::Browser => "browser",
            AppType::Other => "other",
        }
    }

    /// A kind by its name; any other name is `Other`.
    pub fn parse(s: &str) -> AppType {
        [AppType::Terminal, AppType::Editor, AppType::Browser]
            .into_iter()
            .find(|k| k.as_str() == s)
            .unwrap_or(AppType::Other)
    }
}

/// Who placed a span, lowest first: where spans of two clients overlap, the higher source wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Rules,
    Model,
    Import,
    Person,
}

impl Source {
    const ALL: [Source; 4] = [Source::Rules, Source::Model, Source::Person, Source::Import];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Rules => "rules",
            Source::Model => "model",
            Source::Person => "person",
            Source::Import => "import",
        }
    }

    fn parse(s: &str) -> Source {
        Source::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .unwrap_or(Source::Rules)
    }

    /// Its place in `ClientMinutes::by_source`: rules, model, person, import.
    fn slot(self) -> usize {
        Source::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// The rule that placed a `rules` span, in the order they decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Line,
    Repository,
    Branch,
    Web,
    Title,
    App,
}

impl Rule {
    const ALL: [Rule; 6] = [
        Rule::Line,
        Rule::Repository,
        Rule::Branch,
        Rule::Web,
        Rule::Title,
        Rule::App,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Rule::Line => "line",
            Rule::Repository => "repository",
            Rule::Branch => "branch",
            Rule::Web => "web",
            Rule::Title => "title",
            Rule::App => "app",
        }
    }

    /// Whether this rule may place a span of `app_type`: a quote and what was typed place only a
    /// terminal or an editor, the app never places either, and the rest place any kind.
    pub fn places(self, app_type: AppType) -> bool {
        let at_keys = matches!(app_type, AppType::Terminal | AppType::Editor);
        match self {
            Rule::Line | Rule::Repository | Rule::Branch => at_keys,
            Rule::App => !at_keys,
            Rule::Web | Rule::Title => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub key: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// `None` and not `out` is unassigned.
    pub client_id: Option<String>,
    pub project_id: Option<String>,
    /// Moved out of the count by the person.
    pub out: bool,
    pub app_type: AppType,
    pub source: Source,
    pub rule: Option<Rule>,
    pub written_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    Written,
    Replaced,
    /// The span there stands: this reading had less to go by than the one that placed it.
    Kept,
    /// Its week is locked: the person said it was right.
    Locked,
    /// Hours are off.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientMinutes {
    pub client_id: String,
    pub name: String,
    pub minutes: u32,
    /// Minutes by source: rules, model, person, import.
    pub by_source: [u32; 4],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Day {
    pub clients: Vec<ClientMinutes>,
    pub unassigned_minutes: u32,
    /// Minutes any span not moved out covers.
    pub active_minutes: u32,
}

/// Time nothing placed, for the person to place: when, and the kind of app in front of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub start_ms: i64,
    pub end_ms: i64,
    pub app_type: AppType,
}

/// How right the machine was over a week, in minutes: of the time it saw, what it placed, what of
/// that now stands with another client or with none, and what it left unassigned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Accuracy {
    pub attributed_minutes: u32,
    pub moved_minutes: u32,
    pub unassigned_minutes: u32,
    pub active_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Week {
    /// Its Monday at 04:00.
    pub start_ms: i64,
    /// Its seven days, each by its start.
    pub days: Vec<(i64, Day)>,
    /// The person said it was right.
    pub reviewed: bool,
    pub accuracy: Accuracy,
    pub unassigned: Vec<Stretch>,
}

/// One span as the sweep reads it.
struct Cover {
    start: i64,
    end: i64,
    client: Option<String>,
    first: Option<String>,
    out: bool,
    source: Source,
    written: i64,
    app_type: AppType,
}

/// What a day's sweep counted. The machine's time is in milliseconds, as `Accuracy` names it:
/// attributed, moved, unassigned, active.
struct Swept {
    day: Day,
    stretches: Vec<Stretch>,
    machine: [i64; 4],
}

/// Adds a stretch, as one with the last when it follows it at once in the same kind of app.
fn join(stretches: &mut Vec<Stretch>, next: Stretch) {
    match stretches.last_mut() {
        Some(last) if last.end_ms == next.start_ms && last.app_type == next.app_type => {
            last.end_ms = next.end_ms;
        }
        _ => stretches.push(next),
    }
}

const MINUTE_MS: i64 = 60_000;

/// The settings key of the reviewed week the person is asked to open again.
const REOPEN: &str = "reopen";

fn minutes(ms: i64) -> u32 {
    u32::try_from(ms / MINUTE_MS).unwrap_or(u32::MAX)
}

impl Hours {
    fn week_of(&self, ms: i64) -> i64 {
        let t = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
        week_start(t, &self.tz).as_millisecond()
    }

    /// The week `ms` is in as its row is kept: by its Monday's date, which a change of time zone
    /// leaves alone where the instant of Monday 04:00 moves.
    fn week_key(&self, ms: i64) -> String {
        let start = Timestamp::from_millisecond(self.week_of(ms)).unwrap_or(Timestamp::UNIX_EPOCH);
        start.to_zoned(self.tz.clone()).date().to_string()
    }

    /// Whether any of `start..end` lies in a locked week. Mondays compare as their dates do.
    pub(crate) fn locked(&self, start: i64, end: i64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM weeks
                 WHERE monday BETWEEN ?1 AND ?2 AND locked_at_ms IS NOT NULL)",
            [self.week_key(start), self.week_key(end - 1)],
            |r| r.get(0),
        )?)
    }

    fn works_for(&self, client: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM clients WHERE id = ?1 AND active)",
            [client],
            |r| r.get(0),
        )?)
    }

    fn asked(&self, start: i64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM weeks WHERE monday = ?1 AND asked_at_ms IS NOT NULL)",
            [self.week_key(start)],
            |r| r.get(0),
        )?)
    }

    /// Writes `span`, or replaces the one with its key. Between two `rules` spans, the client
    /// first placed follows the rewrite until its week is asked about and is kept from then on,
    /// and a rewrite decided by a rule further down the order than the one that placed the span,
    /// or by none, leaves it: what placed it may be gone (a session no longer kept), and that is
    /// not a reason against its client. A client removed or no longer worked for holds nothing,
    /// nor does a span the app rule placed once its app is a terminal or an editor.
    pub fn put_span(&self, span: &Span) -> anyhow::Result<Put> {
        anyhow::ensure!(span.end_ms > span.start_ms, "a span ends after it starts");
        if !self.is_on()? {
            return Ok(Put::Off);
        }
        if self.locked(span.start_ms, span.end_ms)? {
            return Ok(Put::Locked);
        }
        type Before = (Option<String>, String, Option<String>, Option<String>);
        let before: Option<Before> = self
            .conn
            .query_row(
                "SELECT first_client, source, client_id, rule FROM hour_spans WHERE key = ?1",
                [&span.key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let rules_again = span.source == Source::Rules
            && matches!(&before, Some((_, source, ..)) if Source::parse(source) == Source::Rules);
        if rules_again
            && let Some((_, _, Some(client), Some(rule))) = &before
            && let Some(placed_by) = Rule::ALL.into_iter().find(|r| r.as_str() == rule)
            && span.rule.is_none_or(|rule| rule > placed_by)
            // The app rule's inputs, the capture and the sign, are there for every reading, so
            // its span goes once the app is a kind it never places; what was typed may be gone.
            && (placed_by != Rule::App || placed_by.places(span.app_type))
            && self.works_for(client)?
        {
            return Ok(Put::Kept);
        }
        let first = match &before {
            Some((first, ..)) if !(rules_again && !self.asked(span.start_ms)?) => first.clone(),
            _ => span.client_id.clone(),
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO hour_spans(key, start_ms, end_ms, client_id, project_id, out,
                 app_type, source, rule, first_client, written_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                span.key,
                span.start_ms,
                span.end_ms,
                span.client_id,
                span.project_id,
                span.out,
                span.app_type.as_str(),
                span.source.as_str(),
                span.rule.map(Rule::as_str),
                first,
                span.written_at_ms,
            ],
        )?;
        Ok(if before.is_some() {
            Put::Replaced
        } else {
            Put::Written
        })
    }

    pub fn first_client(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT first_client FROM hour_spans WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn week_asked(&self, week: i64, at_ms: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO weeks(monday, asked_at_ms) VALUES (?1, ?2)
             ON CONFLICT(monday) DO UPDATE SET asked_at_ms = excluded.asked_at_ms",
            params![self.week_key(week), at_ms],
        )?;
        Ok(())
    }

    pub fn lock_week(&self, week: i64, at_ms: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES (?1, ?2, ?2)
             ON CONFLICT(monday) DO UPDATE SET locked_at_ms = excluded.locked_at_ms,
                 asked_at_ms = coalesce(weeks.asked_at_ms, excluded.asked_at_ms)",
            params![self.week_key(week), at_ms],
        )?;
        Ok(())
    }

    /// Minutes per client for the day starting at `day_start_ms`, each instant to the span of the
    /// highest source covering it (the newest among equals); a span moved out wins its instants
    /// for nobody, and an unassigned one only counts where nothing assigned covers it.
    pub fn day_totals(&self, day_start_ms: i64) -> anyhow::Result<Day> {
        Ok(self.sweep(day_start_ms)?.day)
    }

    /// The week `at_ms` is in: its days, the stretches nothing placed, and how right the machine
    /// was, which is its own spans (rules and model, by the client each first placed) against
    /// what stands at each instant.
    pub fn week(&self, at_ms: i64) -> anyhow::Result<Week> {
        let start_ms = self.week_of(at_ms);
        let mut week = Week {
            start_ms,
            days: Vec::new(),
            reviewed: self.locked(start_ms, start_ms + 1)?,
            accuracy: Accuracy::default(),
            unassigned: Vec::new(),
        };
        let mut machine = [0i64; 4];
        let mut day = Timestamp::from_millisecond(start_ms)?;
        for _ in 0..7 {
            let swept = self.sweep(day.as_millisecond())?;
            week.days.push((day.as_millisecond(), swept.day));
            for stretch in swept.stretches {
                join(&mut week.unassigned, stretch);
            }
            for (sum, ms) in machine.iter_mut().zip(swept.machine) {
                *sum += ms;
            }
            day = day_after(day, &self.tz);
        }
        let [attributed, moved, unassigned, active] = machine.map(minutes);
        week.accuracy = Accuracy {
            attributed_minutes: attributed,
            moved_minutes: moved,
            unassigned_minutes: unassigned,
            active_minutes: active,
        };
        Ok(week)
    }

    fn sweep(&self, day_start_ms: i64) -> anyhow::Result<Swept> {
        let start = day_start_ms;
        let day = Timestamp::from_millisecond(start)?;
        let end = day_after(day, &self.tz).as_millisecond();
        let names: BTreeMap<String, String> = self
            .directory()?
            .clients
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let mut stmt = self.conn.prepare(
            "SELECT start_ms, end_ms, client_id, out, source, written_at_ms, first_client, app_type
             FROM hour_spans
             WHERE end_ms > ?1 AND start_ms < ?2",
        )?;
        let covers: Vec<Cover> = stmt
            .query_map([start, end], |r| {
                Ok(Cover {
                    start: r.get::<_, i64>(0)?.max(start),
                    end: r.get::<_, i64>(1)?.min(end),
                    // Time on a client since removed is nobody's.
                    client: r
                        .get::<_, Option<String>>(2)?
                        .filter(|id| names.contains_key(id)),
                    out: r.get(3)?,
                    source: Source::parse(&r.get::<_, String>(4)?),
                    written: r.get(5)?,
                    first: r.get(6)?,
                    app_type: AppType::parse(&r.get::<_, String>(7)?),
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut edges: Vec<i64> = covers.iter().flat_map(|c| [c.start, c.end]).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut by_client: BTreeMap<String, [i64; 4]> = BTreeMap::new();
        let (mut unassigned, mut active) = (0i64, 0i64);
        let mut stretches = Vec::new();
        let mut machine = [0i64; 4];
        for pair in edges.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let here: Vec<&Cover> = covers
                .iter()
                .filter(|c| c.start <= a && c.end >= b)
                .collect();
            let winner = here
                .iter()
                .filter(|c| c.out || c.client.is_some())
                .max_by_key(|c| (c.source, c.written));
            match winner {
                Some(c) if c.out => {}
                Some(c) => {
                    let client = c.client.clone().unwrap_or_default();
                    by_client.entry(client).or_default()[c.source.slot()] += b - a;
                    active += b - a;
                }
                None => {
                    if let Some(newest) = here.iter().max_by_key(|c| c.written) {
                        unassigned += b - a;
                        active += b - a;
                        let stretch = Stretch {
                            start_ms: a,
                            end_ms: b,
                            app_type: newest.app_type,
                        };
                        join(&mut stretches, stretch);
                    }
                }
            }
            let own = here
                .iter()
                .filter(|c| matches!(c.source, Source::Rules | Source::Model))
                .max_by_key(|c| (c.source, c.written));
            if let Some(own) = own {
                let [attributed, moved, unplaced, seen] = &mut machine;
                *seen += b - a;
                match &own.first {
                    None => *unplaced += b - a,
                    Some(first) => {
                        *attributed += b - a;
                        let stands = winner.filter(|c| !c.out).and_then(|c| c.client.as_ref());
                        if stands != Some(first) {
                            *moved += b - a;
                        }
                    }
                }
            }
        }
        let clients = by_client
            .into_iter()
            .map(|(client_id, ms)| ClientMinutes {
                name: names.get(&client_id).cloned().unwrap_or_default(),
                minutes: minutes(ms.iter().sum()),
                by_source: ms.map(minutes),
                client_id,
            })
            .collect();
        Ok(Swept {
            day: Day {
                clients,
                unassigned_minutes: minutes(unassigned),
                active_minutes: minutes(active),
            },
            stretches,
            machine,
        })
    }

    /// The person's own placing of `start..end`: on a client, or out of the count with none.
    pub fn move_range(
        &self,
        start_ms: i64,
        end_ms: i64,
        client: Option<&str>,
        now_ms: i64,
    ) -> anyhow::Result<Put> {
        if let Some(id) = client {
            self.known_client(id)?;
        }
        self.put_span(&Span {
            key: format!("person:{start_ms}:{end_ms}"),
            start_ms,
            end_ms,
            client_id: client.map(String::from),
            project_id: None,
            out: client.is_none(),
            app_type: AppType::Other,
            source: Source::Person,
            rule: None,
            written_at_ms: now_ms,
        })
    }

    /// Asks for the reviewed week `at_ms` is in to be opened again, which only the person's yes
    /// in a window does. `false` when the week is not reviewed, so there is nothing to ask.
    pub fn reopen_ask(&self, at_ms: i64) -> anyhow::Result<bool> {
        if !self.locked(at_ms, at_ms + 1)? {
            return Ok(false);
        }
        self.set_setting(REOPEN, Some(&self.week_key(at_ms)))?;
        Ok(true)
    }

    /// The week waiting for the person's answer, by its Monday.
    pub fn reopen_waiting(&self) -> anyhow::Result<Option<Date>> {
        Ok(self.setting(REOPEN)?.and_then(|monday| monday.parse().ok()))
    }

    /// The person's answer about `week`, the one their window named: a yes opens it, and
    /// either way it waits no more. A week asked for since still waits for its own window.
    pub fn reopen_answer(&self, week: Date, yes: bool) -> anyhow::Result<()> {
        let week = week.to_string();
        if yes {
            self.conn.execute(
                "UPDATE weeks SET locked_at_ms = NULL WHERE monday = ?1",
                [&week],
            )?;
        }
        if self.setting(REOPEN)?.as_deref() == Some(&week) {
            self.set_setting(REOPEN, None)?;
        }
        Ok(())
    }

    /// Takes `start..end` out of every span in an unlocked week: a span inside goes, one across an
    /// edge is cut back to it, and one around the range keeps both sides, the later under its key
    /// with `:after`.
    pub fn drop_unlocked(&self, start: i64, end: i64) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let rows: Vec<(String, i64, i64)> = tx
            .prepare(
                "SELECT key, start_ms, end_ms FROM hour_spans WHERE end_ms > ?1 AND start_ms < ?2",
            )?
            .query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (key, s, e) in rows {
            if self.locked(s, e)? {
                continue;
            }
            if s < start && e > end {
                tx.execute(
                    "INSERT OR REPLACE INTO hour_spans(key, start_ms, end_ms, client_id, project_id,
                         out, app_type, source, rule, first_client, written_at_ms)
                     SELECT key || ':after', ?2, end_ms, client_id, project_id, out, app_type,
                         source, rule, first_client, written_at_ms
                     FROM hour_spans WHERE key = ?1",
                    params![key, end],
                )?;
            }
            if s >= start && e <= end {
                tx.execute("DELETE FROM hour_spans WHERE key = ?1", [&key])?;
            } else if s < start {
                tx.execute(
                    "UPDATE hour_spans SET end_ms = ?2 WHERE key = ?1",
                    params![key, start],
                )?;
            } else {
                tx.execute(
                    "UPDATE hour_spans SET start_ms = ?2 WHERE key = ?1",
                    params![key, end],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
