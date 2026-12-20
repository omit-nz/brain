use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain_index::Asker;
use brain_note::floor::{self, Floor};
use brain_note::guard::Rules;
use brain_note::under;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::room_guard::Guard;
use crate::setup::resolved;

/// Days from a note's creation, or a person's "still true", to its next review, unless set.
pub const REVIEW_DAYS: i64 = 90;
/// What `[review] days` may be.
pub(crate) const REVIEW_RANGE: std::ops::RangeInclusive<u16> = 7..=365;

/// `REVIEW_RANGE` as a person is told it.
pub(crate) fn review_range() -> String {
    format!("{} to {}", REVIEW_RANGE.start(), REVIEW_RANGE.end())
}

pub(crate) const FILE: &str = "config.toml";

/// Held by whoever writes the config, from reading it to saving it.
const LOCK: &str = "config.lock";

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub vault: PathBuf,
    pub me: String,
    #[serde(default, skip_serializing_if = "UsageConfig::is_default")]
    pub usage: UsageConfig,
    #[serde(default, skip_serializing_if = "SessionConfig::is_default")]
    pub session: SessionConfig,
    #[serde(default, skip_serializing_if = "MemoryConfig::is_default")]
    pub memory: MemoryConfig,
    #[serde(default, skip_serializing_if = "SetupConfig::is_default")]
    pub setup: SetupConfig,
    #[serde(default, skip_serializing_if = "MeetingsConfig::is_default")]
    pub meetings: MeetingsConfig,
    #[serde(default, skip_serializing_if = "ReviewConfig::is_default")]
    pub review: ReviewConfig,
    #[serde(default, skip_serializing_if = "GuardsConfig::is_default")]
    pub guards: GuardsConfig,
    #[serde(default, skip_serializing_if = "RoomsConfig::is_default")]
    pub rooms: RoomsConfig,
    #[serde(default, skip_serializing_if = "HoursConfig::is_default")]
    pub hours: HoursConfig,
    #[serde(default, skip_serializing_if = "RerankConfig::is_default")]
    pub rerank: RerankConfig,
    /// v0.12.0 and earlier drop it when they save the config.
    #[serde(default)]
    pub floors: FloorsConfig,
    /// Read from its own file beside this one, never written by brain.
    #[serde(skip)]
    pub guard: Guard,
}

/// The floors of what lives outside the vault: the client list and the hours. Each is a table of
/// the shape a floor file has, and is open unless written. Held as written, so a save drops
/// nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FloorsConfig(Option<toml::Value>);

impl FloorsConfig {
    pub fn clients(&self) -> Floor {
        self.floor("clients")
    }

    pub fn hours(&self) -> Floor {
        self.floor("hours")
    }

    /// What brain cannot read, a misspelled name among it, is owner only.
    fn floor(&self, what: &str) -> Floor {
        let Some(written) = &self.0 else {
            return Floor::open();
        };
        let known = |name: &String| name == "clients" || name == "hours";
        let Some(tables) = written.as_table().filter(|t| t.keys().all(known)) else {
            return Floor::owner_only();
        };
        tables.get(what).map_or_else(Floor::open, |table| {
            toml::to_string(table)
                .ok()
                .and_then(|text| floor::parse(&text).ok())
                .unwrap_or_else(Floor::owner_only)
        })
    }
}

/// Where the cross-encoder runs: `auto` moves it onto the Mac's GPU when it can, `cpu` keeps it on
/// the processor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RerankConfig {
    pub backend: String,
}

impl Default for RerankConfig {
    fn default() -> Self {
        RerankConfig {
            backend: "auto".into(),
        }
    }
}

impl RerankConfig {
    fn is_default(&self) -> bool {
        *self == RerankConfig::default()
    }
}

