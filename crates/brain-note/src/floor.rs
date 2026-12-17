//! Who may read a folder: a floor a folder declares in `.brain-floor.toml`, the caller that asks,
//! and the one predicate that decides between them. A floor reads as the strictest of every file
//! from the vault root down, so a subfolder tightens and never loosens.

use std::path::Path;

use brain_platform::fs::is_link;
use serde::Deserialize;

/// The file a folder declares its floor in. A dot file, so the vault walk skips it.
pub const FILE: &str = ".brain-floor.toml";

/// The master gate over floors: false in every release build, so a build that carries the floor
/// code behaves as it did without it. A debug build turns it on with `BRAIN_FLOORS_ON=1`, for
/// tests; a release build ignores the variable. Read once, as the folder matches ask it often.
pub fn floors_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        floors_enabled_with(
            std::env::var("BRAIN_FLOORS_ON").ok().as_deref(),
            cfg!(debug_assertions),
        )
    })
}

/// `floors_enabled` over its two inputs, so both builds can be tried in one.
pub fn floors_enabled_with(variable: Option<&str>, debug_build: bool) -> bool {
    debug_build && variable == Some("1")
}

/// The kind of account a tool runs on; the one closed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Consumer,
    Commercial,
    Owner,
}

impl Tier {
    pub fn parse(word: &str) -> Option<Tier> {
        match word {
            "consumer" => Some(Tier::Consumer),
            "commercial" => Some(Tier::Commercial),
            "owner" => Some(Tier::Owner),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Consumer => "consumer",
            Tier::Commercial => "commercial",
            Tier::Owner => "owner",
        }
    }
}

/// The tool, account and person that ask, fixed when the person connects the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub tier: Tier,
    pub provider: String,
    pub person: Option<String>,
}

/// What a path requires. No tier and no lists is the open floor, which every caller meets, an
/// unknown one too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Floor {
    pub tier: Option<Tier>,
    pub providers: Option<Vec<String>>,
    pub people: Option<Vec<String>>,
    /// Written by brain when the person sets the floor; names the accepted record.
    pub id: Option<String>,
}

impl Floor {
    pub fn open() -> Floor {
        Floor::default()
    }

    /// What a file brain cannot trust reads as: only the person at a terminal passes.
    pub fn owner_only() -> Floor {
        Floor {
            tier: Some(Tier::Owner),
            ..Floor::default()
        }
    }

    pub fn is_open(&self) -> bool {
        self.tier.is_none() && self.providers.is_none() && self.people.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("floor file: {0}")]
pub struct FloorError(String);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: Option<String>,
    min_tier: String,
    providers: Option<Vec<String>>,
    people: Option<Vec<String>>,
}

/// A floor file's text. Anything but the three keys, a known tier and valid TOML is an error.
pub fn parse(text: &str) -> Result<Floor, FloorError> {
    let raw: Raw = toml::from_str(text).map_err(|e| FloorError(e.to_string()))?;
    let tier = Tier::parse(&raw.min_tier)
        .ok_or_else(|| FloorError(format!("unknown tier {:?}", raw.min_tier)))?;
    Ok(Floor {
        tier: Some(tier),
        providers: raw.providers,
        people: raw.people,
        id: raw.id,
    })
}

/// The floor `folder` declares itself. No file is the open floor; a link, a file that cannot be
/// read or one that does not parse is owner only.
pub fn read(folder: &Path) -> Floor {
    let file = folder.join(FILE);
    if is_link(&file) {
        return Floor::owner_only();
    }
    match std::fs::read_to_string(&file) {
        Ok(text) => parse(&text).unwrap_or_else(|_| Floor::owner_only()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Floor::open(),
        Err(_) => Floor::owner_only(),
    }
}

/// The higher tier, the providers and the people both allow. The id is the stricter's own, so a
/// merged floor names no record.
pub fn strictest(a: &Floor, b: &Floor) -> Floor {
    fn both(a: &Option<Vec<String>>, b: &Option<Vec<String>>) -> Option<Vec<String>> {
        match (a, b) {
            (Some(a), Some(b)) => Some(a.iter().filter(|x| b.contains(x)).cloned().collect()),
            (Some(l), None) | (None, Some(l)) => Some(l.clone()),
            (None, None) => None,
        }
    }
    Floor {
        tier: a.tier.max(b.tier),
        providers: both(&a.providers, &b.providers),
        people: both(&a.people, &b.people),
        id: None,
    }
}

/// Whether every caller that meets `dest` meets `post` too, so what is written at `dest` is read by
/// no one who could not read `post`: a tier no lower and lists no wider.
pub fn no_lower(dest: &Floor, post: &Floor) -> bool {
    fn narrower(dest: &Option<Vec<String>>, post: &Option<Vec<String>>) -> bool {
        match (dest, post) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(dest), Some(post)) => dest.iter().all(|x| post.contains(x)),
        }
    }
    dest.tier >= post.tier
        && narrower(&dest.providers, &post.providers)
        && narrower(&dest.people, &post.people)
}

/// Whether `caller` may read what `floor` guards. `None` is a caller brain cannot place, which
/// meets only the open floor.
pub fn caller_satisfies(floor: &Floor, caller: Option<&Caller>) -> bool {
    if floor.is_open() {
        return true;
    }
    let Some(caller) = caller else { return false };
    floor.tier.is_none_or(|tier| caller.tier >= tier)
        && floor
            .providers
            .as_ref()
            .is_none_or(|list| list.contains(&caller.provider))
        && floor
            .people
            .as_ref()
            .is_none_or(|list| caller.person.as_ref().is_some_and(|p| list.contains(p)))
}
