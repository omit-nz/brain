use brain_index::db;
use brain_platform::screen::{FakeProbe, Frontmost, Privacy, WindowText};
use rusqlite::Connection;

use crate::{
    Attributor, Capturer, Key, MIGRATIONS, OCR_MIN_CHARS, Store, Tick, scrub_text, scrub_title,
    scrub_url,
};
use std::path::{Path, PathBuf};

const KEY: Key = Key([4; 32]);
const CHROME: &str = "com.google.Chrome";
const NOTION: &str = "notion.id";
const TERMINAL: &str = "com.apple.Terminal";
const WRAPPER: &str = "com.example.webwrapper";
const T: i64 = 1_800_000_000;
const PAGE: &str = "Quarterly plan for the Acme rollout, owners and dates for each milestone";
const READS: [&str; 4] = ["window_title", "browser_url", "window_text", "ocr_window"];

#[derive(Debug, PartialEq)]
struct Seg {
    bundle_id: String,
    title: String,
    url: String,
    private: bool,
    started_at: i64,
    ended_at: Option<i64>,
    company_id: Option<String>,
}

fn raw(dir: &Path) -> Connection {
    db::open_keyed(&dir.join(crate::FILE), MIGRATIONS, &KEY.0).unwrap()
}

fn setup() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("screen");
    Store::open(&path, &KEY).unwrap().set_enabled(true).unwrap();
    (d, path)
}

fn capturer(path: &Path) -> Capturer<FakeProbe> {
    Capturer::new(FakeProbe::default(), Store::open(path, &KEY).unwrap())
}

fn app(bundle_id: &str, pid: i32) -> Frontmost {
    Frontmost {
        bundle_id: bundle_id.into(),
        name: bundle_id.into(),
        pid,
    }
}

fn text(s: &str) -> Option<WindowText> {
    Some(WindowText {
        text: s.into(),
        ..Default::default()
    })
}

fn front(p: &mut FakeProbe, app: &Frontmost, secure: bool) {
    p.screen_locked.get_mut().push_back(false);
    p.idle_secs.get_mut().push_back(0);
    p.frontmost.push_back(Some(app.clone()));
    p.secure_input.get_mut().push_back(secure);
}

fn window(
    p: &mut FakeProbe,
    app: &Frontmost,
    title: &str,
    url: Option<&str>,
    body: Option<WindowText>,
) {
    front(p, app, false);
    p.privacy.push_back(Privacy::Normal);
    p.browser_url.extend(url.map(|u| Some(u.to_string())));
    p.window_title.push_back(Some(title.into()));
    p.window_text.push_back(body);
    p.frontmost.push_back(Some(app.clone()));
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some(title.into()));
    p.browser_url.extend(url.map(|u| Some(u.to_string())));
}

fn calls(c: &mut Capturer<FakeProbe>) -> Vec<&'static str> {
    c.probe().calls.borrow_mut().drain(..).collect()
}

fn no_reads(calls: &[&str]) {
    for read in READS {
        assert!(!calls.contains(&read), "{read} in {calls:?}");
    }
}

fn segments(path: &Path) -> Vec<Seg> {
    let conn = raw(path);
    let mut st = conn
        .prepare(
            "SELECT bundle_id, title, url, private, started_at, ended_at, company_id
             FROM screen_segments ORDER BY id",
        )
        .unwrap();
    st.query_map([], |r| {
        Ok(Seg {
            bundle_id: r.get(0)?,
            title: r.get(1)?,
            url: r.get(2)?,
            private: r.get(3)?,
            started_at: r.get(4)?,
            ended_at: r.get(5)?,
            company_id: r.get(6)?,
        })
    })
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}