/// Where brain posts in rooms of its own accord.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, from = "RawRooms")]
pub struct RoomsConfig {
    /// The room unread asks go to; unset, each goes to the room its asker reads. `slips` is the
    /// old name; with both keys the new one wins.
    pub unread_asks: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRooms {
    unread_asks: Option<String>,
    slips: Option<String>,
}

impl From<RawRooms> for RoomsConfig {
    fn from(raw: RawRooms) -> Self {
        RoomsConfig {
            unread_asks: raw.unread_asks.or(raw.slips),
        }
    }
}

impl RoomsConfig {
    fn is_default(&self) -> bool {
        *self == RoomsConfig::default()
    }
}

/// Where hours come from before brain's own capture runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HoursConfig {
    /// The segment file of a screen capture already running on this computer, read only.
    pub old_capture: Option<PathBuf>,
    /// Apps to count as a terminal, by bundle id, besides those that capture calls one.
    pub terminals: Vec<String>,
}

impl HoursConfig {
    fn is_default(&self) -> bool {
        *self == HoursConfig::default()
    }
}

/// The checks of a written note that are off until asked for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuardsConfig {
    /// No em or en dash in a note's words.
    pub dashes: bool,
    /// Frontmatter keys a note has, and not empty.
    pub require: Vec<String>,
    /// The folders `require` holds in; every folder when empty.
    pub require_in: Vec<PathBuf>,
}

impl Config {
    /// Names `to` as where the notes folder moved: what the guards name in full under the old
    /// place moves with it.
    pub fn move_vault(&mut self, to: &Path) {
        let from = std::mem::replace(&mut self.vault, to.to_path_buf());
        for entry in self
            .guards
            .require_in
            .iter_mut()
            .filter(|e| e.is_absolute())
        {
            if let Some(rel) = GuardsConfig::folder(&from, entry) {
                // Joining nothing would leave a separator on the end.
                *entry = match rel.as_os_str().is_empty() {
                    true => to.to_path_buf(),
                    false => to.join(rel),
                };
            }
        }
    }
}

impl GuardsConfig {
    /// The folder inside `vault` that a `require_in` entry names, if it names one there: written
    /// from the vault, from `.` or from the root of the disk.
    fn folder(vault: &Path, entry: &Path) -> Option<PathBuf> {
        // A full path as typed is not always the spelling brain keeps.
        let entry = match entry.is_absolute() {
            true => resolved(entry)
                .strip_prefix(resolved(vault))
                .ok()?
                .to_path_buf(),
            false => entry.strip_prefix(".").unwrap_or(entry).to_path_buf(),
        };
        let inside = entry
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        inside.then_some(entry)
    }

    /// The rules for the note at `rel` in `vault`.
    pub fn rules(&self, vault: &Path, rel: &Path) -> Rules {
        let held = |f: &PathBuf| GuardsConfig::folder(vault, f).is_some_and(|f| under(rel, &f));
        let required = self.require_in.is_empty() || self.require_in.iter().any(held);
        Rules {
            dashes: self.dashes,
            require: match required {
                true => self.require.clone(),
                false => Vec::new(),
            },
        }
    }

    fn is_default(&self) -> bool {
        *self == GuardsConfig::default()
    }
}

/// What may be done with recorded meetings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeetingsConfig {
    /// A meeting with no client on it is written into the vault, where the person's AI may read
    /// it. Off unless written: it is theirs to say.
    pub ai: bool,
}

impl MeetingsConfig {
    fn is_default(&self) -> bool {
        *self == MeetingsConfig::default()
    }
}

/// How often a note is checked again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewConfig {
    pub days: Option<u16>,
}

impl ReviewConfig {
    fn is_default(&self) -> bool {
        *self == ReviewConfig::default()
    }
}

/// What `brain setup` leaves behind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupConfig {
    /// The day setup last ran to its end.
    pub ran: Option<Date>,
}

impl SetupConfig {
    fn is_default(&self) -> bool {
        *self == SetupConfig::default()
    }
}

