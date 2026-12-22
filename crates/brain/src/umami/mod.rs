//! A person's own self hosted Umami, read by brain through a share link: how many visited their
//! website in a week, and where from. Read only. `connect` takes the link once, checks it, keeps
//! it in the system's secret store and saves the pages the person wants always shown; `pull`
//! writes a week's visits into one note. The link is the secret: anyone holding it reads the
//! site's totals. It is never logged, shown or written to a file, and neither is the token each
//! pull is given.

pub(crate) mod client;
mod note;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_more;
#[cfg(test)]
mod tests_pull;

use std::fmt;
use std::io::{self, Write};

use brain_platform::dirs::Dirs;
use brain_platform::secret;
use zeroize::Zeroizing;

use crate::cli::plural;
use crate::config::Config;
use crate::feed::{Before, Index, Input, Typed, Week, Words, answer};
use crate::out::terminal;
use client::{Client, PATHS, SOURCES, Transport};

/// The name the link is kept under, under the feeds' service, apart from Zernio's key.
pub(crate) const SECRET: &str = "umami-share-link";
const WORDS: Words = Words {
    secret: "link",
    choice: "pages",
};
/// Pages the person may name.
const MOST_PAGES: usize = 20;
/// The span `connect` asks the overview for, to see that the share shows it: the last minute.
pub(crate) const OVERVIEW_SPAN_MS: i64 = 60_000;

/// A share link, `https://<host>[/<path>]/share/<code>`. It shows as `Link(..)`, and its buffer
/// is zeroed when dropped.
#[derive(Clone)]
pub(crate) struct Link {
    text: Zeroizing<String>,
    /// Where `/share/` starts.
    share: usize,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Link(..)")
    }
}

impl Link {
    /// The link as typed or copied from the open share page: the code ends at the next `/`,
    /// `?` or `#`, and only the link up to there is kept. A host that the HTTP client reads
    /// another way than it is typed (in lower case) is refused, and so is a path with `/share/`
    /// twice or with a slash just before it, so the code is the one part brain keeps out of what
    /// it says.
    pub(crate) fn parse(line: &str) -> anyhow::Result<Link> {
        let text = line.trim();
        anyhow::ensure!(!text.is_empty(), "no link was given");
        let shape = "that does not look like an Umami share link: it is one line, such as \
                     https://stats.example.org/share/AbC123de";
        anyhow::ensure!(
            text.len() <= 2048 && text.bytes().all(|b| b.is_ascii_graphic()),
            shape
        );
        let rest = text.strip_prefix("https://").ok_or_else(|| {
            anyhow::anyhow!("brain reads a share link only over https: it starts with https://")
        })?;
        let head = text.split(['?', '#']).next().unwrap_or_default();
        let share = head
            .rfind("/share/")
            .ok_or_else(|| anyhow::anyhow!(shape))?;
        let host = rest.split('/').next().unwrap_or_default();
        let tail = &text[share + "/share/".len()..];
        let code = tail.split(['/', '?', '#']).next().unwrap_or_default();
        anyhow::ensure!(
            share > "https://".len()
                && client::host_as_typed(text, host)
                && head.matches("/share/").count() == 1
                && !text[..share].ends_with('/')
                && !text[..share].contains('\\')
                && !code.is_empty()
                && code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            shape
        );
        // brain takes the code out of all it says; a short one would take ordinary words too.
        anyhow::ensure!(
            code.len() >= 8,
            "this share link's code is too short for brain to keep it out of what it says; make \
             a new share link in Umami"
        );
        Ok(Link {
            text: Zeroizing::new(text[..share + "/share/".len() + code.len()].to_string()),
            share,
        })
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Everything before `/share/`: the host and any path a self hosted Umami sits under.
    pub(crate) fn base(&self) -> &str {
        &self.text[..self.share]
    }

    pub(crate) fn code(&self) -> &str {
        &self.text[self.share + "/share/".len()..]
    }

    /// The host alone, which is shown; the code never is.
    pub(crate) fn host(&self) -> &str {
        let rest = &self.text["https://".len()..];
        rest.split('/').next().unwrap_or_default()
    }
}

/// Where the link is kept: the system's secret store, or a fake in tests.
pub(crate) trait Secrets {
    fn store(&self, link: &Link) -> io::Result<()>;
    fn load(&self) -> io::Result<Option<Link>>;
    fn forget(&self) -> io::Result<()>;
}

pub(crate) struct SystemSecrets<'a>(pub &'a dyn crate::feed::Items);