fn texts(path: &Path) -> Vec<(String, String)> {
    let conn = raw(path);
    let mut st = conn
        .prepare("SELECT text, source FROM screen_text ORDER BY id")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn gated(bundle_id: &str, started_at: i64) -> Seg {
    Seg {
        bundle_id: bundle_id.into(),
        title: String::new(),
        url: String::new(),
        private: true,
        started_at,
        ended_at: None,
        company_id: None,
    }
}

fn read(bundle_id: &str, title: &str, url: &str, started_at: i64) -> Seg {
    Seg {
        bundle_id: bundle_id.into(),
        title: title.into(),
        url: url.into(),
        private: false,
        started_at,
        ended_at: None,
        company_id: None,
    }
}

#[test]
fn focus_change_closes_and_opens_segments() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    window(c.probe(), &app(TERMINAL, 2), "zsh", None, text(PAGE));
    c.tick(T + 10);

    let mut first = read(NOTION, "Plan", "", T);
    first.ended_at = Some(T + 10);
    assert_eq!(
        segments(&path),
        vec![first, read(TERMINAL, "zsh", "", T + 10)]
    );
    assert_eq!(texts(&path).len(), 2);
}

#[test]
fn a_sample_that_panics_leaves_the_next_one_capturing() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    *c.probe().panics.get_mut() = Some("frontmost");
    c.tick(T);
    window(c.probe(), &app(TERMINAL, 2), "zsh", None, text(PAGE));
    c.tick(T + 10);
    assert_eq!(segments(&path), vec![read(TERMINAL, "zsh", "", T + 10)]);
    assert_eq!(texts(&path).len(), 1);
}

#[test]
fn a_failure_that_repeats_is_said_once_and_its_end_once() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let mut said = Vec::new();
    for at in [T, T + 10] {
        *c.probe().panics.get_mut() = Some("frontmost");
        said.push(c.tick(at));
    }
    window(c.probe(), &app(TERMINAL, 2), "zsh", None, text(PAGE));
    said.push(c.tick(T + 20));
    window(c.probe(), &app(TERMINAL, 2), "zsh", None, text(PAGE));
    said.push(c.tick(T + 30));
    assert_eq!(
        said,
        vec![
            Tick::Failed("panicked: frontmost panicked".into()),
            Tick::Same,
            Tick::Recovered,
            Tick::Same
        ]
    );
}

#[test]
fn unchanged_text_is_not_stored_twice() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    for at in [T, T + 10] {
        window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
        c.tick(at);
    }
    assert_eq!(segments(&path), vec![read(NOTION, "Plan", "", T)]);
    assert_eq!(texts(&path), vec![(PAGE.into(), "ax".into())]);
}

#[test]
fn idle_ends_segment_and_reads_nothing() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    for at in (0..=200).step_by(10) {
        window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
        c.tick(T + at);
    }
    calls(&mut c);

    c.probe().screen_locked.get_mut().push_back(false);
    c.probe().idle_secs.get_mut().push_back(130);
    c.tick(T + 210);

    assert_eq!(calls(&mut c), vec!["screen_locked", "idle_secs"]);
    assert_eq!(segments(&path)[0].ended_at, Some(T + 80));
}

#[test]
fn a_long_gap_between_ticks_splits_the_segment() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    for at in [T, T + 10, T + 7210] {
        window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
        c.tick(at);
    }
    c.probe().screen_locked.get_mut().push_back(true);
    c.tick(T + 7212);

    let mut first = read(NOTION, "Plan", "", T);
    first.ended_at = Some(T + 10);
    let mut second = read(NOTION, "Plan", "", T + 7210);
    second.ended_at = Some(T + 7212);
    assert_eq!(segments(&path), vec![first, second]);
}

#[test]
fn a_close_after_a_short_gap_ends_one_sample_after_the_last_tick() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    c.probe().screen_locked.get_mut().push_back(true);
    c.tick(T + 25);
    assert_eq!(segments(&path)[0].ended_at, Some(T + 10));
}

#[test]
fn locked_screen_ends_segment() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    calls(&mut c);

    c.probe().screen_locked.get_mut().push_back(true);
    c.tick(T + 10);

    assert_eq!(calls(&mut c), vec!["screen_locked"]);
    assert_eq!(segments(&path)[0].ended_at, Some(T + 10));
}

