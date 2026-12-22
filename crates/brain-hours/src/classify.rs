//! Which client a closed segment of screen time was for, by rules over its metadata and what
//! the person's sessions recorded at the time. Nothing here reads a store: the caller hands the
//! signals in.

use std::path::Path;

use brain_index::sessions::Typed;
use brain_platform::screen::{domain_rule_matches, normalise_host, split_web_url};

use crate::directory::{Directory, DirectoryClient, Project, SignKind};
use crate::fold::fold;
use crate::lines::Line;
use crate::repo::{remote_form, resolve};
use crate::spans::{AppType, Put, Rule, Source, Span};
use crate::store::Hours;

/// How far back a typed turn still says where the person is working.
pub const SIGNAL_WINDOW_MS: i64 = 600_000;

/// Segments are cut where the clock shows a multiple of five minutes; a day starts on one.
pub const BLOCK_MS: i64 = 300_000;

/// A capture closes a segment after two idle minutes, so one longer than a day is a bad row, not
/// time at the screen, and so is one that ends before it starts or after now (its times are in
/// another unit): it is left unread, where cutting it would write a piece for every five minutes
/// of it.
pub const LONGEST_S: i64 = 24 * 3_600;

/// Whether a segment of a capture's file, its times in seconds, is time at the screen to count.
pub fn countable(started_at: i64, ended_at: i64, now: i64) -> bool {
    let long = ended_at.checked_sub(started_at);
    long.is_some_and(|long| (0..=LONGEST_S).contains(&long)) && ended_at <= now
}

/// A stretch one window was in front, as a capture closed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub uid: String,
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub private: bool,
    pub app_type: AppType,
}

/// What was recorded elsewhere around one moment.
#[derive(Debug, Clone, Default)]
pub struct Signals {
    /// What the person's sessions quote them deciding at the newest minute quoted.
    pub lines: Vec<Line>,
    /// The client each of those lines' rooms is for, as the room's client line names it.
    pub room_clients: Vec<(String, String)>,
    /// Where the person last typed into a session.
    pub typed: Option<Typed>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decision {
    pub client_id: Option<String>,
    pub project_id: Option<String>,
    pub rule: Option<Rule>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recorded {
    /// Spans written or left to stand, one per piece of the segment.
    pub pieces: u32,
    /// Those on a client.
    pub placed: u32,
}

/// One thing in the directory that fits, and how much of it did.
struct Fit<'a> {
    len: usize,
    client: &'a str,
    project: Option<&'a str>,
}

/// The longest fits as one, when they name one client: its project is the first they name.
fn longest<'a>(fits: Vec<Fit<'a>>) -> Option<Fit<'a>> {
    let len = fits.iter().map(|f| f.len).max()?;
    let mut best = fits.iter().filter(|f| f.len == len);
    let first = best.next()?;
    best.all(|f| f.client == first.client).then(|| Fit {
        len,
        client: first.client,
        project: fits.iter().filter(|f| f.len == len).find_map(|f| f.project),
    })
}

fn decided(fit: Fit, rule: Rule) -> Decision {
    Decision {
        client_id: Some(fit.client.to_string()),
        project_id: fit.project.map(String::from),
        rule: Some(rule),
    }
}

/// The projects still worked on, of clients still worked for.
fn projects(dir: &Directory) -> impl Iterator<Item = &Project> {
    let live = |p: &&Project| p.active && dir.client(&p.client_id).is_some_and(|c| c.active);
    dir.projects.iter().filter(live)
}

/// Every sign of `kind`, with the project it is a sign of.
fn signs(dir: &Directory, kind: SignKind) -> impl Iterator<Item = (&Project, &str)> {
    projects(dir).flat_map(move |p| {
        let of_kind = p.signs.iter().filter(move |s| s.kind == kind);
        of_kind.map(move |s| (p, s.value.as_str()))
    })
}

fn fit<'a>(len: usize, project: &'a Project) -> Fit<'a> {
    Fit {
        len,
        client: &project.client_id,
        project: Some(&project.id),
    }
}

/// The clients and projects folded `text` names by a whole word: a client's name, or a
/// project's word sign.
fn named<'a>(text: &str, dir: &'a Directory) -> Vec<Fit<'a>> {
    // A name of punctuation alone folds to one space, which every text holds.
    let holds = |name: &str| {
        let name = fold(name);
        name.len() > 1 && text.contains(&name)
    };
    let clients = dir.clients.iter().filter(|c| c.active && holds(&c.name));
    let clients = clients.map(|c| Fit {
        len: 0,
        client: &c.id,
        project: None,
    });
    let words = signs(dir, SignKind::Word).filter(|(_, word)| holds(word));
    clients.chain(words.map(|(p, _)| fit(0, p))).collect()
}

