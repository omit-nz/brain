//! `brain screen` and `brain tray` (plan Task 6c), driven through their seams with fakes, and
//! through the binary for what the binary alone shows: what help lists, what parses, what refuses.

use std::cell::{Cell, RefCell};
use std::io;

use anyhow::{Result, anyhow};
use brain::screen_cmd::{
    self, Asker, Counts, Front, Here, Kind, LoginItem, Screen, ScreenAction, TrayAction,
};
use brain_hours::{Directory, DirectoryClient};
use brain_platform::dialog::{Answer, Ask};
use brain_platform::screen::Frontmost;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use jiff::Zoned;
use jiff::tz::{self, TimeZone};
use serde_json::{Value, json};

use crate::Home;
use crate::mcp::{Mcp, indexed};

const CANARY_APP: &str = "Canary Ledger Pro";
const CANARY_ID: &str = "com.example.canaryledger";
const CANARY_TITLE: &str = "Quarterly canary-title for Harbourside Joinery";
const CANARY_URL: &str = "https://canary-address.example.com/harbourside";

/// A brave browser's id here, as the catalogue knows it on each OS.
const BROWSER: &str = if cfg!(target_os = "macos") {
    "com.brave.Browser"
} else if cfg!(windows) {
    "brave.exe"
} else {
    "brave-browser"
};

/// A store in memory, as the commands write it, with what capture would have put in it.
#[derive(Default)]
struct FakeScreen {
    on: Cell<bool>,
    paused: RefCell<Vec<(i64, i64)>>,
    /// Segments as capture keeps them: start, title, address, app.
    segments: RefCell<Vec<(i64, String, String, String)>>,
    marks: RefCell<Vec<(i64, Option<String>)>>,
    never: RefCell<Vec<(Kind, String, Vec<String>)>>,
    sensitive_on: RefCell<Vec<(Kind, String)>>,
    log: RefCell<Vec<&'static str>>,
}

impl FakeScreen {
    fn captured(&self, at: i64) {
        self.segments.borrow_mut().push((
            at,
            CANARY_TITLE.into(),
            CANARY_URL.into(),
            CANARY_APP.into(),
        ));
    }
}

impl Screen for &FakeScreen {
    fn is_on(&self) -> Result<bool> {
        Ok(self.on.get())
    }
    fn set_on(&self, on: bool) -> Result<()> {
        self.log.borrow_mut().push(if on { "on" } else { "off" });
        self.on.set(on);
        Ok(())
    }
    fn pause(&self, now: i64, until: i64) -> Result<()> {
        self.paused.borrow_mut().push((now, until));
        Ok(())
    }
    fn resume(&self, now: i64) -> Result<()> {
        for p in self.paused.borrow_mut().iter_mut() {
            p.1 = p.1.min(now);
        }
        Ok(())
    }
    fn paused_until(&self, now: i64) -> Result<Option<i64>> {
        Ok(self
            .paused
            .borrow()
            .iter()
            .filter(|(from, to)| *from <= now && now < *to)
            .map(|p| p.1)
            .max())
    }
    fn forget(&self, from: i64, to: i64) -> Result<()> {
        let inside = |at: i64| from <= at && at < to;
        self.segments.borrow_mut().retain(|s| !inside(s.0));
        self.marks.borrow_mut().retain(|m| !inside(m.0));
        Ok(())
    }
    fn forget_all(&self) -> Result<()> {
        self.segments.borrow_mut().clear();
        self.marks.borrow_mut().clear();
        Ok(())
    }
    fn never(&self, kind: Kind, key: &str, names: &[String]) -> Result<()> {
        self.never
            .borrow_mut()
            .push((kind, key.into(), names.to_vec()));
        Ok(())
    }
    fn again(&self, kind: Kind, key: &str) -> Result<bool> {
        let mut never = self.never.borrow_mut();
        let before = never.len();
        never.retain(|(k, n, _)| !(*k == kind && n == key));
        Ok(never.len() < before)
    }
    fn sensitive_on(&self, kind: Kind, key: &str) -> Result<()> {
        self.sensitive_on.borrow_mut().push((kind, key.into()));
        Ok(())
    }
    fn never_list(&self) -> Result<Vec<(Kind, String)>> {
        Ok(self
            .never
            .borrow()
            .iter()
            .map(|(k, n, _)| (*k, n.clone()))
            .collect())
    }
    fn mark(&self, at: i64, tag: Option<&str>) -> Result<()> {
        self.marks.borrow_mut().push((at, tag.map(str::to_string)));
        Ok(())
    }
    fn tag_last(&self, tag: &str) -> Result<bool> {
        Ok(self
            .marks
            .borrow_mut()
            .last_mut()
            .map(|m| m.1 = Some(tag.into()))
            .is_some())
    }
    fn tags(&self, n: usize) -> Result<Vec<String>> {
        let mut seen: Vec<String> = Vec::new();
        for (_, tag) in self.marks.borrow().iter().rev() {
            if let Some(t) = tag
                && !seen.contains(t)
            {
                seen.push(t.clone());
            }
        }
        seen.truncate(n);
        Ok(seen)
    }
    fn counts(&self, from: i64, to: i64) -> Result<Counts> {
        let inside = |at: i64| from <= at && at < to;
        let marks = self.marks.borrow();
        Ok(Counts {
            segments: self
                .segments
                .borrow()
                .iter()
                .filter(|s| inside(s.0))
                .count() as u64,
            marks: marks.iter().filter(|m| inside(m.0)).count() as u64,
            untagged: marks
                .iter()
                .filter(|m| inside(m.0) && m.1.is_none())
                .count() as u64,
        })
    }
}