#[test]
fn locked_screen_is_checked_before_any_ax_read() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    assert_eq!(calls(&mut c)[0], "screen_locked");

    c.probe().screen_locked.get_mut().push_back(true);
    c.probe().frontmost.push_back(Some(app(NOTION, 1)));
    c.probe().window_title.push_back(Some("Plan".into()));
    c.tick(T + 10);
    assert_eq!(calls(&mut c), vec!["screen_locked"]);
}

#[test]
fn secure_input_reads_no_title_url_or_text() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let chrome = app(CHROME, 1);
    front(c.probe(), &chrome, true);
    c.probe().privacy.push_back(Privacy::Normal);
    c.probe()
        .browser_url
        .push_back(Some("https://a.com/login".into()));
    c.probe().window_title.push_back(Some("Sign in".into()));
    c.probe().window_text.push_back(text(PAGE));
    c.tick(T);

    assert_eq!(
        calls(&mut c),
        vec!["screen_locked", "idle_secs", "frontmost", "secure_input"]
    );
    assert_eq!(segments(&path), vec![gated(CHROME, T)]);
    assert!(texts(&path).is_empty());
}

#[test]
fn switched_off_app_reads_no_title_url_or_text() {
    let (_d, path) = setup();
    let store = Store::open(&path, &KEY).unwrap();
    store.set_app_enabled(NOTION, false).unwrap();
    let mut c = capturer(&path);
    let notion = app(NOTION, 1);
    front(c.probe(), &notion, false);
    c.probe().privacy.push_back(Privacy::Normal);
    c.probe().window_title.push_back(Some("Plan".into()));
    c.probe().window_text.push_back(text(PAGE));
    c.tick(T);

    let calls = calls(&mut c);
    assert_eq!(calls.last(), Some(&"secure_input"));
    no_reads(&calls);
    assert_eq!(segments(&path), vec![gated(NOTION, T)]);
    assert!(texts(&path).is_empty());
}

fn private_window(privacy: Option<Privacy>) {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let chrome = app(CHROME, 1);
    front(c.probe(), &chrome, false);
    c.probe().privacy.extend(privacy);
    c.probe()
        .browser_url
        .push_back(Some("https://a.com/x".into()));
    c.probe()
        .window_title
        .push_back(Some("Secret – Incognito".into()));
    c.probe().window_text.push_back(text(PAGE));
    c.probe().ocr_window.push_back(Some(PAGE.into()));
    c.tick(T);

    let calls = calls(&mut c);
    assert_eq!(calls.last(), Some(&"privacy"));
    no_reads(&calls);
    assert_eq!(segments(&path), vec![gated(CHROME, T)]);
    assert!(texts(&path).is_empty());
}

#[test]
fn incognito_window_reads_no_title_url_or_text() {
    private_window(Some(Privacy::Private));
}

#[test]
fn unknown_privacy_reads_no_title_url_or_text() {
    private_window(Some(Privacy::Unknown));
    private_window(None);
}

#[test]
fn switched_off_domain_reads_no_title_or_text() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let chrome = app(CHROME, 1);
    front(c.probe(), &chrome, false);
    c.probe().privacy.push_back(Privacy::Normal);
    c.probe()
        .browser_url
        .push_back(Some("https://secure.anz.co.nz/accounts".into()));
    c.probe()
        .window_title
        .push_back(Some("ANZ – Accounts".into()));
    c.probe().window_text.push_back(text(PAGE));
    c.tick(T);

    let calls = calls(&mut c);
    assert_eq!(calls.iter().filter(|c| **c == "browser_url").count(), 1);
    assert_eq!(calls.last(), Some(&"browser_url"));
    assert!(!calls.contains(&"window_title"));
    assert!(!calls.contains(&"window_text"));
    assert_eq!(segments(&path), vec![gated(CHROME, T)]);
    assert!(texts(&path).is_empty());
}