impl Secrets for SystemSecrets<'_> {
    fn store(&self, link: &Link) -> io::Result<()> {
        self.0
            .store(secret::Service::Feed, SECRET, link.text().as_bytes())
    }

    fn load(&self) -> io::Result<Option<Link>> {
        let Some(bytes) = self.0.load(secret::Service::Feed, SECRET)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| io::Error::other("the kept Umami link is not text"))?;
        Link::parse(text)
            .map(Some)
            .map_err(|_| io::Error::other("the kept Umami link is not one brain can use"))
    }

    fn forget(&self) -> io::Result<()> {
        self.0.forget(secret::Service::Feed, SECRET)
    }
}

/// The pages typed at `connect`, apart by spaces or commas, or `none`: each starts with `/`, as
/// it reads on the page. What was typed is never repeated back, since a link pasted twice would
/// be it.
fn pages(answer: &str, link: &Link) -> anyhow::Result<Vec<String>> {
    let answer = answer.trim();
    anyhow::ensure!(!answer.is_empty(), "type the pages to always show, or none");
    if answer.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut out: Vec<String> = Vec::new();
    for word in answer.split([' ', ',', '\t']).filter(|w| !w.is_empty()) {
        anyhow::ensure!(
            word.starts_with('/'),
            "each page starts with /, such as /thank-you"
        );
        anyhow::ensure!(
            !word.contains(['?', '#', '%']),
            "type each page as it reads on the page, without ?, # or %"
        );
        anyhow::ensure!(
            !word.contains(link.code()),
            "a page holds the share link's code; type the pages alone"
        );
        let page = note::path(word);
        if !out.contains(&page) {
            out.push(page);
        }
    }
    // Only commas is no answer either.
    anyhow::ensure!(!out.is_empty(), "type the pages to always show, or none");
    anyhow::ensure!(out.len() <= MOST_PAGES, "name at most {MOST_PAGES} pages");
    Ok(out)
}