fn repository<'a>(typed: &Typed, dir: &'a Directory) -> Vec<Fit<'a>> {
    let Some(cwd) = typed.cwd.as_deref().map(Path::new) else {
        return Vec::new();
    };
    let repo = resolve(cwd);
    // A worktree deleted since is still under the folder its repository is kept in.
    let top = repo.as_ref().map_or(cwd, |r| r.top.as_path());
    let remote = repo.as_ref().and_then(|r| r.remote.as_deref());
    let fits = |sign: &str| match Path::new(sign).is_absolute() {
        true => top.starts_with(sign),
        false => remote == Some(remote_form(sign).as_str()),
    };
    let signs = signs(dir, SignKind::Repo).filter(|(_, sign)| fits(sign));
    signs.map(|(p, sign)| fit(sign.len(), p)).collect()
}

fn branch<'a>(typed: &Typed, dir: &'a Directory) -> Vec<Fit<'a>> {
    let branch = typed.branch.as_deref().unwrap_or_default();
    let signs = signs(dir, SignKind::Branch);
    let signs = signs.filter(|(_, prefix)| !prefix.is_empty() && branch.starts_with(prefix));
    signs.map(|(p, prefix)| fit(prefix.len(), p)).collect()
}

fn app<'a>(seg: &Segment, dir: &'a Directory) -> Vec<Fit<'a>> {
    let signs = signs(dir, SignKind::App);
    let signs =
        signs.filter(|(_, app)| !app.is_empty() && app.eq_ignore_ascii_case(&seg.bundle_id));
    signs.map(|(p, _)| fit(0, p)).collect()
}

/// A web address or a rule's, as compared: a browser reads `\` as `/`, as `split_web_url` does.
fn slashed(address: &str) -> String {
    address.replace('\\', "/").to_ascii_lowercase()
}

fn web<'a>(url: &str, dir: &'a Directory) -> Vec<Fit<'a>> {
    // A page with no host is no site's, whatever a rule left blank would match.
    let Some((host, path)) = split_web_url(url).filter(|(host, _)| !host.is_empty()) else {
        return Vec::new();
    };
    let path = slashed(path);
    let path = path.trim_start_matches('/');
    // How much of the page's address a host rule with a path under it covers.
    let covered = |rule: &str| {
        let rule = slashed(rule);
        let (rule_host, prefix) = rule.split_once('/').unwrap_or((&rule, ""));
        let prefix = prefix.trim_matches('/');
        let under = path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || prefix.is_empty() || rest.starts_with('/'));
        (domain_rule_matches(rule_host, &host) && under)
            .then(|| normalise_host(rule_host).len() + prefix.len())
    };
    let clients = dir.clients.iter().filter(|c| c.active);
    let domains = clients.flat_map(|c| {
        let lens = c.domains.iter().filter_map(|d| covered(d));
        lens.map(|len| Fit {
            len,
            client: &c.id,
            project: None,
        })
    });
    let signs = signs(dir, SignKind::Url);
    let signs = signs.filter_map(|(p, sign)| covered(sign).map(|len| fit(len, p)));
    domains.chain(signs).collect()
}

/// The client a room's client line names: `none` is no client, else a client's id as written,
/// else its folded name.
fn room_client<'a>(value: &str, dir: &'a Directory) -> Option<Fit<'a>> {
    let clients = || dir.clients.iter().filter(|c| c.active && value != "none");
    let name = fold(value);
    let by_id = clients().filter(|c| c.id == value);
    let by_name = clients().filter(|c| fold(&c.name) == name);
    let fit = |c: &'a DirectoryClient| Fit {
        len: 0,
        client: &c.id,
        project: None,
    };
    longest(by_id.map(fit).collect()).or_else(|| longest(by_name.map(fit).collect()))
}

/// What the lines say: each gives the one client its words name, else its room's client, and
/// they decide when those that give one give the same.
fn lines<'a>(signals: &Signals, dir: &'a Directory) -> Vec<Fit<'a>> {
    let gives = |line: &Line| {
        longest(named(&fold(&line.text), dir)).or_else(|| {
            let rooms = &signals.room_clients;
            let (_, value) = rooms.iter().find(|(room, _)| *room == line.room)?;
            room_client(value, dir)
        })
    };
    signals.lines.iter().filter_map(gives).collect()
}