/// The Claude Code auto-memory brain keeps its copies in step with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// Claude Code's projects folder, the one followed. Releases up to 0.2.11 know it as `follow`
    /// and follow it with nothing withheld, so what is followed since is under a name they cannot
    /// read: one left running over an update never copies what this brain chose to.
    #[serde(alias = "follow")]
    pub projects: Option<PathBuf>,
    /// The person said no. Kept so that no later default follows what they refused.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

impl MemoryConfig {
    /// A yes, with the folder to follow when there is one.
    pub fn on(&mut self, folder: Option<PathBuf>) {
        self.off = false;
        self.projects = folder;
    }

    pub fn off(&mut self) {
        self.off = true;
        self.projects = None;
    }

    fn is_default(&self) -> bool {
        *self == MemoryConfig::default()
    }
}

/// What a Claude Code session starts with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionConfig {
    /// Memory folders whose `MEMORY.md` is shown.
    pub indexes: Vec<PathBuf>,
}

impl SessionConfig {
    fn is_default(&self) -> bool {
        *self == SessionConfig::default()
    }
}

/// Whether the day's usage counts go to omit, and where. On unless the owner switches it off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageConfig {
    pub send: bool,
    pub endpoint: String,
}

impl Default for UsageConfig {
    fn default() -> UsageConfig {
        UsageConfig {
            send: true,
            endpoint: format!("https://usage.brain.omit.nz{}", brain_report::DAY_PATH),
        }
    }
}

impl UsageConfig {
    fn is_default(&self) -> bool {
        *self == UsageConfig::default()
    }
}

impl Config {
    /// Every setting at its default over `vault`, owned by `me`.
    pub fn new(vault: PathBuf, me: String) -> Config {
        Config {
            vault,
            me,
            usage: UsageConfig::default(),
            session: SessionConfig::default(),
            memory: MemoryConfig::default(),
            setup: SetupConfig::default(),
            meetings: MeetingsConfig::default(),
            review: ReviewConfig::default(),
            guards: GuardsConfig::default(),
            rooms: RoomsConfig::default(),
            hours: HoursConfig::default(),
            rerank: RerankConfig::default(),
            floors: FloorsConfig::default(),
            guard: Guard::default(),
        }
    }

    /// `[review] days`, held in its bounds.
    pub fn review_days(&self) -> i64 {
        match self.review.days {
            Some(days) => days
                .clamp(*REVIEW_RANGE.start(), *REVIEW_RANGE.end())
                .into(),
            None => REVIEW_DAYS,
        }
    }

    /// What to say of each setting brain does not use as written.
    pub fn out_of_bounds(&self) -> Vec<String> {
        let days = self.review.days.filter(|d| !REVIEW_RANGE.contains(d));
        let days = days.map(|days| {
            format!(
                "[review] days = {days} is outside {}; brain uses {}",
                review_range(),
                self.review_days()
            )
        });
        let folders = self.guards.require_in.iter();
        let folders = folders
            .filter(|f| GuardsConfig::folder(&self.vault, f).is_none())
            .map(|f| {
                format!(
                    "[guards] require_in names {}, which is no folder inside your notes folder; \
                     brain checks no note for it",
                    f.display()
                )
            });
        let slips = self
            .rooms
            .unread_asks
            .as_ref()
            .filter(|r| crate::room::check_room(r).is_err());
        let slips = slips.map(|r| {
            format!("[rooms] unread_asks = \"{r}\" is no room name; brain posts no unread ask until it is one")
        });
        days.into_iter().chain(folders).chain(slips).collect()
    }

    /// Refuses `asker`, with `closed`, what the floor `of` picks keeps from it. The person is
    /// refused nothing, with a config or none.
    pub fn admit(
        dirs: &Dirs,
        asker: &Asker,
        of: fn(&FloorsConfig) -> Floor,
        closed: &str,
    ) -> anyhow::Result<()> {
        if !asker.meets_every_floor() {
            anyhow::ensure!(asker.meets(&of(&Config::load(dirs)?.floors)), "{closed}");
        }
        Ok(())
    }

