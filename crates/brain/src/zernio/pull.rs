//! A week of the person's posts and their numbers, as one note, `feeds/zernio/<year>-W<week>.md`.
//! Posts booked through Zernio and posts published natively (in the platform's own app) are both
//! read, merged by post id, and each row says which it is. Only the accounts the person ticked
//! are read. A number Zernio did not give is written as no data and one it is still collecting as
//! pending, never as zero. A post that did not go out (a draft, a failure, one cancelled) is a row
//! that says so, never one that looks published. The same week again makes the same path, so a
//! second pull brings that note up to date instead of adding one; how it is written is in `note`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::client::{
    Account, Answer, Client, Error, Numbers, PlatformNumbers, Post, Target, redact,
};
use super::note;
use crate::import::provider::Rendered;

/// The platforms brain reads; every other target of a post is left out.
const PLATFORMS: &[&str] = &["instagram", "youtube"];
/// How much of a post's text the note shows.
const EXCERPT: usize = 60;
/// The most of Zernio's own words on why there is no data that a note shows.
const REASON_SHOWN: usize = 100;
/// What a pull says when Zernio answered 429 twice and the numbers loop stopped.
pub(super) const BUSY: &str = "Zernio is busy; try again later to read the rest.";

/// Monday to Sunday, in the person's time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Week {
    pub monday: Date,
}

impl Week {
    pub(crate) fn of(day: Date) -> Week {
        let back = i64::from(day.weekday().to_monday_zero_offset());
        Week {
            monday: day.checked_sub(back.days()).unwrap_or(day),
        }
    }

    /// The week before the one `today` is in: the last whole week.
    pub(crate) fn last(today: Date) -> Week {
        Week::of(today.checked_sub(7.days()).unwrap_or(today))
    }

    /// As `2026-W51`.
    pub(crate) fn label(&self) -> String {
        let iso = self.monday.iso_week_date();
        format!("{}-W{:02}", iso.year(), iso.week())
    }

    pub(super) fn sunday(&self) -> Date {
        self.monday.checked_add(6.days()).unwrap_or(self.monday)
    }

    fn holds(&self, at: Timestamp, tz: &TimeZone) -> bool {
        let day = at.to_zoned(tz.clone()).date();
        day >= self.monday && day <= self.sunday()
    }
}

/// Where a post came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// Booked through Zernio.
    Booked,
    /// Published in the platform's own app; Zernio's sync stored it.
    Native,
}

impl Origin {
    pub(super) fn word(self) -> &'static str {
        match self {
            Origin::Booked => "booked",
            Origin::Native => "native",
        }
    }
}

/// What brain has of one post on one platform.
#[derive(Debug, PartialEq)]
pub(crate) enum Got {
    Numbers(Numbers),
    Pending,
    NoData(Option<String>),
    /// Its slot is still ahead.
    NotYet,
    /// Not asked: the quota ran out, or Zernio stayed busy, first.
    NotRead,
    Failed(String),
    /// Zernio says the post did not go out on this platform.
    PostFailed,
    /// Not out on this platform for another reason Zernio gives, in a word or two: a draft,
    /// cancelled, awaiting approval, still going out.
    NotOut(&'static str),
}

#[derive(Debug)]
pub(crate) struct Row {
    pub post: String,
    pub at: Timestamp,
    pub platform: String,
    pub account: String,
    pub origin: Origin,
    pub excerpt: String,
    pub got: Got,
}

pub(crate) struct Ask<'a> {
    pub client: Client<'a>,
    /// The account ids the person ticked.
    pub chosen: &'a [String],
    pub week: Week,
    pub now: Timestamp,
    pub tz: &'a TimeZone,
    pub me: &'a str,
}

/// What a pull made: the note, or none when Zernio could not be read, and what to tell the person.
#[derive(Debug)]
pub(crate) struct Pulled {
    pub note: Option<Rendered>,
    pub lines: Vec<String>,
    pub rows: Vec<Row>,
    /// Every ticked account was there and every post that went out was asked about. A note from a
    /// pull that is not complete never replaces one with more numbers.
    pub complete: bool,
    /// How many rows hold numbers.
    pub read: usize,
}