fn tab_switch_mid_read(p: &mut FakeProbe, chrome: &Frontmost) {
    front(p, chrome, false);
    p.privacy.push_back(Privacy::Normal);
    p.browser_url.push_back(Some("a.com/x".into()));
    p.window_title.push_back(Some("ANZ – Accounts".into()));
    p.window_text
        .push_back(text("Everyday account balance $12,400.00 available"));
    p.ocr_window
        .push_back(Some("Everyday account balance".into()));
    p.frontmost.push_back(Some(chrome.clone()));
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some("ANZ – Accounts".into()));
    p.browser_url.push_back(Some("bank.co.nz/y".into()));
}

#[test]
fn url_changed_during_read_drops_text() {
    let (_d, path) = setup();
    Store::open(&path, &KEY)
        .unwrap()
        .set_domain("bank.co.nz", false)
        .unwrap();
    let mut c = capturer(&path);
    tab_switch_mid_read(c.probe(), &app(CHROME, 1));
    c.tick(T);

    let calls = calls(&mut c);
    assert!(calls.ends_with(&[
        "window_text",
        "ocr_window",
        "frontmost",
        "privacy",
        "window_title",
        "browser_url"
    ]));
    assert!(texts(&path).is_empty());
    assert_eq!(segments(&path), vec![gated(CHROME, T)]);
}

#[test]
fn url_change_reopens_segment_without_old_title() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let chrome = app(CHROME, 1);
    window(
        c.probe(),
        &chrome,
        "Work",
        Some("https://a.com/x"),
        text(PAGE),
    );
    c.tick(T);
    tab_switch_mid_read(c.probe(), &chrome);
    c.tick(T + 10);

    let mut work = read(CHROME, "Work", "https://a.com/x", T);
    work.ended_at = Some(T + 10);
    assert_eq!(segments(&path), vec![work, gated(CHROME, T + 10)]);
    assert!(segments(&path).iter().all(|s| !s.title.contains("ANZ")));
    assert_eq!(texts(&path), vec![(PAGE.into(), "ax".into())]);
}

#[test]
fn unreadable_url_reads_no_title_or_text() {
    for url in [
        None,
        Some("about:blank"),
        Some("chrome://newtab/"),
        Some(""),
    ] {
        let (_d, path) = setup();
        let mut c = capturer(&path);
        let chrome = app(CHROME, 1);
        front(c.probe(), &chrome, false);
        c.probe().privacy.push_back(Privacy::Normal);
        c.probe().browser_url.push_back(url.map(String::from));
        c.probe().window_title.push_back(Some("New Tab".into()));
        c.probe().window_text.push_back(text(PAGE));
        c.tick(T);

        let calls = calls(&mut c);
        assert_eq!(calls.last(), Some(&"browser_url"), "{url:?}");
        assert!(!calls.contains(&"window_title"), "{url:?}");
        assert!(!calls.contains(&"window_text"), "{url:?}");
        assert_eq!(segments(&path), vec![gated(CHROME, T)], "{url:?}");
    }
}

#[test]
fn uncatalogued_web_app_counts_as_private() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let wrapper = app(WRAPPER, 1);
    front(c.probe(), &wrapper, false);
    c.probe().privacy.push_back(Privacy::Normal);
    c.probe().web_area.push_back(true);
    c.probe()
        .window_title
        .push_back(Some("Inbox – Personal".into()));
    c.probe().window_text.push_back(text(PAGE));
    c.tick(T);

    let calls = calls(&mut c);
    assert_eq!(calls.last(), Some(&"web_area"));
    no_reads(&calls);
    assert_eq!(segments(&path), vec![gated(WRAPPER, T)]);

    let mut c = capturer(&path);
    window(c.probe(), &wrapper, "Canvas", None, text(PAGE));
    c.probe().web_area.extend([false, false]);
    c.tick(T + 10);
    assert_eq!(segments(&path)[1], read(WRAPPER, "Canvas", "", T + 10));
}