/// Takes the link from `input`, checks it with the Umami it names, and takes which pages to
/// always show. Only once all of that is right is the link kept and the pages saved; a connect
/// that stops anywhere leaves the earlier link and pages as they were, as Zernio's does.
pub(crate) fn connect(
    dirs: &Dirs,
    transport: &dyn Transport,
    secrets: &dyn Secrets,
    now: jiff::Timestamp,
    input: &mut dyn Input,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<String>> {
    // Read before the prompt: the store can open a dialog of its own.
    let before = Before::of(secrets.load());
    writeln!(
        out,
        "Paste your Umami website's share link (https://.../share/...) and press Enter. It is \
         checked with that Umami and then kept in this computer's secret store."
    )?;
    out.flush()?;
    let typed = input.key().map_err(|e| match e.kind() {
        io::ErrorKind::Interrupted => before.stopped(&WORDS, "stopped with Ctrl-C"),
        _ => e.into(),
    })?;
    let link = Link::parse(&typed).map_err(|e| before.stopped(&WORDS, e))?;
    let host = terminal(link.host());
    writeln!(out, "Checking the link with {host}.")?;
    out.flush()?;
    let client = Client {
        transport,
        link: &link,
    };
    // Its errors have the link, the code and the token out already. A share that does not show
    // the overview is refused here, before it replaces a link that works: every pull would fail.
    let share = client.share().map_err(|e| before.stopped(&WORDS, e))?;
    let to = now.as_millisecond();
    client
        .stats(&share, (to - OVERVIEW_SPAN_MS, to))
        .map_err(|e| before.stopped(&WORDS, e))?;
    writeln!(
        out,
        "Umami at {host} shares one website. Pages to always show, such as /thank-you, apart by \
         spaces, or none. Press Enter."
    )?;
    out.flush()?;
    let typed = answer(input)?;
    if typed.is_empty() {
        return Err(before.stopped(&WORDS, "the input ended before the pages were given"));
    }
    let chosen = pages(&typed, &link).map_err(|e| before.stopped(&WORDS, e))?;
    secrets.store(&link).map_err(|e| {
        before.stopped(
            &WORDS,
            format!(
                "brain keeps the link only in this computer's secret store, and it could not: {e}"
            ),
        )
    })?;
    if let Err(e) = Config::edit(dirs, |c| c.feed.umami.pages = chosen.clone()) {
        let saved = format!("the pages could not be saved in the config ({e:#})");
        return Err(before.put_back(&WORDS, saved, |old| secrets.store(old), || secrets.forget()));
    }
    writeln!(
        out,
        "Connected. brain reads {host}, with {} you named.",
        plural(chosen.len(), "page")
    )?;
    Ok(chosen)
}

/// `brain feed umami connect`.
pub(crate) fn run_connect(dirs: &Dirs, now: jiff::Timestamp) -> anyhow::Result<()> {
    Config::load(dirs)?;
    connect(
        dirs,
        &client::Http::new()?,
        &SystemSecrets(&crate::feed::System(dirs)),
        now,
        &mut Typed,
        &mut io::stdout(),
    )?;
    Ok(())
}

/// `brain feed umami pull`: the week's note into the vault, then the index reads it.
pub(crate) fn run_pull(
    dirs: &Dirs,
    clock: &dyn brain_platform::clock::Clock,
    week: Option<jiff::civil::Date>,
) -> anyhow::Result<()> {
    let now = clock.now();
    pull_and_save(
        dirs,
        &client::Http::new()?,
        &SystemSecrets(&crate::feed::System(dirs)),
        now,
        &jiff::tz::TimeZone::system(),
        week,
        &mut io::stdout(),
        &mut crate::feed::reindex(dirs, now),
    )
}

/// Reads the week of `week` (the last whole one if none) and writes its note. All three answers
/// are needed: if one fails, nothing is written and a note already there stays as it was.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pull_and_save(
    dirs: &Dirs,
    transport: &dyn Transport,
    secrets: &dyn Secrets,
    now: jiff::Timestamp,
    tz: &jiff::tz::TimeZone,
    week: Option<jiff::civil::Date>,
    out: &mut dyn Write,
    index: &mut Index,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let Some(link) = secrets.load()? else {
        anyhow::bail!("Umami is not connected yet: run brain feed umami connect first");
    };
    let vault = brain_note::Vault::open(&config.vault)?;
    let week = Week::asked(week, now, tz);
    let span = week.millis(tz)?;
    let label = week.label();
    anyhow::ensure!(
        now.as_millisecond() >= span.0,
        "the week {label} has not begun; nothing was written"
    );
    let over = now.as_millisecond() > span.1;
    let client = Client {
        transport,
        link: &link,
    };
    let read = (|| {
        // A token for this pull alone, dropped with it.
        let share = client.share()?;
        Ok::<_, client::Error>(note::Read {
            website: share.website().to_string(),
            stats: client.stats(&share, span)?,
            paths: client.metrics(&share, PATHS, span)?,
            sources: client.metrics(&share, SOURCES, span)?,
        })
    })()
    .map_err(|e| anyhow::anyhow!("{e}; nothing was written"))?;
    let s = &read.stats;
    let n = |count: u64, word: &str| plural(usize::try_from(count).unwrap_or(usize::MAX), word);
    writeln!(
        out,
        "Umami, week {label}: {}, {}, {}.",
        n(s.visits, "visit"),
        n(s.visitors, "visitor"),
        n(s.views, "page view")
    )?;
    if !over {
        writeln!(out, "This week is not over; read it again after Sunday.")?;
    }
    let rendered = note::render(&note::Parts {
        read: &read,
        week,
        over,
        pages: &config.feed.umami.pages,
        host: link.host(),
        now,
        tz,
        me: &config.me,
    })?;
    crate::feed::save_and_say(dirs, &vault, &rendered, out, index, |root| {
        note::save(root, &rendered, &read)
    })
}