/// One post of the week, from either list, with its targets on ticked accounts.
struct Item {
    id: String,
    at: Timestamp,
    content: Option<String>,
    origin: Origin,
    targets: Vec<Slot>,
}

/// One platform and account a post is on, and whether it went out there.
struct Slot {
    platform: String,
    account: String,
    out: Out,
}

/// Whether a post went out on one platform, from its own status and the post's.
#[derive(Clone, Copy, PartialEq)]
enum Out {
    Yes,
    Failed,
    Not(&'static str),
}

fn out_of(post: &Post, t: &Target) -> Out {
    let low = |s: &Option<String>| s.as_deref().map(str::to_ascii_lowercase);
    let not_yet = |post: Option<&str>| match post {
        Some("draft") => Out::Not("draft"),
        Some("pending_approval") => Out::Not("awaiting approval"),
        Some("cancelled") => Out::Not("cancelled"),
        _ => Out::Not("not out yet"),
    };
    let post_status = low(&post.status);
    match low(&t.status).as_deref() {
        Some("published") => Out::Yes,
        Some("failed") => Out::Failed,
        Some("cancelled") => Out::Not("cancelled"),
        Some(_) => not_yet(post_status.as_deref()),
        // A target with no status of its own goes by the post's; with neither, as before, out.
        None => match post_status.as_deref() {
            None | Some("published" | "partial") => Out::Yes,
            Some("failed") => Out::Failed,
            other => not_yet(other),
        },
    }
}

/// When a booked post goes in a week: its slot, else when it went out. A post published at once
/// can have no slot, only `publishedAt`, on the post or on each platform.
fn time_of(post: &Post) -> Option<Timestamp> {
    let parse = |s: &Option<String>| s.as_deref().and_then(|s| s.parse::<Timestamp>().ok());
    parse(&post.scheduled_for)
        .or_else(|| parse(&post.published_at))
        .or_else(|| {
            post.platforms
                .iter()
                .filter_map(|t| parse(&t.published_at))
                .min()
        })
}

/// `text` safe in one table cell, and never read as a link: a `|` would end the cell and `[[`
/// would open a wikilink in brain's notes.
pub(super) fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
        .replace("[[", "[")
        .replace("]]", "]")
}

fn excerpt(text: Option<&str>) -> String {
    let line = cell(text.unwrap_or_default());
    if line.is_empty() {
        return "(no text)".into();
    }
    let cut: String = line.chars().take(EXCERPT).collect();
    if cut.len() < line.len() {
        format!("{cut}...")
    } else {
        cut
    }
}

pub(super) fn shown(n: Option<f64>) -> String {
    match n {
        None => "no data".into(),
        Some(n) if n.fract() == 0.0 => format!("{n:.0}"),
        Some(n) => format!("{n:.1}"),
    }
}

fn read_platform(p: &str) -> bool {
    PLATFORMS.iter().any(|r| p.eq_ignore_ascii_case(r))
}

/// The entry of `platforms` for this platform and account; one with no account named does too.
fn entry_for<'p>(
    platforms: &'p [PlatformNumbers],
    platform: &str,
    account: &str,
) -> Option<&'p PlatformNumbers> {
    platforms.iter().find(|p| {
        p.platform.eq_ignore_ascii_case(platform)
            && p.account.as_ref().is_none_or(|a| a.id() == account)
    })
}

fn got_from(entry: Option<&PlatformNumbers>, hide: &dyn Fn(&str) -> String) -> Got {
    let Some(e) = entry else {
        return Got::NoData(None);
    };
    let is =
        |v: &Option<String>, word: &str| v.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(word));
    if is(&e.status, "failed") {
        return Got::PostFailed;
    }
    // A platform still syncing can answer zeros it has not counted yet: those are pending, not
    // numbers, so the sync state is read first.
    if is(&e.sync_status, "pending") {
        return Got::Pending;
    }
    let numbers = e.analytics.as_ref().map(Numbers::from).unwrap_or_default();
    if !numbers.is_empty() {
        return Got::Numbers(numbers);
    }
    let why = e.error.as_deref().or(e.sync_status.as_deref());
    Got::NoData(why.map(|w| short(&hide(w))))
}