#[test]
fn segment_on_client_domain_gets_company_id() {
    let (_d, path) = setup();
    let mut c = capturer(&path).with_attributor(Attributor {
        domains: vec![("acme.co.nz".into(), "co_1".into())],
    });
    let chrome = app(CHROME, 1);
    window(
        c.probe(),
        &chrome,
        "Acme",
        Some("https://app.acme.co.nz/board"),
        text(PAGE),
    );
    c.tick(T);
    window(
        c.probe(),
        &chrome,
        "Other",
        Some("https://notacme.co.nz/"),
        text(PAGE),
    );
    c.tick(T + 10);

    let segs = segments(&path);
    assert_eq!(segs[0].company_id.as_deref(), Some("co_1"));
    assert_eq!(segs[1].company_id, None);
}

#[test]
fn rows_carry_uid_and_device() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);

    let conn = raw(&path);
    let ids = |sql: &str| -> (String, String) {
        conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    };
    let (seg_uid, seg_device) = ids("SELECT uid, device FROM screen_segments");
    let (text_uid, text_device) = ids("SELECT uid, device FROM screen_text");
    assert!(!seg_uid.is_empty() && !text_uid.is_empty());
    assert_ne!(seg_uid, text_uid);
    assert!(!seg_device.is_empty());
    assert_eq!(seg_device, text_device);
}

#[test]
fn private_window_focused_during_read_stores_nothing() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let notion = app(NOTION, 1);
    let p = c.probe();
    front(p, &notion, false);
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some("Private notes".into()));
    p.window_text.push_back(text(PAGE));
    p.frontmost.push_back(Some(app(CHROME, 2)));
    c.tick(T);

    let p = c.probe();
    front(p, &notion, false);
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some("Plan".into()));
    p.window_text.push_back(text(PAGE));
    p.frontmost.push_back(Some(notion.clone()));
    p.privacy.push_back(Privacy::Private);
    c.tick(T + 10);

    let p = c.probe();
    front(p, &notion, false);
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some("Plan".into()));
    p.window_text.push_back(text(PAGE));
    p.frontmost.push_back(Some(notion.clone()));
    p.privacy.push_back(Privacy::Normal);
    p.window_title.push_back(Some("Diary".into()));
    c.tick(T + 20);

    let p = c.probe();
    window(p, &notion, "Plan", None, text(PAGE));
    p.secure_input.get_mut().push_back(true);
    c.tick(T + 30);

    let p = c.probe();
    assert!(p.window_title.is_empty() && p.privacy.is_empty() && p.frontmost.is_empty());
    assert!(p.secure_input.get_mut().is_empty());
    assert_eq!(segments(&path), vec![gated(NOTION, T)]);
    assert!(texts(&path).is_empty());
}

#[test]
fn ocr_runs_once_per_segment_per_ax_text() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let short = "x".repeat(OCR_MIN_CHARS - 1);
    c.probe().ocr_window.push_back(Some(PAGE.into()));
    for at in [T, T + 10] {
        window(c.probe(), &app(NOTION, 1), "Plan", None, text(&short));
        c.tick(at);
    }

    let calls = calls(&mut c);
    assert_eq!(calls.iter().filter(|c| **c == "ocr_window").count(), 1);
    assert_eq!(texts(&path), vec![(PAGE.into(), "ocr".into())]);
}

#[test]
fn ocr_never_runs_while_a_text_field_has_focus() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let short = "x".repeat(OCR_MIN_CHARS - 1);
    c.probe().ocr_window.push_back(Some(PAGE.into()));
    let typing = WindowText {
        text: short,
        links: vec![],
        field_focused: true,
    };
    window(c.probe(), &app(NOTION, 1), "Sign in", None, Some(typing));
    c.tick(T);

    assert!(!calls(&mut c).contains(&"ocr_window"));
    assert!(texts(&path).is_empty());
}

