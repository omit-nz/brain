//! A week of the person's posts and their numbers, as one note, `feeds/zernio/<year>-W<week>.md`.
//! Posts booked through Zernio and posts published natively (in the platform's own app) are both
//! read, merged by post id, and each row says which it is. Each platform of a booked post is
//! placed by `target::time_of`: when it went out there, else its own slot; with neither, one that
//! went out by when the post went out, else the post's slot, and one that did not by the post's
//! slot, else when the post went out. Only the accounts the person ticked are read. A number
//! Zernio did not give is written as no data and one it is still collecting as pending, never as zero. A
//! post that did not go out (a draft, one awaiting approval or not out yet, a failure) is a row
//! that says so, never one that looks published; so is one cancelled, which went out and was
//! taken down, and whose numbers are then not read. The same week again makes the same path, so a
//! second pull brings that note up to date instead of adding one; how it is written is in `note`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::client::{Account, Answer, Client, Error, Numbers, PlatformNumbers, redact};
use super::note::{self, NAME_SHOWN, Shown, Unread, clip, excerpt, quota_says};
use super::target::{Out, entry_for, got_from, out_of, parse, time_of};
pub(crate) use super::week::Week;
use crate::import::provider::Rendered;

/// The platforms brain reads, as Zernio names them and as the person does; every other target of
/// a post is left out.
const PLATFORMS: &[(&str, &str)] = &[("instagram", "Instagram"), ("youtube", "YouTube")];
/// What a pull says when Zernio answered 429 twice and the numbers loop stopped.
pub(super) const BUSY: &str = "Zernio is busy; try again later to read the rest.";
pub(super) const UNREACHED: &str =
    "Zernio could not be reached; pull again later to read the rest.";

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
    /// Still being collected, with why the account's last sync failed, if it did.
    Pending(Option<String>),
    NoData(Option<String>),
    /// Its slot is still ahead.
    NotYet,
    /// Not asked: the quota ran out, or Zernio stayed busy, first.
    NotRead,
    Failed(String),
    /// Zernio says the post did not go out on this platform.
    PostFailed,
    /// Not out on this platform for another reason Zernio gives, in a word or two: a draft,
    /// awaiting approval, still going out, or cancelled (it went out and was taken down by
    /// unpublish, so it is no longer out).
    NotOut(&'static str),
}

impl Got {
    /// The metrics this has a number for: every filled cell, a 0 among them, so one lost is seen.
    pub(super) fn metrics(&self) -> Vec<&'static str> {
        let Got::Numbers(n) = self else {
            return Vec::new();
        };
        [
            ("likes", n.likes),
            ("comments", n.comments),
            ("views", n.views),
            ("reach", n.reach),
            ("saves", n.saves),
        ]
        .into_iter()
        .filter_map(|(metric, number)| number.map(|_| metric))
        .collect()
    }

    /// How many numbers this is.
    pub(super) fn count(&self) -> usize {
        self.metrics().len()
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    /// The number of the item the row is of: one per post, so rows are counted by it, not by id.
    pub item: usize,
    pub post: String,
    pub at: Timestamp,
    pub platform: String,
    /// Its name, as shown.
    pub account: String,
    pub account_id: String,
    /// Whether Zernio says the post is a story there.
    pub story: bool,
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

/// What a pull made: the note, and what to tell the person.
#[derive(Debug)]
pub(crate) struct Pulled {
    pub note: Rendered,
    pub lines: Vec<String>,
    pub rows: Vec<Row>,
    /// How many numbers the rows hold: each metric filled, a 0 among them.
    pub read: usize,
}

/// One post of the week, from either list, with its targets on ticked accounts in the week.
struct Item {
    id: String,
    origin: Origin,
    targets: Vec<Slot>,
    /// Every platform the post is on, ticked or not, once for each account.
    platforms: Vec<String>,
}

/// One platform and account a post is on, when it went out or goes out there, and whether it did.
struct Slot {
    platform: String,
    account: String,
    at: Timestamp,
    out: Out,
    content: Option<String>,
    story: bool,
}

pub(super) fn read_platform(p: &str) -> bool {
    PLATFORMS.iter().any(|(r, _)| p.eq_ignore_ascii_case(r))
}

/// The platforms brain reads, as the person names them: `Instagram or YouTube`.
pub(super) fn platforms_read() -> String {
    let names: Vec<&str> = PLATFORMS.iter().map(|(_, n)| *n).collect();
    names.join(" or ")
}

/// `$answer` as its value, or the pull ended as a failure with the line for a quota or a sync not
/// ready: nothing was read, so a pull run by a timer must not look like one that worked.
macro_rules! ready {
    ($answer:expr, $hide:expr) => {
        match $answer {
            Answer::Ready(v) => v,
            Answer::Quota(at) => anyhow::bail!("{}.", quota_says(&$hide(&at))),
            Answer::Pending(_) => {
                anyhow::bail!("Zernio is still getting ready; try again soon.")
            }
            Answer::Failed => {
                anyhow::bail!("Zernio answered that it could not; try again later.")
            }
        }
    };
}

/// What stopped the numbers loop before the end, if anything.
pub(super) struct Cut {
    pub quota: Option<String>,
    pub busy: bool,
    /// Zernio could not be reached: every other post would wait out the client's limit too.
    pub unreached: bool,
    /// Zernio refused analytics to the key (a 401 that is the key's, a 402 or a 403): the plan or
    /// key may not have them.
    pub refused: Option<u16>,
}

impl Cut {
    fn any(&self) -> bool {
        self.quota.is_some() || self.busy || self.unreached || self.refused.is_some()
    }
}

/// How many posts `rows` are of: a post on two platforms is two rows and one post.
pub(crate) fn posts_in<'r>(rows: impl IntoIterator<Item = &'r Row>) -> usize {
    rows.into_iter()
        .map(|r| r.item)
        .collect::<BTreeSet<_>>()
        .len()
}

