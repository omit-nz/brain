//! Reads the window in front in stages and stops at the first gate, so a gated window is never
//! read past the stage that gated it. Each stage makes all of its calls, then gates.

use brain_platform::screen::{Frontmost, Privacy, Probe, split_web_url};

use crate::rules::{Rules, Unreadable};
use crate::types::Kind;

/// Idle this long, the person is away and nothing is read.
pub const IDLE_SECS: u64 = 120;

/// What the job knows before it asks the probe anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub on: bool,
    /// Set only while a pause holds at the sample's time.
    pub paused_until: Option<i64>,
    pub tray_held: bool,
    pub other_capturer: bool,
}

/// A window that passed every gate. `url` is `Some` for a browser and `None` for anything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub app: Frontmost,
    pub window_id: Option<u64>,
    pub title: String,
    pub url: Option<String>,
}

/// Why a window was not read. Carries nothing of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gated {
    Off,
    Paused,
    NoTray,
    OtherCapturer,
    Unreadable,
    Locked,
    Idle,
    SecureInput,
    /// On the never list: an app or a site. A never client or folder gates as
    /// [`Gated::Client`] or [`Gated::Folder`].
    Never(Kind),
    Sensitive,
    Password,
    Private,
    UnknownPrivacy,
    UncataloguedWeb,
    Client,
    Folder,
    NoAddress,
    /// The window changed while it was read (its app, its id or its title), none was in front,
    /// or it has no id to tell it from another window of its app: the sample is dropped.
    Changed,
    /// The window has no title, or one the probe could not read, which could name a never
    /// client or folder. A splash or a palette often has none, so it does not stop capture.
    NoTitle,
}

fn gate(gated: bool, why: Gated) -> Result<(), Gated> {
    if gated { Err(why) } else { Ok(()) }
}

pub fn read(
    probe: &mut dyn Probe,
    ctx: &Context,
    rules: &Result<Rules, Unreadable>,
) -> Result<Window, Gated> {
    gate(!ctx.on, Gated::Off)?;
    gate(ctx.paused_until.is_some(), Gated::Paused)?;
    gate(!ctx.tray_held, Gated::NoTray)?;
    gate(ctx.other_capturer, Gated::OtherCapturer)?;
    let rules = rules.as_ref().map_err(|_| Gated::Unreadable)?;

    let locked = probe.screen_locked();
    let idle = probe.idle_secs();
    gate(locked, Gated::Locked)?;
    gate(idle >= IDLE_SECS, Gated::Idle)?;

    let app = probe.frontmost().ok_or(Gated::Changed)?;
    let secure = probe.secure_input();
    let window_id = probe.window_id(&app);
    gate(secure, Gated::SecureInput)?;
    rules.app(&app.bundle_id).map_or(Ok(()), Err)?;

    let title = probe.window_title(&app);
    let password = probe.password_present(&app);
    let privacy = probe.privacy(&app);
    let web = probe.web_area(&app);
    let document = probe.document(&app);
    // An empty title is no title, whichever way the probe gave it.
    let title = title.filter(|t| !t.trim().is_empty());
    let title = title.ok_or(Gated::NoTitle)?;
    gate(password, Gated::Password)?;
    gate(privacy == Privacy::Private, Gated::Private)?;
    gate(privacy == Privacy::Unknown, Gated::UnknownPrivacy)?;
    gate(
        web && !rules.catalogued(&app.bundle_id),
        Gated::UncataloguedWeb,
    )?;
    rules.title(&title).map_or(Ok(()), Err)?;
    document
        .and_then(|d| rules.document(&d))
        .map_or(Ok(()), Err)?;

    let url = if rules.browser(&app.bundle_id) {
        let url = probe.browser_url(&app);
        let (host, path) = url.as_deref().and_then(web_page).ok_or(Gated::NoAddress)?;
        rules.site(&host, &path).map_or(Ok(()), Err)?;
        url
    } else {
        None
    };

    let again = probe.frontmost();
    let id_again = probe.window_id(&app);
    let password = probe.password_present(&app);
    // A tab is not a window: the title read again, after the address and the document, shows
    // a tab switched while they were read.
    let title_again = probe.window_title(&app);
    let same = again.is_some_and(|f| f.pid == app.pid && f.bundle_id == app.bundle_id);
    // A window with no id cannot be told from another window of its app.
    let changed = !same || window_id.is_none() || id_again != window_id;
    let changed = changed || title_again.as_deref() != Some(title.as_str());
    gate(changed, Gated::Changed)?;
    gate(password, Gated::Password)?;
    Ok(Window {
        app,
        window_id,
        title,
        url,
    })
}

/// The host and path of an http or https address; `None` for any other, or one that names no
/// host a page is on.
pub(crate) fn web_page(url: &str) -> Option<(String, String)> {
    let (host, path) = split_web_url(url)?;
    (host.contains('.') || host == "localhost").then(|| (host, path.to_string()))
}