#[test]
fn ocr_never_runs_when_gated() {
    let chrome = app(CHROME, 1);
    let (_d, path) = setup();
    let mut c = capturer(&path);
    front(c.probe(), &chrome, false);
    c.probe().privacy.push_back(Privacy::Private);
    c.probe().window_text.push_back(text("short"));
    c.probe().ocr_window.push_back(Some(PAGE.into()));
    c.tick(T);
    assert!(!calls(&mut c).contains(&"ocr_window"));
    assert!(texts(&path).is_empty());

    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &chrome, "Loading", Some("https://a.com/"), None);
    c.probe().ocr_window.push_back(Some(PAGE.into()));
    c.tick(T);
    assert!(!calls(&mut c).contains(&"ocr_window"));
    assert!(texts(&path).is_empty());
}

#[test]
fn paused_reads_nothing() {
    let (_d, path) = setup();
    let store = Store::open(&path, &KEY).unwrap();
    store.pause(T - 5, T + 100, "meeting").unwrap();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    assert!(calls(&mut c).is_empty());

    store.resume(T + 1).unwrap();
    store.set_enabled(false).unwrap();
    c.tick(T + 10);
    assert!(calls(&mut c).is_empty());
    assert!(segments(&path).is_empty());
}

#[test]
fn stored_title_url_and_text_are_scrubbed() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    let title = "Deploy key sk-ant-api03-abcDEF123456789xyz";
    let url = "https://user:pw@a.com/reset/8d7f6a/confirm?token=abc#f";
    let body = format!("{PAGE}\ncard 4111 1111 1111 1111 ok");
    window(c.probe(), &app(CHROME, 1), title, Some(url), text(&body));
    c.tick(T);

    let seg = &segments(&path)[0];
    assert_eq!(seg.title, scrub_title(title));
    assert_eq!(seg.url, scrub_url(url));
    assert!(!seg.title.contains("sk-ant") && !seg.url.contains("pw"));
    let (stored, _) = &texts(&path)[0];
    assert_eq!(stored, &scrub_text(&body, false));
    assert!(!stored.contains("4111"));
}

#[test]
fn terminal_text_uses_strict_scrub() {
    let (_d, path) = setup();
    let body = format!("{PAGE}\nexport TOKEN aB3dEfGhaB3dEfGhaB3d");
    assert_ne!(scrub_text(&body, true), scrub_text(&body, false));
    let mut c = capturer(&path);
    window(c.probe(), &app(TERMINAL, 1), "zsh", None, text(&body));
    c.tick(T);
    window(c.probe(), &app(NOTION, 2), "Plan", None, text(&body));
    c.tick(T + 10);

    let texts: Vec<String> = texts(&path).into_iter().map(|(t, _)| t).collect();
    assert_eq!(
        texts,
        vec![scrub_text(&body, true), scrub_text(&body, false)]
    );
}

#[test]
fn after_a_delete_takes_the_open_segment_the_next_tick_captures_the_window_afresh() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    let store = Store::open(&path, &KEY).unwrap();
    store.delete_range(T - 1, T + 1).unwrap();
    assert!(segments(&path).is_empty() && texts(&path).is_empty());

    c.reset();
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T + 10);
    assert_eq!(segments(&path), vec![read(NOTION, "Plan", "", T + 10)]);
    assert_eq!(texts(&path), vec![(PAGE.into(), "ax".into())]);
}

#[test]
fn a_reset_keeps_an_open_segment_the_delete_missed() {
    let (_d, path) = setup();
    let mut c = capturer(&path);
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T);
    Store::open(&path, &KEY)
        .unwrap()
        .delete_range(T - 100, T - 50)
        .unwrap();
    c.reset();
    window(c.probe(), &app(NOTION, 1), "Plan", None, text(PAGE));
    c.tick(T + 10);
    assert_eq!(segments(&path), vec![read(NOTION, "Plan", "", T)]);
    assert_eq!(texts(&path).len(), 1);
}