/// `text` on one line, cut to at most `REASON_SHOWN` characters.
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= REASON_SHOWN {
        return line;
    }
    let cut: String = line.chars().take(REASON_SHOWN - 3).collect();
    format!("{}...", cut.trim_end())
}

/// A pull that stops with nothing written, saying why.
fn stop(line: String) -> anyhow::Result<Pulled> {
    Ok(Pulled {
        note: None,
        lines: vec![line],
        rows: Vec::new(),
        complete: false,
        read: 0,
    })
}

/// `$answer` as its value, or the pull stopped with the line for a quota or a sync not ready.
macro_rules! ready {
    ($answer:expr, $quota:expr) => {
        match $answer {
            Answer::Ready(v) => v,
            Answer::Quota(at) => return stop($quota(&at)),
            Answer::Pending => return stop("Zernio is still getting ready; try again soon.".into()),
            Answer::Failed => {
                return stop("Zernio answered that it could not; try again later.".into())
            }
        }
    };
}

/// What stopped the numbers loop before the end, if anything.
pub(super) struct Cut {
    pub quota: Option<String>,
    pub busy: bool,
}

pub(crate) fn pull(ask: &Ask) -> anyhow::Result<Pulled> {
    let key = ask.client.key;
    let hide = |s: &str| redact(s, key);
    let fail = |e: super::client::Error| anyhow::anyhow!(hide(&e.to_string()));
    let quota = |at: &str| format!("Zernio's quota is used up; try again after {}.", hide(at));
    let seen_accounts = ready!(ask.client.accounts().map_err(fail)?, quota);
    // A ticked account Zernio no longer shows is named, never dropped without a word.
    let missing: Vec<String> = ask
        .chosen
        .iter()
        .filter(|id| !seen_accounts.iter().any(|a| &a.id == *id))
        .cloned()
        .collect();
    let accounts: Vec<Account> = seen_accounts
        .into_iter()
        .filter(|a| ask.chosen.contains(&a.id))
        .collect();
    let names: BTreeMap<&str, String> = accounts
        .iter()
        .map(|a| (a.id.as_str(), cell(&a.name())))
        .collect();
    let posts = ready!(ask.client.posts().map_err(fail)?, quota);
    let mut items: Vec<Item> = Vec::new();
    let mut no_slot = 0;
    // The booked posts that got a row and their platform ids, so the native copy of one is not a
    // second row. A booked post with no row here does not hide its native copy.
    let mut booked: BTreeSet<String> = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for post in &posts {
        let targets: Vec<Slot> = post
            .platforms
            .iter()
            .filter(|t| read_platform(&t.platform))
            .filter_map(|t| {
                let id = t.account.as_ref()?.id();
                names.contains_key(id).then(|| Slot {
                    platform: t.platform.to_lowercase(),
                    account: id.to_string(),
                    out: out_of(post, t),
                })
            })
            .filter(|t| seen.insert((post.id.clone(), t.platform.clone(), t.account.clone())))
            .collect();
        if targets.is_empty() {
            continue;
        }
        match time_of(post) {
            Some(at) if ask.week.holds(at, ask.tz) => {
                booked.insert(post.id.clone());
                booked.extend(
                    post.platforms
                        .iter()
                        .filter_map(|t| t.platform_post_id.clone()),
                );
                items.push(Item {
                    id: post.id.clone(),
                    at,
                    content: post.content.clone(),
                    origin: Origin::Booked,
                    targets,
                });
            }
            Some(_) => {}
            // A draft with no time is in no week and was never out: nothing to say of it.
            None if targets.iter().any(|t| t.out != Out::Yes) => {}
            None => no_slot += 1,
        }
    }
    let mut undated = 0;
    for account in accounts.iter().filter(|a| read_platform(&a.platform)) {
        for post in ready!(ask.client.external_posts(&account.id).map_err(fail)?, quota) {
            let is_booked = booked.contains(&post.id)
                || post
                    .platform_post_id
                    .as_ref()
                    .is_some_and(|p| booked.contains(p));
            if is_booked
                || !read_platform(&post.platform)
                || !seen.insert((post.id.clone(), String::new(), account.id.clone()))
            {
                continue;
            }
            let Some(at) = post
                .published_at
                .as_deref()
                .and_then(|s| s.parse::<Timestamp>().ok())
            else {
                undated += 1;
                continue;
            };
            if ask.week.holds(at, ask.tz) {
                items.push(Item {
                    id: post.id,
                    at,
                    content: post.content,
                    origin: Origin::Native,
                    targets: vec![Slot {
                        platform: post.platform.to_lowercase(),
                        account: account.id.clone(),
                        out: Out::Yes,
                    }],
                });
            }
        }
    }
    items.sort_by(|a, b| a.at.cmp(&b.at).then(a.id.cmp(&b.id)));
    let mut rows = Vec::new();
    let mut cut = Cut {
        quota: None,
        busy: false,
    };
    for item in &items {
        let asked = item.at <= ask.now && item.targets.iter().any(|t| t.out == Out::Yes);
        let fetched = if !asked {
            Ok(None)
        } else if cut.quota.is_some() || cut.busy {
            Ok(Some(Answer::Quota(String::new())))
        } else {
            match ask.client.analytics(&item.id) {
                Ok(Answer::Quota(when)) => {
                    cut.quota = Some(when);
                    Ok(Some(Answer::Quota(String::new())))
                }
                Ok(a) => Ok(Some(a)),
                // Zernio answered 429 twice in a row: asking more would only meet a third.
                Err(Error::Busy) => {
                    cut.busy = true;
                    Ok(Some(Answer::Quota(String::new())))
                }
                Err(e) => Err(hide(&e.to_string())),
            }
        };
        for t in &item.targets {
            let got = match (t.out, &fetched) {
                (Out::Failed, _) => Got::PostFailed,
                (Out::Not(word), _) => Got::NotOut(word),
                (Out::Yes, Err(why)) => Got::Failed(why.clone()),
                (Out::Yes, Ok(None)) => Got::NotYet,
                (Out::Yes, Ok(Some(Answer::Pending))) => Got::Pending,
                (Out::Yes, Ok(Some(Answer::Failed))) => Got::PostFailed,
                (Out::Yes, Ok(Some(Answer::Quota(_)))) => Got::NotRead,
                (Out::Yes, Ok(Some(Answer::Ready(p)))) => {
                    got_from(entry_for(p, &t.platform, &t.account), &hide)
                }
            };
            rows.push(Row {
                post: item.id.clone(),
                at: item.at,
                platform: t.platform.clone(),
                account: names[t.account.as_str()].clone(),
                origin: item.origin,
                // Before the cut, so no part of a key is left either.
                excerpt: excerpt(item.content.as_deref().map(hide).as_deref()),
                got,
            });
        }
    }
    let label = ask.week.label();
    let mut lines = vec![format!("Zernio, week {label}: {} posts read.", rows.len())];
    if let Some(at) = &cut.quota {
        lines.push(quota(at));
    }
    if cut.busy {
        lines.push(BUSY.to_string());
    }
    if !missing.is_empty() {
        lines.push(note::missing_line(&missing));
    }
    if no_slot > 0 {
        lines.push(format!(
            "{no_slot} booked posts have no time in Zernio, so they are in no week's note."
        ));
    }
    if undated > 0 {
        lines.push(note::undated_line(undated));
    }
    let complete = cut.quota.is_none()
        && !cut.busy
        && missing.is_empty()
        && !rows.iter().any(|r| matches!(r.got, Got::Failed(_)));
    let read = rows
        .iter()
        .filter(|r| matches!(r.got, Got::Numbers(_)))
        .count();
    let text = note::render(&note::Parts {
        ask,
        accounts: &accounts,
        rows: &rows,
        missing: &missing,
        no_slot,
        undated,
        cut: &cut,
        complete,
        read,
    })?;
    Ok(Pulled {
        note: Some(Rendered {
            rel: PathBuf::from("feeds")
                .join("zernio")
                .join(format!("{label}.md")),
            text: hide(&text),
        }),
        lines: lines.iter().map(|l| hide(l)).collect(),
        rows,
        complete,
        read,
    })
}