struct FakeFront {
    app: Option<Frontmost>,
    url: Option<String>,
    readable: bool,
}

impl Default for FakeFront {
    fn default() -> FakeFront {
        FakeFront {
            app: Some(Frontmost {
                bundle_id: CANARY_ID.into(),
                name: CANARY_APP.into(),
                pid: 7,
            }),
            url: None,
            readable: true,
        }
    }
}

impl Front for FakeFront {
    fn app(&mut self) -> Option<Frontmost> {
        self.app.clone()
    }
    fn url(&mut self) -> Option<String> {
        self.url.clone()
    }
    fn readable(&mut self) -> Result<bool> {
        Ok(self.readable)
    }
}

#[derive(Default)]
struct FakeTray {
    registered: Cell<bool>,
    log: RefCell<Vec<&'static str>>,
}

impl LoginItem for FakeTray {
    fn registered(&self) -> Result<bool> {
        Ok(self.registered.get())
    }
    fn start(&self) -> Result<()> {
        self.log.borrow_mut().push("start");
        self.registered.set(true);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.log.borrow_mut().push("stop");
        self.registered.set(false);
        Ok(())
    }
}

struct FakeAsker {
    can: bool,
    answer: Cell<Answer>,
    asked: RefCell<Vec<String>>,
}

impl FakeAsker {
    fn answering(answer: Answer) -> FakeAsker {
        FakeAsker {
            can: true,
            answer: Cell::new(answer),
            asked: RefCell::default(),
        }
    }
}

impl Asker for FakeAsker {
    fn can_ask(&self) -> bool {
        self.can
    }
    fn ask(&self, ask: &Ask<'_>) -> io::Result<Answer> {
        let Ask::Confirm { text, .. } = ask else {
            return Err(io::Error::other("only a yes or no"));
        };
        self.asked.borrow_mut().push(text.to_string());
        Ok(self.answer.get())
    }
}

/// Everything a command reaches, faked, at a time in a fixed zone of UTC+13.
struct World {
    screen: FakeScreen,
    front: FakeFront,
    tray: FakeTray,
    asker: FakeAsker,
    directory: Directory,
    ready: bool,
    now: Zoned,
}

