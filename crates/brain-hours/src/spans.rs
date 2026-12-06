//! Spans of time placed on a client, and a day's minutes per client from them: where spans of
//! several clients overlap, each instant goes to one, so no minute counts twice.

use std::collections::BTreeMap;

use brain_platform::clock::{day_after, week_start};
use jiff::Timestamp;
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

/// The rule that placed a `rules` span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Line,
    Repository,
    Branch,
    Web,
    Title,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Rule::Line => "line",
            Rule::Repository => "repository",
            Rule::Branch => "branch",
            Rule::Web => "web",
            Rule::Title => "title",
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

/// One span as the sweep reads it.
struct Cover {
    start: i64,
    end: i64,
    client: Option<String>,
    out: bool,
    source: Source,
    written: i64,
}

const MINUTE_MS: i64 = 60_000;

fn minutes(ms: i64) -> u32 {
    u32::try_from(ms / MINUTE_MS).unwrap_or(u32::MAX)
}

impl Hours {
    fn week_of(&self, ms: i64) -> i64 {
        let t = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
        week_start(t, &self.tz).as_millisecond()
    }

    /// Whether either end of `start..end` lies in a locked week.
    fn locked(&self, start: i64, end: i64) -> anyhow::Result<bool> {
        let mut weeks = vec![self.week_of(start)];
        weeks.push(self.week_of(end - 1));
        for w in weeks {
            let locked: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM weeks WHERE start_ms = ?1 AND locked_at_ms IS NOT NULL)",
                [w],
                |r| r.get(0),
            )?;
            if locked {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn asked(&self, start: i64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM weeks WHERE start_ms = ?1 AND asked_at_ms IS NOT NULL)",
            [self.week_of(start)],
            |r| r.get(0),
        )?)
    }

    /// Writes `span`, or replaces the one with its key. The client first placed follows a `rules`
    /// rewrite of a `rules` span until its week is asked about, and is kept from then on.
    pub fn put_span(&self, span: &Span) -> anyhow::Result<Put> {
        anyhow::ensure!(span.end_ms > span.start_ms, "a span ends after it starts");
        if !self.is_on()? {
            return Ok(Put::Off);
        }
        if self.locked(span.start_ms, span.end_ms)? {
            return Ok(Put::Locked);
        }
        let before: Option<(Option<String>, String)> = self
            .conn
            .query_row(
                "SELECT first_client, source FROM hour_spans WHERE key = ?1",
                [&span.key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let first = match &before {
            Some((first, source))
                if !(Source::parse(source) == Source::Rules
                    && span.source == Source::Rules
                    && !self.asked(span.start_ms)?) =>
            {
                first.clone()
            }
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
            "INSERT INTO weeks(start_ms, asked_at_ms) VALUES (?1, ?2)
             ON CONFLICT(start_ms) DO UPDATE SET asked_at_ms = excluded.asked_at_ms",
            params![self.week_of(week), at_ms],
        )?;
        Ok(())
    }

    pub fn lock_week(&self, week: i64, at_ms: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO weeks(start_ms, asked_at_ms, locked_at_ms) VALUES (?1, ?2, ?2)
             ON CONFLICT(start_ms) DO UPDATE SET locked_at_ms = excluded.locked_at_ms,
                 asked_at_ms = coalesce(weeks.asked_at_ms, excluded.asked_at_ms)",
            params![self.week_of(week), at_ms],
        )?;
        Ok(())
    }

    /// Minutes per client for the day starting at `day_start_ms`, each instant to the span of the
    /// highest source covering it (the newest among equals); a span moved out wins its instants
    /// for nobody, and an unassigned one only counts where nothing assigned covers it.
    pub fn day_totals(&self, day_start_ms: i64) -> anyhow::Result<Day> {
        let start = day_start_ms;
        let day = Timestamp::from_millisecond(start)?;
        let end = day_after(day, &self.tz).as_millisecond();
        let mut stmt = self.conn.prepare(
            "SELECT start_ms, end_ms, client_id, out, source, written_at_ms FROM hour_spans
             WHERE end_ms > ?1 AND start_ms < ?2",
        )?;
        let covers: Vec<Cover> = stmt
            .query_map([start, end], |r| {
                Ok(Cover {
                    start: r.get::<_, i64>(0)?.max(start),
                    end: r.get::<_, i64>(1)?.min(end),
                    client: r.get(2)?,
                    out: r.get(3)?,
                    source: Source::parse(&r.get::<_, String>(4)?),
                    written: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut edges: Vec<i64> = covers.iter().flat_map(|c| [c.start, c.end]).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut by_client: BTreeMap<String, [i64; 4]> = BTreeMap::new();
        let (mut unassigned, mut active) = (0i64, 0i64);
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
                None if !here.is_empty() => {
                    unassigned += b - a;
                    active += b - a;
                }
                None => {}
            }
        }
        let names: BTreeMap<String, String> = self
            .directory()?
            .clients
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let clients = by_client
            .into_iter()
            .map(|(client_id, ms)| ClientMinutes {
                name: names.get(&client_id).cloned().unwrap_or_default(),
                minutes: minutes(ms.iter().sum()),
                by_source: ms.map(minutes),
                client_id,
            })
            .collect();
        Ok(Day {
            clients,
            unassigned_minutes: minutes(unassigned),
            active_minutes: minutes(active),
        })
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