/// The client `seg` was for, by the first rule that decides: what the person's sessions quote
/// them deciding, the repository the person typed into, that session's branch, the page's
/// address, the window title's words, the app. A quote, and what was typed into a session, place
/// only a terminal or an editor; the app never places either.
pub fn classify(seg: &Segment, dir: &Directory, signals: &Signals) -> Decision {
    if seg.private {
        return Decision::default();
    }
    let places = |rule: Rule| rule.places(seg.app_type);
    let typed = signals.typed.as_ref().filter(|_| places(Rule::Repository));
    let by = |fits, rule| longest(fits).map(|fit| decided(fit, rule));
    None.or_else(|| by(places(Rule::Line).then(|| lines(signals, dir))?, Rule::Line))
        .or_else(|| by(repository(typed?, dir), Rule::Repository))
        .or_else(|| by(branch(typed?, dir), Rule::Branch))
        .or_else(|| by(web(&seg.url, dir), Rule::Web))
        .or_else(|| by(named(&fold(&seg.title), dir), Rule::Title))
        .or_else(|| by(places(Rule::App).then(|| app(seg, dir))?, Rule::App))
        .unwrap_or_default()
}

/// Writes `seg` as spans, one per five-minute block it reaches into, each placed by the signals
/// at its own end; a span's key is `<key_prefix>:<uid>:<its start>`, so the same segment again
/// replaces them. A private segment is not counted. A failure of `signals` is returned with that
/// piece unwritten, never written as unassigned.
pub fn record(
    seg: &Segment,
    key_prefix: &str,
    dir: &Directory,
    hours: &Hours,
    now_ms: i64,
    signals: impl Fn(i64) -> anyhow::Result<Signals>,
) -> anyhow::Result<Recorded> {
    pieces(seg, key_prefix, dir, hours, now_ms, signals, true)
}

/// `record`, with a piece the rules leave undecided left unwritten, for a model to fill later.
pub fn record_decided(
    seg: &Segment,
    key_prefix: &str,
    dir: &Directory,
    hours: &Hours,
    now_ms: i64,
    signals: impl Fn(i64) -> anyhow::Result<Signals>,
) -> anyhow::Result<Recorded> {
    pieces(seg, key_prefix, dir, hours, now_ms, signals, false)
}

/// `record`'s one body. `undecided` writes a piece the rules leave undecided as unassigned; without
/// it such a piece is written only over a span its key already holds, so that span is read again
/// as `put_span` reads any. Time the person took back is cut out first.
fn pieces(
    seg: &Segment,
    key_prefix: &str,
    dir: &Directory,
    hours: &Hours,
    now_ms: i64,
    signals: impl Fn(i64) -> anyhow::Result<Signals>,
    undecided: bool,
) -> anyhow::Result<Recorded> {
    let mut out = Recorded::default();
    if seg.private || seg.started_at_ms >= seg.ended_at_ms {
        return Ok(out);
    }
    let mut start = seg.started_at_ms;
    while start < seg.ended_at_ms {
        let end = seg
            .ended_at_ms
            .min((start.div_euclid(BLOCK_MS) + 1) * BLOCK_MS);
        // Time taken back is cut out of the block's piece; each part left is written under the
        // name a delete left on the row that covers it, so no older row of the piece stays.
        let key = format!("{key_prefix}:{}:{start}", seg.uid);
        let parts = hours.not_forgotten(start, end)?;
        let names = hours.part_names(&key, &parts)?;
        for ((from, to), this) in parts.into_iter().zip(names) {
            let piece = Segment {
                started_at_ms: from,
                ended_at_ms: to,
                ..seg.clone()
            };
            let decision = classify(&piece, dir, &signals(to)?);
            let placed = decision.client_id.is_some();
            if !placed && !undecided && !hours.has_span(&this)? {
                continue;
            }
            let put = hours.put_span(&Span {
                key: this,
                start_ms: from,
                end_ms: to,
                client_id: decision.client_id,
                project_id: decision.project_id,
                out: false,
                app_type: seg.app_type,
                source: Source::Rules,
                rule: decision.rule,
                written_at_ms: now_ms,
            })?;
            match put {
                Put::Written | Put::Replaced => {
                    out.pieces += 1;
                    out.placed += u32::from(placed);
                }
                Put::Kept => {
                    out.pieces += 1;
                    out.placed += 1;
                }
                Put::Locked | Put::Off => {}
            }
        }
        start = end;
    }
    Ok(out)
}