fn at(civil: &str) -> Zoned {
    civil
        .parse::<jiff::civil::DateTime>()
        .unwrap()
        .to_zoned(TimeZone::fixed(tz::offset(13)))
        .unwrap()
}

impl World {
    fn new() -> World {
        World {
            screen: FakeScreen::default(),
            front: FakeFront::default(),
            tray: FakeTray::default(),
            asker: FakeAsker::answering(Answer::Yes),
            directory: Directory {
                clients: vec![DirectoryClient {
                    id: "harbourside".into(),
                    name: "Harbourside Joinery".into(),
                    active: true,
                    domains: vec!["harbourside-joinery.example".into()],
                    contacts: vec!["Pat Kowhai".into()],
                }],
                projects: vec![],
            },
            ready: true,
            now: at("2026-12-21T10:00"),
        }
    }

    fn ms(&self) -> i64 {
        self.now.timestamp().as_millisecond()
    }

    /// `brain screen <args>`, parsed by the command's own definition.
    fn run(&mut self, args: &[&str]) -> Result<String> {
        let action = parse(args).map_err(|e| anyhow!("{e}"))?;
        let screen = &self.screen;
        let open = || -> Result<Box<dyn Screen + '_>> { Ok(Box::new(screen)) };
        let directory = self.directory.clone();
        let directory = move || -> Result<Directory> { Ok(directory.clone()) };
        screen_cmd::screen(
            action,
            &mut Here {
                ready: self.ready,
                screen: &open,
                front: &mut self.front,
                tray: &self.tray,
                asker: &self.asker,
                directory: &directory,
                now: self.now.clone(),
            },
        )
    }
}

#[derive(Parser)]
#[command(name = "screen")]
struct ScreenCli {
    #[command(subcommand)]
    action: ScreenAction,
}

fn parse(args: &[&str]) -> Result<ScreenAction, clap::Error> {
    let matches = ScreenCli::command()
        .try_get_matches_from(std::iter::once("screen").chain(args.iter().copied()))?;
    Ok(ScreenCli::from_arg_matches(&matches)?.action)
}

#[test]
fn turning_on_asks_once_and_needs_the_tray() {
    let mut w = World::new();
    assert_eq!(w.run(&["on"]).unwrap(), "screen context: on");
    assert_eq!(w.asker.asked.borrow().len(), 1);
    assert!(w.asker.asked.borrow()[0].contains("private record of what is on your screen"));
    // The tray's item was off, so it starts before the switch is written.
    assert_eq!(*w.tray.log.borrow(), ["start"]);
    assert_eq!(*w.screen.log.borrow(), ["on"]);
    w.run(&["on"]).unwrap();
    assert_eq!(w.asker.asked.borrow().len(), 1, "asked once");
    assert_eq!(*w.tray.log.borrow(), ["start"], "a running tray is left");

    let mut w = World::new();
    w.asker.answer.set(Answer::No);
    assert_eq!(w.run(&["on"]).unwrap(), "screen context: still off");
    assert!(!w.screen.on.get());
    assert!(w.tray.log.borrow().is_empty());
}

#[test]
fn the_tray_starts_with_brain() {
    let tray = FakeTray::default();
    assert!(!screen_cmd::start_with_brain(&tray, false).unwrap());
    assert!(tray.log.borrow().is_empty(), "not before it is released");
    assert!(screen_cmd::start_with_brain(&tray, true).unwrap());
    assert!(screen_cmd::restart_with_brain(&tray, true).unwrap());
    assert_eq!(*tray.log.borrow(), ["start", "start"]);
    screen_cmd::tray(TrayAction::Off, &tray, true).unwrap();
    assert!(!tray.registered.get());
    assert!(
        !screen_cmd::restart_with_brain(&tray, true).unwrap(),
        "an update leaves a hidden tray hidden"
    );
    screen_cmd::tray(TrayAction::On, &tray, true).unwrap();
    assert!(tray.registered.get(), "`brain tray on` brings it back");
    assert_eq!(*tray.log.borrow(), ["start", "start", "stop", "start"]);
}

