//! What Zernio's answers hold, as brain reads them, and the numbers it keeps of a post. Metric
//! names are not fixed by Zernio: each is read from the names it may come under.

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Account {
    #[serde(rename = "_id")]
    pub id: String,
    pub platform: String,
    pub username: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(rename = "followersCount")]
    pub followers: Option<f64>,
}

impl Account {
    /// `@name`, however Zernio wrote it: its examples carry the `@`, so one is never doubled. Every
    /// `@` and space at the front, and the space at the end, is no part of the name.
    pub(crate) fn handle(&self) -> Option<String> {
        let name = self
            .username
            .as_deref()?
            .trim_start_matches(|c: char| c == '@' || c.is_whitespace())
            .trim_end();
        (!name.is_empty()).then(|| format!("@{name}"))
    }

    /// The display name, unless it is blank.
    pub(crate) fn display(&self) -> Option<&str> {
        self.display_name
            .as_deref()
            .filter(|d| !d.trim().is_empty())
    }

    /// The handle, else the display name, else the id.
    pub(crate) fn name(&self) -> String {
        self.handle()
            .or_else(|| self.display().map(str::to_string))
            .unwrap_or_else(|| self.id.clone())
    }
}

/// An account as a post names it: its id, or the account itself.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum AccountRef {
    Id(String),
    Account {
        #[serde(rename = "_id")]
        id: String,
    },
}

impl AccountRef {
    pub(crate) fn id(&self) -> &str {
        match self {
            AccountRef::Id(id) | AccountRef::Account { id } => id,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Target {
    pub platform: String,
    #[serde(rename = "accountId")]
    pub account: Option<AccountRef>,
    /// The platform's own id once it went out, when Zernio gives it.
    #[serde(rename = "platformPostId")]
    pub platform_post_id: Option<String>,
    /// This platform's own state: pending, processing, uploading, published, failed, cancelled.
    pub status: Option<String>,
    #[serde(rename = "publishedAt")]
    pub published_at: Option<String>,
    /// This platform's own slot, when it is not the post's.
    #[serde(rename = "scheduledFor")]
    pub scheduled_for: Option<String>,
    /// The text published here in place of the post's.
    #[serde(rename = "customContent")]
    pub content: Option<String>,
    #[serde(rename = "platformSpecificData")]
    options: Option<Value>,
}

impl Target {
    pub(crate) fn is_story(&self) -> bool {
        let kind = self.options.as_ref().and_then(|o| o.get("contentType"));
        kind.is_some_and(|k| k == "story")
    }
}

/// A post booked through Zernio.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Post {
    #[serde(rename = "_id")]
    pub id: String,
    pub content: Option<String>,
    #[serde(rename = "scheduledFor")]
    pub scheduled_for: Option<String>,
    /// Set once the post went out; a post published at once may have no `scheduledFor`.
    #[serde(rename = "publishedAt")]
    pub published_at: Option<String>,
    /// draft, pending_approval, scheduled, publishing, published, partial, failed, cancelled.
    pub status: Option<String>,
    #[serde(default, deserialize_with = "null_is_empty")]
    pub platforms: Vec<Target>,
}

/// A list inside one post that is `null` is read as empty, as a missing one is: one such post must
/// not stop the whole pull. The lists at the top of an answer stay strict.
fn null_is_empty<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// A post one account published outside Zernio, as Zernio's sync stored it (API v2).
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ExternalPost {
    pub id: String,
    pub platform: String,
    #[serde(rename = "platformPostId")]
    pub platform_post_id: Option<String>,
    pub content: Option<String>,
    #[serde(rename = "publishedAt")]
    pub published_at: Option<String>,
    /// When a YouTube Premiere or live airs, null once it has. Until then `publishedAt` holds when
    /// it was uploaded, and after that when it aired.
    #[serde(rename = "upcomingStartAt")]
    pub airs_at: Option<String>,
    /// Instagram's own word: FEED, REELS, STORY and such.
    #[serde(rename = "mediaProductType")]
    kind: Option<String>,
}

impl ExternalPost {
    pub(crate) fn is_story(&self) -> bool {
        self.kind.as_deref() == Some("STORY")
    }
}

/// One platform's numbers for a post, the metrics as Zernio named them.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct PlatformNumbers {
    pub platform: String,
    /// `published` or `failed`: whether the post went out here.
    pub status: Option<String>,
    /// `synced`, `pending` or `unavailable`: whether the numbers are in yet.
    #[serde(rename = "syncStatus")]
    pub sync_status: Option<String>,
    #[serde(rename = "accountId")]
    pub account: Option<AccountRef>,
    #[serde(rename = "errorMessage")]
    pub error: Option<String>,
    pub analytics: Option<Map<String, Value>>,
}

// A list answer must hold its list: one without it is not an empty week, and must not replace a
// note that holds one. Only `platformAnalytics` may be missing, as Zernio documents, or null; and
// a post's own `platforms`.
#[derive(Deserialize)]
pub(crate) struct Accounts {
    pub accounts: Vec<Account>,
}

#[derive(Deserialize)]
pub(crate) struct Posts {
    pub posts: Vec<Post>,
    pub pagination: Option<Pages>,
}

#[derive(Deserialize)]
pub(crate) struct Pages {
    pub pages: Option<u64>,
}

#[derive(Deserialize)]
pub(crate) struct ExternalPosts {
    pub data: Vec<ExternalPost>,
    pub pagination: Option<Cursor>,
}

#[derive(Deserialize)]
pub(crate) struct Cursor {
    #[serde(rename = "nextCursor")]
    pub next: Option<String>,
    /// Unset when Zernio did not say: brain then cannot tell the page is the last.
    #[serde(rename = "hasMore")]
    pub more: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct Analytics {
    #[serde(
        rename = "platformAnalytics",
        default,
        deserialize_with = "null_is_empty"
    )]
    pub platforms: Vec<PlatformNumbers>,
}