    /// The config, or `None` when there is none yet; one that cannot be read is an error.
    pub fn find(dirs: &Dirs) -> anyhow::Result<Option<Config>> {
        let path = dirs.config.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut config: Config =
            toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        config.guard = Guard::load(&dirs.config);
        Ok(Some(config))
    }

    pub fn load(dirs: &Dirs) -> anyhow::Result<Config> {
        existing(Config::find(dirs)?)
    }

    /// The one way the config is written: what is there is read, changed and saved under the
    /// lock, so no writer drops what another just saved. Returns what was saved.
    pub fn update(
        dirs: &Dirs,
        change: impl FnOnce(Option<Config>) -> anyhow::Result<Config>,
    ) -> anyhow::Result<Config> {
        let _lock = Lock::acquire(&dirs.config.join(LOCK))
            .with_context(|| format!("locking {}", dirs.config.join(LOCK).display()))?;
        let config = change(Config::find(dirs)?)?;
        config.save(dirs)?;
        Ok(config)
    }

    /// `update` for a change to a config that must already be there: with none, nothing is made.
    pub fn edit(dirs: &Dirs, change: impl FnOnce(&mut Config)) -> anyhow::Result<Config> {
        Config::load(dirs)?;
        Config::update(dirs, |before| {
            let mut config = existing(before)?;
            change(&mut config);
            Ok(config)
        })
    }

    fn save(&self, dirs: &Dirs) -> anyhow::Result<()> {
        let text = toml::to_string(self)?;
        write_atomic(
            &dirs.config,
            Path::new(FILE),
            text.as_bytes(),
            Privacy::Normal,
        )?;
        Ok(())
    }
}

/// `before`, or what to say when there is no config.
fn existing(before: Option<Config>) -> anyhow::Result<Config> {
    match before {
        Some(config) => Ok(config),
        None => {
            bail!(
                "brain is not set up yet; run `brain setup`, or in your notes folder \
                 `brain init --me <your name>`"
            )
        }
    }
}

#[cfg(test)]
mod rerank_tests {
    use super::*;

    #[test]
    fn the_reranker_backend_is_auto_until_the_config_says_cpu() {
        let base = "vault = \"/v\"\nme = \"t\"\n";
        let config: Config = toml::from_str(base).unwrap();
        assert_eq!(config.rerank.backend, "auto");
        assert!(!toml::to_string(&config).unwrap().contains("rerank"));
        let config: Config =
            toml::from_str(&format!("{base}[rerank]\nbackend = \"cpu\"\n")).unwrap();
        assert_eq!(config.rerank.backend, "cpu");
        assert!(
            toml::to_string(&config)
                .unwrap()
                .contains("backend = \"cpu\"")
        );
    }
}

#[cfg(test)]
mod floors_tests {
    use brain_note::floor::Tier;

    use super::*;

    #[test]
    fn floors_are_read_by_name_and_saved_as_written() {
        let base = "vault = \"/v\"\nme = \"t\"\n";
        let read = |tables: &str| -> Config { toml::from_str(&format!("{base}{tables}")).unwrap() };
        let config = read("");
        assert!(config.floors.clients().is_open() && config.floors.hours().is_open());
        assert!(!toml::to_string(&config).unwrap().contains("floors"));
        let config = read("[floors.hours]\nmin_tier = \"commercial\"\n");
        assert!(config.floors.clients().is_open());
        assert_eq!(config.floors.hours().tier, Some(Tier::Commercial));
        // A name brain does not floor closes them all, and a save keeps it closing them.
        let config = read("[floors.supplier]\nmin_tier = \"consumer\"\n");
        let saved: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(saved.floors.clients(), Floor::owner_only());
        assert_eq!(saved.floors.hours(), Floor::owner_only());
    }
}