#[test]
fn no_way_to_ask_keeps_it_off() {
    let mut w = World::new();
    w.asker.can = false;
    let e = w.run(&["on"]).unwrap_err().to_string();
    assert!(e.contains("cannot open one; it stays off"), "{e}");
    assert!(!w.screen.on.get());
    assert!(w.screen.log.borrow().is_empty());
    assert!(w.tray.log.borrow().is_empty());
}

#[test]
fn off_leaves_the_tray_and_off_delete_empties_the_store() {
    let mut w = World::new();
    w.run(&["on"]).unwrap();
    w.screen.captured(w.ms() - 1000);
    w.run(&["mark"]).unwrap();
    w.asker.answer.set(Answer::No);
    w.run(&["off"]).unwrap();
    assert!(!w.screen.on.get());
    assert_eq!(w.screen.segments.borrow().len(), 1, "a no keeps it");
    assert!(w.tray.registered.get(), "off leaves the tray");

    let asked = w.asker.asked.borrow().len();
    w.run(&["off", "--delete"]).unwrap();
    assert_eq!(w.asker.asked.borrow().len(), asked, "--delete asks nothing");
    assert!(w.screen.segments.borrow().is_empty());
    assert!(w.screen.marks.borrow().is_empty());
    assert!(w.tray.registered.get());
    assert_eq!(*w.tray.log.borrow(), ["start"]);
}

#[test]
fn resume_after_pause_and_on_after_off_capture_again() {
    let mut w = World::new();
    w.run(&["on"]).unwrap();
    assert_eq!(
        w.run(&["pause", "--for", "1h"]).unwrap(),
        "screen context: paused until 11:00"
    );
    assert!(w.run(&["mark"]).is_err(), "nothing is marked while paused");
    assert_eq!(w.run(&["resume"]).unwrap(), "screen context: recording");
    w.run(&["mark"]).unwrap();
    w.run(&["off", "--delete"]).unwrap();
    assert!(w.run(&["mark"]).is_err());
    w.run(&["on"]).unwrap();
    assert_eq!(w.run(&["mark"]).unwrap(), "marked");
    assert!(
        w.run(&["state"])
            .unwrap()
            .starts_with("screen context: recording")
    );
}

#[test]
fn again_undoes_never_for_each_kind() {
    let mut w = World::new();
    for (never, again) in [
        (
            vec!["--app", "org.example.Sketchpad"],
            vec!["--app", "org.example.Sketchpad"],
        ),
        (
            vec!["--site", "https://tide-tables.example.org/today"],
            vec!["--site", "tide-tables.example.org"],
        ),
        (
            vec!["--client", "harbourside"],
            vec!["--client", "harbourside"],
        ),
        (vec!["--folder", "Invoices"], vec!["--folder", "Invoices"]),
        (vec!["--front-app"], vec!["--front-app"]),
    ] {
        let run = |w: &mut World, first: &str, rest: &[&str]| {
            let mut args = vec![first];
            args.extend_from_slice(rest);
            w.run(&args).unwrap()
        };
        run(&mut w, "never", &never);
        assert_eq!(w.screen.never.borrow().len(), 1, "{never:?}");
        run(&mut w, "again", &again);
        assert!(w.screen.never.borrow().is_empty(), "{again:?}");
    }
    // A catalogue entry kept off by default is turned on.
    w.run(&["again", "--site", "1password.com"]).unwrap();
    assert_eq!(
        *w.screen.sensitive_on.borrow(),
        [(Kind::Site, "1password.com".to_string())]
    );
    assert!(w.run(&["again", "--folder", "Nowhere"]).is_err());
    w.run(&["never", "--folder", "Invoices"]).unwrap();
    assert_eq!(w.run(&["never", "--list"]).unwrap(), "folder Invoices");
}