/// What to do about a 401 that is an account's login and not the key.
fn reconnect(which: &str) -> String {
    format!("Reconnect {which} in Zernio, then pull again")
}

pub(crate) fn pull(ask: &Ask) -> anyhow::Result<Pulled> {
    let key = ask.client.key;
    let hide = |s: &str| redact(s, key);
    // On accounts and booked posts a 401 is the key, and a 403 a right the key lacks: said with
    // the way to each.
    let fail = |e: super::client::Error| match e {
        Error::Status { status: 401, .. } => anyhow::anyhow!(
            "{}; Zernio did not accept the key, so run brain feed zernio connect again",
            hide(&e.to_string())
        ),
        Error::Status { status: 403, .. } => anyhow::anyhow!(
            "{}; the key may lack a right brain needs, so run brain feed zernio connect with a \
             key that has it",
            hide(&e.to_string())
        ),
        e => anyhow::anyhow!(hide(&e.to_string())),
    };
    let seen_accounts = ready!(ask.client.accounts().map_err(fail)?, hide);
    // A ticked account Zernio no longer shows is named, never dropped without a word.
    let missing: Vec<String> = ask
        .chosen
        .iter()
        .filter(|id| !seen_accounts.iter().any(|a| &a.id == *id))
        .map(|id| clip(id, NAME_SHOWN, key))
        .collect();
    let accounts: Vec<Account> = seen_accounts
        .into_iter()
        .filter(|a| ask.chosen.contains(&a.id))
        .collect();
    // Names as the note and the rows show them: redacted here, before the note is hashed.
    let names: BTreeMap<&str, String> = accounts
        .iter()
        .map(|a| (a.id.as_str(), clip(&a.name(), NAME_SHOWN, key)))
        .collect();
    let posts = ready!(ask.client.posts().map_err(fail)?, hide);
    let mut items: Vec<Item> = Vec::new();
    let mut no_slot = note::NoSlot::default();
    // The booked targets that got a row and their posts, each with its account, so the native
    // copy of one is not a second row, and one account's booked post never hides another's
    // native one. A booked target with no row in this week does not hide its native copy. An
    // empty id, of a post or a platform, matches nothing: the lookup below says so, once, and a
    // post with an empty id is never in `seen`, so two of them are both shown.
    let mut booked: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for post in &posts {
        let mut timeless = false;
        let mut timed = false;
        let mut targets = Vec::new();
        for t in post.platforms.iter().filter(|t| read_platform(&t.platform)) {
            let Some(id) = t.account.as_ref().map(|a| a.id()) else {
                continue;
            };
            if !names.contains_key(id)
                || (!post.id.is_empty()
                    && !seen.insert((post.id.clone(), t.platform.to_lowercase(), id.to_string())))
            {
                continue;
            }
            let out = out_of(post, t);
            let at = time_of(post, t, out);
            timed |= at.is_some();
            match at {
                Some(at) if ask.week.holds(at, ask.tz) => {
                    if let Some(p) = &t.platform_post_id {
                        booked.insert((id.to_string(), p.clone()));
                    }
                    targets.push(Slot {
                        platform: t.platform.to_lowercase(),
                        account: id.to_string(),
                        at,
                        out,
                        // A text of the platform's own is what went out there.
                        content: t
                            .content
                            .clone()
                            .filter(|c| !c.trim().is_empty())
                            .or_else(|| post.content.clone()),
                        story: t.is_story(),
                    });
                }
                Some(_) => {}
                // A draft with no time is in no week and was never out: nothing to say of it.
                // One that went out, or failed to, is counted.
                None => timeless |= matches!(out, Out::Yes | Out::Failed),
            }
        }
        if timeless {
            no_slot.posts += 1;
            no_slot.some_timed |= timed;
        }
        if targets.is_empty() {
            continue;
        }
        for t in &targets {
            booked.insert((t.account.clone(), post.id.clone()));
        }
        items.push(Item {
            id: post.id.clone(),
            origin: Origin::Booked,
            targets,
            platforms: post
                .platforms
                .iter()
                .map(|t| t.platform.to_lowercase())
                .collect(),
        });
    }
    let mut undated = 0;
    let mut unread: Vec<Unread> = Vec::new();
    for account in accounts.iter().filter(|a| read_platform(&a.platform)) {
        let listed = match ask.client.external_posts(&account.id) {
            Ok(Answer::Ready(listed)) => listed,
            Ok(Answer::Quota(at)) => anyhow::bail!("{}.", quota_says(&hide(&at))),
            // The key refused, or Zernio not reached, is so for every account.
            Err(e @ (Error::Status { key: true, .. } | Error::Network(_))) => return Err(fail(e)),
            // Anything else is this account's: it is named, and the others go on.
            other => {
                unread.push(Unread {
                    account: Some([
                        account.id.clone(),
                        clip(&account.platform, NAME_SHOWN, key),
                        names[account.id.as_str()].clone(),
                    ]),
                    posts: 0,
                    why: match &other {
                        Err(e) => hide(&e.to_string()),
                        Ok(_) => "Zernio did not have them ready".into(),
                    },
                    todo: match &other {
                        Err(Error::Status { status: 401, .. }) => reconnect("that account"),
                        Err(Error::Status { status: 403, .. }) => {
                            "Look in Zernio at that account and at what your key may read".into()
                        }
                        _ => "Pull again later".into(),
                    },
                });
                continue;
            }
        };
        for post in listed {
            let mine =
                |id: &String| !id.is_empty() && booked.contains(&(account.id.clone(), id.clone()));
            let is_booked = mine(&post.id) || post.platform_post_id.as_ref().is_some_and(mine);
            if is_booked
                || !read_platform(&post.platform)
                || (!post.id.is_empty()
                    && !seen.insert((post.id.clone(), String::new(), account.id.clone())))
            {
                continue;
            }
            // A Premiere or live still to air is placed when it airs, not when it was uploaded.
            let Some(at) = parse(&post.airs_at).or_else(|| parse(&post.published_at)) else {
                undated += 1;
                continue;
            };
            if ask.week.holds(at, ask.tz) {
                let platform = post.platform.to_lowercase();
                let story = post.is_story();
                items.push(Item {
                    id: post.id,
                    origin: Origin::Native,
                    platforms: vec![platform.clone()],
                    targets: vec![Slot {
                        platform,
                        account: account.id.clone(),
                        at,
                        out: Out::Yes,
                        story,
                        content: post.content,
                    }],
                });
            }
        }
    }
    let first = |i: &Item| i.targets.iter().map(|t| t.at).min();
    items.sort_by(|a, b| first(a).cmp(&first(b)).then(a.id.cmp(&b.id)));
    let mut rows = Vec::new();
    let mut cut = Cut {
        quota: None,
        busy: false,
        unreached: false,
        refused: None,
    };
    for (number, item) in items.iter().enumerate() {
        // An empty id names no post: numbers asked for under it could be another's.
        let named = !item.id.is_empty();
        let asked = named
            && item
                .targets
                .iter()
                .any(|t| t.out == Out::Yes && t.at <= ask.now);
        let fetched = if !asked {
            Ok(None)
        } else if cut.any() {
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
                // No answer at all: each post after it would wait out the client's limit too.
                Err(Error::Network(_)) => {
                    cut.unreached = true;
                    Ok(Some(Answer::Quota(String::new())))
                }
                // One account's login: this post alone is not read, and the ones after it are asked.
                Err(
                    ref e @ Error::Status {
                        status: 401,
                        key: false,
                        ..
                    },
                ) => {
                    let why = hide(&e.to_string());
                    // Zernio does not say which account of a post it means.
                    let on = (item.platforms.len() == 1).then(|| &item.targets[0]);
                    let account = on.map(|t| {
                        let name = names[t.account.as_str()].clone();
                        [t.account.clone(), t.platform.clone(), name]
                    });
                    let row = reconnect(account.as_ref().map_or("one of its accounts", |a| &a[2]));
                    let todo =
                        reconnect(on.map_or("one of each post's accounts", |_| "that account"));
                    let id = |a: &Option<[String; 3]>| a.as_ref().map(|a| a[0].clone());
                    match unread.iter_mut().find(|u| id(&u.account) == id(&account)) {
                        // Named for its list already: what to do is this.
                        Some(u) if u.posts == 0 => u.todo = todo,
                        Some(u) => u.posts += 1,
                        None => unread.push(Unread {
                            account,
                            posts: 1,
                            why: why.clone(),
                            todo,
                        }),
                    }
                    Err(format!("{why}. {row}."))
                }
                // The key or plan has no analytics: every other post would be refused too.
                Err(Error::Status {
                    status: status @ 401..=403,
                    ..
                }) => {
                    cut.refused = Some(status);
                    Ok(Some(Answer::Quota(String::new())))
                }
                Err(e) => Err(hide(&e.to_string())),
            }
        };
        for t in &item.targets {
            let alone = item.platforms.iter().filter(|p| **p == t.platform).count() <= 1;
            let got = |p: &[PlatformNumbers]| {
                let entry = entry_for(p, &t.platform, &t.account, alone);
                got_from(entry, &t.platform, t.story, key)
            };
            // Of a post still going out somewhere, only an entry that says how far it is counts.
            let settled = |p: &[PlatformNumbers]| {
                entry_for(p, &t.platform, &t.account, alone)
                    .is_some_and(|e| e.sync_status.is_some())
            };
            let got = match (t.out, &fetched) {
                (Out::Failed, _) => Got::PostFailed,
                (Out::Not(word), _) => Got::NotOut(word),
                (Out::Yes, _) if t.at > ask.now => Got::NotYet,
                (Out::Yes, _) if !named => Got::NoData(None),
                (Out::Yes, Err(why)) => Got::Failed(why.clone()),
                (Out::Yes, Ok(None)) => Got::NotYet,
                (Out::Yes, Ok(Some(Answer::Pending(Some(p))))) if settled(p) => got(p),
                (Out::Yes, Ok(Some(Answer::Pending(_)))) => Got::Pending(None),
                (Out::Yes, Ok(Some(Answer::Failed))) => Got::PostFailed,
                (Out::Yes, Ok(Some(Answer::Quota(_)))) => Got::NotRead,
                (Out::Yes, Ok(Some(Answer::Ready(p)))) => got(p),
            };
            rows.push(Row {
                item: number,
                post: item.id.clone(),
                at: t.at,
                platform: t.platform.clone(),
                account: names[t.account.as_str()].clone(),
                account_id: t.account.clone(),
                story: t.story,
                origin: item.origin,
                excerpt: excerpt(t.content.as_deref(), key),
                got,
            });
        }
    }
    // By time; at the same moment a booked post before a native one, then by id, platform and
    // account.
    rows.sort_by(|a, b| {
        (a.at, a.origin.word(), &a.post, &a.platform, &a.account).cmp(&(
            b.at,
            b.origin.word(),
            &b.post,
            &b.platform,
            &b.account,
        ))
    });
    let numbered = rows
        .iter()
        .filter(|r| matches!(r.got, Got::Numbers(_)))
        .count();
    let read: usize = rows.iter().map(|r| r.got.count()).sum();
    let label = ask.week.label();
    let mut lines = vec![format!(
        "Zernio, week {label}: {} posts this week, numbers for {numbered} rows.",
        posts_in(&rows)
    )];
    if let Some(at) = &cut.quota {
        lines.push(format!("{}.", quota_says(at)));
    }
    if cut.busy {
        lines.push(BUSY.to_string());
    }
    if cut.unreached {
        lines.push(UNREACHED.to_string());
    }
    if let Some(status) = cut.refused {
        lines.push(note::refused_line(status));
    }
    if !missing.is_empty() {
        lines.push(note::missing_line(&missing));
    }
    lines.extend(unread.iter().map(note::unread_line));
    if no_slot.posts > 0 {
        lines.push(note::no_slot_line(&no_slot));
    }
    if undated > 0 {
        lines.push(note::undated_line(undated));
    }
    let shown: Vec<Shown> = accounts
        .iter()
        .map(|a| Shown {
            platform: clip(&a.platform, NAME_SHOWN, key),
            name: names[a.id.as_str()].clone(),
            followers: a.followers,
        })
        .collect();
    let (text, left_out) = note::render(&note::Parts {
        ask,
        accounts: &shown,
        rows: &rows,
        missing: &missing,
        unread: &unread,
        no_slot: &no_slot,
        undated,
        cut: &cut,
        read,
    })?;
    if left_out > 0 {
        lines.push(note::left_out_line(left_out));
    }
    let rel = PathBuf::from("feeds")
        .join("zernio")
        .join(format!("{label}.md"));
    Ok(Pulled {
        note: Rendered {
            first: rel.clone(),
            rel,
            // Every part from Zernio was redacted before the note was put together and hashed;
            // this is a last guard, and finds nothing.
            text: hide(&text),
        },
        lines: lines.iter().map(|l| hide(l)).collect(),
        rows,
        read,
    })
}