/// The numbers brain keeps of a post, each `None` when Zernio gave none: never a zero it did not
/// give.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Numbers {
    pub likes: Option<f64>,
    pub comments: Option<f64>,
    pub views: Option<f64>,
    pub reach: Option<f64>,
    pub saves: Option<f64>,
}

/// The names each metric may come under; the first that holds a number is taken.
const LIKES: &[&str] = &["likes", "likeCount", "like_count"];
const COMMENTS: &[&str] = &[
    "comments",
    "commentCount",
    "comment_count",
    "comments_count",
];
const VIEWS: &[&str] = &["views", "viewCount", "view_count", "videoViews", "plays"];
const REACH: &[&str] = &["reach"];
const SAVES: &[&str] = &["saves", "saved"];

impl Numbers {
    pub(crate) fn from(analytics: &Map<String, Value>) -> Numbers {
        let first = |names: &[&str]| names.iter().find_map(|n| analytics.get(*n)?.as_f64());
        Numbers {
            likes: first(LIKES),
            comments: first(COMMENTS),
            views: first(VIEWS),
            reach: first(REACH),
            saves: first(SAVES),
        }
    }

    /// Only what `platform` reports. Zernio writes 0 for a metric a platform does not report, so
    /// those are no data. Zernio's platform pages list YouTube's metrics as likes, comments,
    /// shares and views; Instagram's as impressions, reach, likes, comments, shares, saves and
    /// views, all five read here. Of a story, Zernio's description of its insights gives views,
    /// reach, replies, shares and follows, and no likes or saves.
    pub(crate) fn reported_by(self, platform: &str, story: bool) -> Numbers {
        if platform.eq_ignore_ascii_case("youtube") {
            return Numbers {
                reach: None,
                saves: None,
                ..self
            };
        }
        if story {
            return Numbers {
                likes: None,
                saves: None,
                ..self
            };
        }
        self
    }

    /// The metrics `reported_by` leaves out there, whatever Zernio sends: no pull has them.
    pub(crate) fn left_out_by(platform: &str, story: bool) -> Vec<&'static str> {
        let every = Numbers {
            likes: Some(0.0),
            comments: Some(0.0),
            views: Some(0.0),
            reach: Some(0.0),
            saves: Some(0.0),
        };
        let mut out = every.metrics();
        let reported = every.reported_by(platform, story).metrics();
        out.retain(|metric| !reported.contains(metric));
        out
    }

    /// The metrics this has a number for: every filled cell, a 0 among them, so one lost is seen.
    pub(crate) fn metrics(&self) -> Vec<&'static str> {
        [
            ("likes", self.likes),
            ("comments", self.comments),
            ("views", self.views),
            ("reach", self.reach),
            ("saves", self.saves),
        ]
        .into_iter()
        .filter_map(|(metric, number)| number.map(|_| metric))
        .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        *self == Numbers::default()
    }
}