/// The spec's tray menu, line by line: each is a command the binary knows.
const MENU: &[&str] = &[
    "screen state",
    "screen resume",
    "screen mark",
    "screen tags",
    "screen mark --tag invoice",
    "screen pause --for 1h",
    "screen pause --until tomorrow",
    "screen forget --last 15m",
    "screen forget --last 1h",
    "screen forget --today",
    "screen never --front-app",
    "screen never --front-site",
    "screen never --list",
    "screen again --app org.example.Sketchpad",
    "screen again --site tide-tables.example.org",
    "screen on",
    "screen off",
    "tray off",
];

#[test]
fn each_tray_menu_line_is_a_command_here() {
    let home = Home::new();
    for line in MENU {
        let out = home
            .brain()
            .args(line.split(' '))
            .env("BRAIN_TEST_SCREEN_READY", "1")
            .env("BRAIN_TEST_DIALOG", home.user.path().join("no-dialog"))
            .output()
            .unwrap();
        // 2 is a usage mistake: a line the parser does not know.
        assert_ne!(
            out.status.code(),
            Some(2),
            "{line}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        if let Some(rest) = line.strip_prefix("screen ") {
            let args: Vec<&str> = rest.split(' ').collect();
            parse(&args).unwrap();
        }
    }
}

#[test]
fn never_front_app_prints_nothing() {
    let mut w = World::new();
    let said = w.run(&["never", "--front-app"]).unwrap();
    assert!(
        !said.contains(CANARY_APP) && !said.contains(CANARY_ID),
        "{said}"
    );
    assert_eq!(
        *w.screen.never.borrow(),
        [(
            Kind::App,
            CANARY_ID.to_string(),
            vec![CANARY_APP.to_string()]
        )]
    );

    w.front.app = Some(Frontmost {
        bundle_id: BROWSER.into(),
        name: "Brave".into(),
        pid: 8,
    });
    w.front.url = Some(CANARY_URL.into());
    let said = w.run(&["never", "--front-site"]).unwrap();
    assert!(!said.contains("canary"), "{said}");
    assert_eq!(w.screen.never.borrow()[1].1, "canary-address.example.com");
    w.front.url = None;
    assert!(
        w.run(&["never", "--front-site"]).is_err(),
        "no address, no row"
    );
}

#[test]
fn a_client_id_the_directory_does_not_name_is_refused() {
    let mut w = World::new();
    let e = w.run(&["never", "--client", "tidewater"]).unwrap_err();
    assert!(e.to_string().contains("names no client"), "{e}");
    assert!(w.screen.never.borrow().is_empty());
    w.run(&["never", "--client", "harbourside"]).unwrap();
    let never = w.screen.never.borrow();
    let (kind, key, names) = &never[0];
    assert_eq!((*kind, key.as_str()), (Kind::Client, "harbourside"));
    // Kept as written, so a client renamed in the directory stays gated.
    assert_eq!(
        names,
        &[
            "Harbourside Joinery",
            "harbourside-joinery.example",
            "Pat Kowhai"
        ]
    );
}

#[test]
fn today_and_tomorrow_turn_at_four() {
    let ms = |z: &Zoned| z.timestamp().as_millisecond();
    for (now, day_start) in [
        ("2026-12-21T03:59", "2026-12-20T04:00"),
        ("2026-12-21T04:01", "2026-12-21T04:00"),
    ] {
        let mut w = World::new();
        w.now = at(now);
        w.screen.captured(ms(&at(day_start)) - 1);
        w.screen.captured(ms(&at(day_start)));
        w.run(&["forget", "--today"]).unwrap();
        let left: Vec<i64> = w.screen.segments.borrow().iter().map(|s| s.0).collect();
        assert_eq!(left, [ms(&at(day_start)) - 1], "at {now}");
    }
    for (now, until) in [
        ("2026-12-21T03:59", "2026-12-21T04:00"),
        ("2026-12-21T04:01", "2026-12-22T04:00"),
    ] {
        let mut w = World::new();
        w.now = at(now);
        w.screen.on.set(true);
        let said = w.run(&["pause", "--until", "tomorrow"]).unwrap();
        assert_eq!(said, "screen context: paused until tomorrow");
        assert_eq!(w.screen.paused.borrow()[0].1, ms(&at(until)), "at {now}");
    }
}

