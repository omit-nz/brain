//! A week of the person's posts and their numbers, as one note, `feeds/zernio/<year>-W<week>.md`.
//! Posts booked through Zernio and posts published natively (in the platform's own app) are both
//! read, merged by post id, and each row says which it is. Only the accounts the person ticked
//! are read. A number Zernio did not give is written as no data and one it is still collecting as
//! pending, never as zero. The same week again makes the same path, so a second pull brings that
//! note up to date instead of adding one; a note the person has written in is left as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::client::{Account, Answer, Client, Numbers, PlatformNumbers, redact};
use crate::import::provider::{Rendered, id_of, note};

/// The platforms brain reads; every other target of a post is left out.
const PLATFORMS: &[&str] = &["instagram", "youtube"];
/// How much of a post's text the note shows.
const EXCERPT: usize = 60;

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

    fn sunday(&self) -> Date {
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
    fn word(self) -> &'static str {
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
    /// Not asked: the quota ran out first.
    NotRead,
    Failed(String),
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
}

/// One post of the week, from either list, with its targets on ticked accounts.
struct Item {
    id: String,
    at: Timestamp,
    content: Option<String>,
    origin: Origin,
    targets: Vec<(String, String)>,
}

fn excerpt(text: Option<&str>) -> String {
    let line = text
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/");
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

fn shown(n: Option<f64>) -> String {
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

fn got_from(entry: Option<&PlatformNumbers>) -> Got {
    let Some(e) = entry else {
        return Got::NoData(None);
    };
    let numbers = e.analytics.as_ref().map(Numbers::from).unwrap_or_default();
    if !numbers.is_empty() {
        return Got::Numbers(numbers);
    }
    // A 200 whose platform says it is still collecting is pending, not no data.
    if e.status
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("pending"))
    {
        return Got::Pending;
    }
    Got::NoData(e.error.clone().or_else(|| e.status.clone()))
}

/// A pull that stops with nothing written, saying why.
fn stop(line: String) -> anyhow::Result<Pulled> {
    Ok(Pulled {
        note: None,
        lines: vec![line],
        rows: Vec::new(),
    })
}

/// `$answer` as its value, or the pull stopped with the line for a quota or a sync not ready.
macro_rules! ready {
    ($answer:expr, $quota:expr) => {
        match $answer {
            Answer::Ready(v) => v,
            Answer::Quota(at) => return stop($quota(&at)),
            Answer::Pending => return stop("Zernio is still getting ready; try again soon.".into()),
        }
    };
}

pub(crate) fn pull(ask: &Ask) -> anyhow::Result<Pulled> {
    let key = ask.client.key;
    let hide = |s: &str| redact(s, key);
    let fail = |e: super::client::Error| anyhow::anyhow!(hide(&e.to_string()));
    let quota = |at: &str| format!("Zernio's quota is used up; try again after {}.", hide(at));
    let accounts: Vec<Account> = ready!(ask.client.accounts().map_err(fail)?, quota)
        .into_iter()
        .filter(|a| ask.chosen.contains(&a.id))
        .collect();
    let names: BTreeMap<&str, String> = accounts
        .iter()
        .map(|a| {
            let name = a.username.as_ref().map(|u| format!("@{u}"));
            let name = name.or(a.display_name.clone()).unwrap_or(a.id.clone());
            (a.id.as_str(), name)
        })
        .collect();
    let posts = ready!(ask.client.posts().map_err(fail)?, quota);
    let mut items: Vec<Item> = Vec::new();
    let mut no_slot = 0;
    // What the booked list holds, so a native copy of a booked post is not a second row.
    let mut booked: BTreeSet<String> = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for post in &posts {
        booked.insert(post.id.clone());
        booked.extend(
            post.platforms
                .iter()
                .filter_map(|t| t.platform_post_id.clone()),
        );
        let targets: Vec<(String, String)> = post
            .platforms
            .iter()
            .filter(|t| read_platform(&t.platform))
            .filter_map(|t| {
                let id = t.account.as_ref()?.id();
                let ticked = names.contains_key(id);
                ticked.then(|| (t.platform.to_lowercase(), id.to_string()))
            })
            .filter(|(p, a)| seen.insert((post.id.clone(), p.clone(), a.clone())))
            .collect();
        if targets.is_empty() {
            continue;
        }
        match post
            .scheduled_for
            .as_deref()
            .and_then(|s| s.parse::<Timestamp>().ok())
        {
            Some(at) if ask.week.holds(at, ask.tz) => items.push(Item {
                id: post.id.clone(),
                at,
                content: post.content.clone(),
                origin: Origin::Booked,
                targets,
            }),
            Some(_) => {}
            None => no_slot += 1,
        }
    }
    for account in accounts.iter().filter(|a| read_platform(&a.platform)) {
        for post in ready!(ask.client.external_posts(&account.id).map_err(fail)?, quota) {
            let is_booked = booked.contains(&post.id)
                || post
                    .platform_post_id
                    .as_ref()
                    .is_some_and(|p| booked.contains(p));
            let at = post
                .published_at
                .as_deref()
                .and_then(|s| s.parse::<Timestamp>().ok());
            if is_booked
                || !read_platform(&post.platform)
                || !seen.insert((post.id.clone(), String::new(), account.id.clone()))
            {
                continue;
            }
            if let Some(at) = at.filter(|at| ask.week.holds(*at, ask.tz)) {
                items.push(Item {
                    id: post.id,
                    at,
                    content: post.content,
                    origin: Origin::Native,
                    targets: vec![(post.platform.to_lowercase(), account.id.clone())],
                });
            }
        }
    }
    items.sort_by(|a, b| a.at.cmp(&b.at).then(a.id.cmp(&b.id)));
    let mut rows = Vec::new();
    let mut ran_out: Option<String> = None;
    for item in &items {
        let fetched = if item.at > ask.now {
            Ok(None)
        } else if ran_out.is_some() {
            Ok(Some(Answer::Quota(String::new())))
        } else {
            match ask.client.analytics(&item.id) {
                Ok(Answer::Quota(when)) => {
                    ran_out = Some(when);
                    Ok(Some(Answer::Quota(String::new())))
                }
                Ok(a) => Ok(Some(a)),
                Err(e) => Err(hide(&e.to_string())),
            }
        };
        for (platform, account) in &item.targets {
            let got = match &fetched {
                Err(why) => Got::Failed(why.clone()),
                Ok(None) => Got::NotYet,
                Ok(Some(Answer::Pending)) => Got::Pending,
                Ok(Some(Answer::Quota(_))) => Got::NotRead,
                Ok(Some(Answer::Ready(p))) => got_from(entry_for(p, platform, account)),
            };
            rows.push(Row {
                post: item.id.clone(),
                at: item.at,
                platform: platform.clone(),
                account: names[account.as_str()].clone(),
                origin: item.origin,
                // Before the cut, so no part of a key is left either.
                excerpt: excerpt(item.content.as_deref().map(hide).as_deref()),
                got,
            });
        }
    }
    let label = ask.week.label();
    let mut lines = vec![format!("Zernio, week {label}: {} posts read.", rows.len())];
    if let Some(at) = &ran_out {
        lines.push(quota(at));
    }
    if no_slot > 0 {
        lines.push(format!(
            "{no_slot} booked posts have no scheduled time, so they are in no week's note."
        ));
    }
    let body = body(ask, &accounts, &rows, no_slot, ran_out.as_deref());
    let title = format!("Zernio posts, week {label}");
    let fields = [
        ("title", title.as_str()),
        ("source", "zernio"),
        ("week", label.as_str()),
    ];
    let text = note(
        &id_of(&format!("zernio:{label}")),
        &fields,
        ask.me,
        &hide(&body),
    )?;
    Ok(Pulled {
        note: Some(Rendered {
            rel: PathBuf::from("feeds")
                .join("zernio")
                .join(format!("{label}.md")),
            text: hide(&text),
        }),
        lines: lines.iter().map(|l| hide(l)).collect(),
        rows,
    })
}

fn body(
    ask: &Ask,
    accounts: &[Account],
    rows: &[Row],
    no_slot: usize,
    ran_out: Option<&str>,
) -> String {
    let w = ask.week;
    let mut b = format!(
        "# Zernio posts, week {}\n\n{} to {}. Read from Zernio on {}. Booked means booked through \
         Zernio, native means published in the platform's own app. Pending means Zernio was still \
         collecting the numbers; no data means it gave none.\n\n## Accounts\n\n",
        w.label(),
        w.monday,
        w.sunday(),
        ask.now.to_zoned(ask.tz.clone()).date()
    );
    for a in accounts {
        let name = a.username.as_ref().map(|u| format!("@{u}"));
        let name = name.or(a.display_name.clone()).unwrap_or(a.id.clone());
        b.push_str(&format!(
            "- {} {name}: followers {}\n",
            a.platform,
            shown(a.followers)
        ));
    }
    b.push_str("\n## Posts\n\n");
    if rows.is_empty() {
        b.push_str("No posts this week.\n");
    } else {
        b.push_str("| Date | Platform | Origin | Account | Post | Likes | Comments | Views | Reach | Saves |\n");
        b.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
        for r in rows {
            let all = |s: &str| -> [String; 5] { std::array::from_fn(|_| s.to_string()) };
            let cells: [String; 5] = match &r.got {
                Got::Numbers(n) => [n.likes, n.comments, n.views, n.reach, n.saves].map(shown),
                Got::Pending => all("pending"),
                Got::NoData(_) => all("no data"),
                Got::NotYet => all("not out yet"),
                Got::NotRead | Got::Failed(_) => all("not read"),
            };
            b.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} |\n",
                r.at.to_zoned(ask.tz.clone()).date(),
                r.platform,
                r.origin.word(),
                r.account,
                r.excerpt,
                cells.join(" | ")
            ));
        }
    }
    let failed: Vec<String> = rows
        .iter()
        .filter_map(|r| match &r.got {
            Got::Failed(why) => Some(format!("- {} {} post {}: {why}", r.at, r.platform, r.post)),
            _ => None,
        })
        .collect();
    if !failed.is_empty() {
        b.push_str(&format!("\nNot read:\n\n{}\n", failed.join("\n")));
    }
    if let Some(at) = ran_out {
        b.push_str(&format!(
            "\nZernio's quota ran out during this pull; try again after {at} to read the rest.\n"
        ));
    }
    if no_slot > 0 {
        b.push_str(&format!(
            "\n{no_slot} booked posts have no scheduled time in Zernio, so they are in no week.\n"
        ));
    }
    b
}