#[test]
fn screen_on_refuses_until_ready() {
    let mut w = World::new();
    w.ready = false;
    let e = w.run(&["on"]).unwrap_err().to_string();
    assert!(e.contains("not released"), "{e}");
    assert!(w.screen.log.borrow().is_empty());
    assert!(w.asker.asked.borrow().is_empty());

    let home = Home::new();
    let help = home.brain().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    let listed = |name: &str| {
        help.lines()
            .any(|l| l.trim_start().starts_with(&format!("{name} ")))
    };
    assert!(listed("search"), "{help}");
    assert!(!listed("screen") && !listed("tray"), "{help}");
    let out = home
        .brain()
        .args(["screen", "on"])
        .env("BRAIN_TEST_DIALOG", home.user.path().join("no-dialog"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not released"));
    assert!(!home.home.path().join("screen").exists());
}

#[test]
fn a_gated_window_is_not_marked() {
    let mut w = World::new();
    w.run(&["on"]).unwrap();
    w.front.readable = false;
    let e = w.run(&["mark"]).unwrap_err().to_string();
    assert!(e.contains("not recorded"), "{e}");
    assert!(w.run(&["mark", "--tag", "invoice"]).is_err());
    assert!(w.screen.marks.borrow().is_empty());
}

#[test]
fn again_takes_back_a_client_the_directory_no_longer_names() {
    let mut w = World::new();
    w.run(&["never", "--client", "harbourside"]).unwrap();
    w.directory.clients.clear();
    assert_eq!(
        w.run(&["again", "--client", "harbourside"]).unwrap(),
        "recorded again from now on"
    );
    assert_eq!(
        w.run(&["never", "--list"]).unwrap(),
        "the never list is empty"
    );
}

#[test]
fn tray_on_refuses_until_ready() {
    let tray = FakeTray::default();
    let e = screen_cmd::tray(TrayAction::On, &tray, false).unwrap_err();
    assert!(e.to_string().contains("not released"), "{e}");
    assert!(tray.log.borrow().is_empty());
    let home = Home::new();
    let out = home.brain().args(["tray", "on"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not released"));
}

/// Every hook brain's plugins register, from their own `hooks.json`, as the words after `hook`.
fn every_hook() -> Vec<Vec<String>> {
    fn commands(v: &Value, found: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(c)) = m.get("command") {
                    found.push(c.clone());
                }
                m.values().for_each(|v| commands(v, found));
            }
            Value::Array(a) => a.iter().for_each(|v| commands(v, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for file in [
        include_str!("../../../../plugin/hooks.json"),
        include_str!("../../../../plugin-agy/hooks.json"),
    ] {
        commands(&serde_json::from_str(file).unwrap(), &mut found);
    }
    let hooks: Vec<Vec<String>> = found
        .iter()
        .filter_map(|c| c.split_once(" hook").map(|(_, rest)| rest))
        .map(|rest| {
            rest.replace("{{caller}}", "")
                .replace("|| true", "")
                .split_whitespace()
                .map(str::to_string)
                .collect()
        })
        .collect();
    assert!(hooks.len() >= 9, "{hooks:?}");
    hooks
}

/// Every command `brain screen` and `brain tray` have, from their own definition, with each of
/// its arguments, as `args` to run.
fn every_command() -> Vec<Vec<String>> {
    let value = |arg: &clap::Arg| {
        if !arg.get_action().takes_values() {
            return None;
        }
        if let Some(v) = arg.get_possible_values().first() {
            return Some(v.get_name().to_string());
        }
        Some(match arg.get_value_names().and_then(|v| v.first()) {
            Some(n) if n == "SPAN" => "15m".to_string(),
            Some(n) if n == "WORD" => "invoice".to_string(),
            _ => CANARY_ID.to_string(),
        })
    };
    let mut all = Vec::new();
    let screen = ScreenAction::augment_subcommands(clap::Command::new("screen"));
    for sub in screen.get_subcommands() {
        let name = sub.get_name().to_string();
        all.push(vec![name.clone()]);
        for arg in sub
            .get_arguments()
            .filter(|a| a.get_long().is_some_and(|l| l != "help"))
        {
            let mut args = vec![name.clone(), format!("--{}", arg.get_long().unwrap())];
            args.extend(value(arg));
            all.push(args);
        }
    }
    assert!(all.iter().any(|a| a == &["state"]), "state is enumerated");
    all
}

#[test]
fn screen_metadata_never_leaves() {
    let canaries = [
        CANARY_APP,
        CANARY_ID,
        CANARY_TITLE,
        CANARY_URL,
        "canary-address",
    ];
    let leaks = |said: &str| canaries.iter().any(|c| said.contains(c));
    let mut w = World::new();
    w.front.url = Some(CANARY_URL.into());
    w.run(&["on"]).unwrap();
    w.screen.captured(w.ms() - 5000);
    let mut ran = 0;
    for args in every_command() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let Ok(_) = parse(&args) else { continue };
        ran += 1;
        let said = match w.run(&args) {
            Ok(s) => s,
            Err(e) => format!("{e:#}"),
        };
        // `never --list` lists what the person put on it, as they put it: settings, not capture.
        if args == ["never", "--list"] {
            continue;
        }
        assert!(!leaks(&said), "{args:?}: {said}");
        w.screen.never.borrow_mut().clear();
    }
    assert!(ran >= 14, "{ran}");

    // The binary, each line, every MCP tool and every hook, and every byte they left in the
    // test's homes, brain's log folder included.
    let home = indexed(&[]);
    let logs = home.user.path().join("Library/Logs/brain");
    std::fs::create_dir_all(&logs).unwrap();
    for args in every_command()
        .into_iter()
        .chain([vec!["tray".into(), "on".into()]])
    {
        let (first, rest) = if args[0] == "tray" {
            ("tray", &args[1..])
        } else {
            ("screen", &args[..])
        };
        let out = home
            .brain()
            .arg(first)
            .args(rest)
            .env("BRAIN_TEST_SCREEN_READY", "1")
            .env("BRAIN_TEST_DIALOG", home.user.path().join("no-dialog"))
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!leaks(&said), "{args:?}: {said}");
    }
    let no_dialog = home.user.path().join("no-dialog");
    let mut m = Mcp::start_with(&home, &[("BRAIN_TEST_DIALOG", no_dialog.to_str().unwrap())]);
    let listed = m.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap().clone();
    assert!(tools.len() >= 20, "{listed}");
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        let said = m.request("tools/call", json!({"name": name, "arguments": {}}));
        assert!(!leaks(&said.to_string()), "{name}: {said}");
    }
    drop(m);
    let payload = json!({
        "session_id": "screen-canary-check",
        "cwd": home.vault.path(),
        "prompt": "what changed today",
    });
    for hook in every_hook() {
        let out = home
            .brain()
            .arg("hook")
            .args(&hook)
            .write_stdin(payload.to_string())
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!leaks(&said), "hook {hook:?}: {said}");
    }
    let mut walked = Vec::new();
    for root in [home.home.path(), home.user.path(), home.vault.path()] {
        walked.push(root.to_path_buf());
        for entry in walk(root) {
            let bytes = std::fs::read(&entry).unwrap_or_default();
            walked.push(entry.clone());
            for c in canaries {
                assert!(
                    !bytes.windows(c.len()).any(|w| w == c.as_bytes()),
                    "{} holds {c}",
                    entry.display()
                );
            }
        }
    }
    assert!(
        walked.iter().any(|p| p.starts_with(&logs)) || logs.read_dir().unwrap().next().is_none()
    );
}

fn walk(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}
