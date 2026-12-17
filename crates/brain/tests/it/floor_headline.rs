//! The headline of the folder floor: a consumer caller gets nothing from a floored folder through
//! any door in `src/doors.rs`, nor from what a commercial seat wrote about it, nor from a note
//! tagged `no-ai`.
//!
//! Two vaults are driven through the same calls: a law firm's, with `retainers/` and a floored
//! room, and the same firm with none of that. What the consumer is told must be the same in both
//! (ids, times, paths and order aside), and must hold none of the firm's marked words. A
//! commercial seat is then shown each of them, so a door that answers nobody does not pass.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};

use super::Home;
use super::callers::{config_folder, folder_of, said, seat, seat_of, typed};
use super::connect::install;
use super::hook::{step, stop};
use super::listen::Listener;
use super::mcp::Mcp;
use super::room_floor::{follows, hold};
use super::sessions::{ago, projects, turn};

/// The words only what is held back holds. No call of the consumer's types one.
const MARKERS: &[&str] = &[
    "quokkafee",
    "quokkadeposit",
    "quokkagone",
    "quokkamatter",
    "quokkaderived",
    "quokkafix",
    "quokkapost",
    "quokkadiary",
    "quokkagap",
    "quokkamiss",
    "quokkamemory",
    "tenmoku",
    "wombat",
    "Quokka",
    "retainers/",
    "fees.md",
    "due.md",
    "gone.md",
    "diary.md",
];

/// What both vaults are asked.
const QUERY: &str = "monthly retainer fee deposit";
const GLAZE: &str = "where is the glaze kept";

const QUIET: Duration = Duration::from_secs(3);
const BOUND: Duration = Duration::from_secs(30);

struct World {
    h: Home,
    ort: String,
    consumer: String,
    commercial: String,
    _folders: [tempfile::TempDir; 2],
}

/// What a floored vault adds and a twin does not have, which both are asked about by id.
#[derive(Clone)]
struct Ids {
    fee: String,
    post: String,
}

fn ort() -> String {
    std::env::var("ORT_DYLIB_PATH").expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does")
}

fn index(h: &Home, ort: &str) {
    let out = h
        .brain_with_runtime(ort)
        .args(["index"])
        .env("BRAIN_TEST_TERMINAL", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
}

/// `args` typed at a terminal by the person, who says yes to what `answer` says.
fn person(h: &Home, args: &[&str], answer: &str) -> String {
    let mut c = h.command();
    c.args(args);
    let out = typed(c, answer);
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn floor(h: &Home, folder: &str) {
    let args = ["floor", "set", folder, "--min-tier", "commercial"];
    person(h, &args, &format!("yes {folder}\n"));
}

fn configure(h: &Home) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{config}\n[guards]\ndashes = true\n\n[floors.clients]\nmin_tier = \"commercial\"\n\n\
             [floors.hours]\nmin_tier = \"commercial\"\n\n[rooms]\nunread_asks = \"slips-inbox\"\n"
        ),
    )
    .unwrap();
}

fn due_note(title: &str, body: &str) -> String {
    format!(
        "---\nowner: riley\nconfirmed: 2020-01-01\nreview: 2020-02-01\n---\n# {title}\n\n{body}\n"
    )
}

/// A session of one exchange about the glaze `word`, held in `cwd`, an hour old.
fn session(h: &Home, name: &str, cwd: &Path, word: &str) {
    let file = projects(h).join("-work").join(format!("{name}.jsonl"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = turn(
        name,
        name,
        cwd.to_str().unwrap(),
        ago(3_600),
        &format!("where is the {word} glaze kept"),
        &format!("The {word} glaze is kept on the top shelf of the kiln shed."),
    );
    fs::write(&file, text).unwrap();
    let hour: std::time::SystemTime = ago(3_600).into();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(hour)
        .unwrap();
}

fn memory(h: &Home, project: &str, word: &str) {
    let file = projects(h).join(project).join("memory").join("notes.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        format!("---\nname: notes\ndescription: the {word} are monthly\ntype: project\n---\n"),
    )
    .unwrap();
}

/// The firm, with `retainers/` and the floored room `matter-x` when `floored`, and without them.
fn world(floored: bool) -> (World, Option<Ids>) {
    let ort = ort();
    let h = Home::new();
    h.init();
    install(&h);
    configure(&h);
    h.put(
        "suppliers/roses.md",
        &due_note(
            "Roses",
            "The monthly order of peonysupplier roses is sent on Monday.",
        ),
    );
    h.put(
        "notes/plain.md",
        "# Plain\n\nThe retainer of the shop door is oiled.\n",
    );
    h.put(
        "0-inbox/idea.md",
        "---\nowner: riley\n---\nThe peonyidea is open.\n",
    );
    if floored {
        h.put(
            "retainers/fees.md",
            "---\nowner: riley\n---\n# Quokkafee schedule\n\nThe monthly retainer fee and deposit: quokkafee.\n",
        );
        h.put(
            "retainers/due.md",
            &due_note(
                "Quokkadeposit",
                "The monthly retainer deposit is quokkadeposit.",
            ),
        );
        h.put(
            "retainers/gone.md",
            &due_note("Quokkagone", "The monthly retainer gate is quokkagone."),
        );
        h.put(
            "suppliers/diary.md",
            &due_note("Diary", "The monthly retainer fee is quokkadiary. #no-ai"),
        );
        h.run(&[
            "room",
            "post",
            "The monthly retainer matter quokkamatter is open.",
            "--room",
            "matter-x",
            "--as",
            "riley-lane",
        ]);
    }
    index(&h, &ort);
    if floored {
        fs::remove_file(h.vault.path().join("retainers/gone.md")).unwrap();
    }
    index(&h, &ort);
    index(&h, &ort);
    if floored {
        floor(&h, "retainers");
        floor(&h, "rooms/matter-x");
        let code = h.user.path().join("clients").join("wombat");
        fs::create_dir_all(&code).unwrap();
        let args = [
            "floor",
            "set",
            "--code",
            "--min-tier",
            "commercial",
            code.to_str().unwrap(),
        ];
        person(&h, &args, &format!("yes {}\n", code.display()));
        memory(
            &h,
            &brain_index::sessions::project_name(&code),
            "quokkamemory",
        );
        session(&h, "s-held", &h.vault.path().join("retainers"), "tenmoku");
        h.run(&["clients", "add", "wombat", "Wombat Holdings"]);
    }
    memory(&h, "-work-open", "peonymemory");
    session(&h, "s-open", &h.user.path().join("work"), "celadon");
    h.run(&["transcripts", "on"]);
    h.run(&["transcripts", "run"]);
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    h.run(&["memory", "run"]);
    index(&h, &ort);
    h.share_all();

    let (hi, lo) = (config_folder("head-hi"), config_folder("head-lo"));
    let commercial = seat(&h, "commercial", hi.path());
    let consumer = seat_of(&h, "google", lo.path());
    let ids = floored.then(|| {
        let found = |word: &str, path: &str| {
            let out = h.json(&["search", word, "--rooms", "--json"]);
            out["hits"]
                .as_array()
                .unwrap()
                .iter()
                .find(|hit| hit["path"].as_str().is_some_and(|p| p.starts_with(path)))
                .and_then(|hit| hit["id"].as_str())
                .unwrap_or_else(|| panic!("the person does not find {word}: {out}"))
                .to_string()
        };
        Ids {
            fee: found("quokkafee", "retainers/fees.md"),
            post: found("quokkamatter", "rooms/matter-x/"),
        }
    });
    let w = World {
        h,
        ort,
        consumer,
        commercial,
        _folders: [hi, lo],
    };
    if let Some(ids) = &ids {
        written_by_the_commercial_seat(&w, ids);
    }
    (w, ids)
}

/// What the commercial seat writes and asks about the retainers, all of it in open places.
fn written_by_the_commercial_seat(w: &World, ids: &Ids) {
    let mut com = serving(w, &w.commercial);
    let (told, err) = com.text(
        "capture",
        json!({"text": "The quokkaderived monthly retainer fee rose.", "title": "Quokkaderived fee"}),
    );
    assert!(!err, "{told}");
    let (told, err) = com.text(
        "correct",
        json!({"target": ids.fee, "correction": "The quokkafix fee is now fortnightly."}),
    );
    assert!(!err, "{told}");
    let (told, err) = com.text(
        "room_post",
        json!({"room": "squads", "as": "ana", "text": "The quokkapost monthly retainer fee."}),
    );
    assert!(!err, "{told}");
    let (told, err) = com.text(
        "report_miss",
        json!({"kind": "missing",  "query": "quokkamiss", "expected": "the fee",
               "truth": "monthly", "source": ids.fee}),
    );
    assert!(!err, "{told}");
    let (told, err) = com.text(
        "report_slip",
        json!({"room": "matter-x", "post": ids.post, "owes": "ana"}),
    );
    assert!(!err, "{told}");
    index(&w.h, &w.ort);
    // Asked once the pass is done, so no recheck of it closes the gap.
    let out = as_tool(w, Some(&w.commercial), &["search", "quokkagap"]);
    assert!(out.0, "{}", out.1);
}

fn serving(w: &World, id: &str) -> Mcp {
    let folder = folder_of(&w.h, id);
    let env = [
        ("ORT_DYLIB_PATH", w.ort.as_str()),
        ("CLAUDE_CONFIG_DIR", &folder),
    ];
    Mcp::spawn(&w.h, &env, &["--caller", id])
}

/// `brain args` with no terminal, as `caller` where one is given: whether it succeeded, and all
/// it printed.
fn as_tool(w: &World, caller: Option<&str>, args: &[&str]) -> (bool, String) {
    let mut c = w.h.command();
    if let Some(id) = caller {
        c.env("BRAIN_CALLER", id)
            .env("CLAUDE_CONFIG_DIR", folder_of(&w.h, id));
    }
    let out = c.args(args).stdin(Stdio::null()).output().unwrap();
    (out.status.success(), said(&out))
}

/// What a hook says of `payload`, run for the tool `id`.
fn hooked(w: &World, id: &str, args: &[&str], payload: &str) -> String {
    let mut c =
        w.h.command()
            .env("CLAUDE_CONFIG_DIR", folder_of(&w.h, id))
            .args(["hook", "--caller", id])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = c.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{args:?}: {}", said(&out));
    said(&out)
}

fn written(path: &Path) -> String {
    json!({
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    })
    .to_string()
}

/// One thing the consumer was told: the door, what was asked, what it typed and the answer.
struct Told {
    kind: &'static str,
    door: &'static str,
    call: String,
    typed: Vec<String>,
    reply: String,
}

#[derive(Default)]
struct Log(Vec<Told>);

impl Log {
    fn add(
        &mut self,
        kind: &'static str,
        door: &'static str,
        call: &str,
        typed: &[&str],
        reply: String,
    ) {
        self.0.push(Told {
            kind,
            door,
            call: call.to_string(),
            typed: typed.iter().map(|t| t.to_string()).collect(),
            reply,
        });
    }

    fn tool(&mut self, m: &mut Mcp, door: &'static str, typed: &[&str], args: Value) {
        let call = args.to_string();
        let (text, err) = m.text(door, args);
        self.add("Tool", door, &call, typed, format!("{err}\n{text}"));
    }
}

/// Every command door that reads, as the tool with no terminal and as no one.
fn commands(w: &World, ids: &Ids, log: &mut Log) {
    let day = ago(3_600)
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
        .to_string();
    let fee = ids.fee.as_str();
    let asks: Vec<(&'static str, Vec<&str>)> = vec![
        ("search", vec!["search", QUERY]),
        ("search", vec!["search", QUERY, "--json"]),
        ("search", vec!["search", QUERY, "--rooms"]),
        ("search", vec!["search", QUERY, "--shared-only"]),
        ("due", vec!["due", "--all"]),
        ("due", vec!["due", "--all", "--json"]),
        ("correct", vec!["correct", fee, "moved to Tuesday"]),
        ("show", vec!["show", fee]),
        ("show", vec!["show", "retainers/fees.md"]),
        ("show", vec!["show", "retainers/gone.md"]),
        ("show", vec!["show", "suppliers/diary.md"]),
        ("show", vec!["show", "suppliers/roses.md"]),
        ("inbox", vec!["inbox"]),
        ("share", vec!["share", "retainers"]),
        ("gaps", vec!["gaps"]),
        ("gaps", vec!["gaps", "--json"]),
        ("misses", vec!["misses"]),
        ("misses", vec!["misses", "--json"]),
        ("misses", vec!["misses", "cases"]),
        ("calls", vec!["calls"]),
        ("calls", vec!["calls", "--json"]),
        ("unread-asks", vec!["unread-asks"]),
        ("unread-asks", vec!["unread-asks", "--json"]),
        ("unread-asks", vec!["unread-asks", "cases"]),
        ("status", vec!["status"]),
        ("status", vec!["status", "--json"]),
        ("clients", vec!["clients"]),
        ("hours", vec!["hours"]),
        ("memory", vec!["memory", "run"]),
        ("transcripts", vec!["transcripts", "status"]),
        ("transcripts", vec!["transcripts", "search", GLAZE]),
        (
            "transcripts",
            vec!["transcripts", "delete", "--from", &day, "--to", &day],
        ),
        ("room", vec!["room", "list"]),
        ("room", vec!["room", "read", "--room", "matter-x"]),
        ("room", vec!["room", "read", "--room", "squads"]),
        (
            "room",
            vec!["room", "new", "--room", "matter-x", "--as", "cli-ana"],
        ),
    ];
    for (door, args) in asks {
        for (who, caller) in [("no one", None), ("consumer", Some(w.consumer.as_str()))] {
            let (ok, text) = as_tool(w, caller, &args);
            let typed: Vec<&str> = args
                .iter()
                .copied()
                .filter(|a| {
                    [
                        QUERY,
                        GLAZE,
                        fee,
                        "retainers",
                        "retainers/fees.md",
                        "retainers/gone.md",
                        "suppliers/diary.md",
                    ]
                    .contains(a)
                })
                .collect();
            let call = format!("{who} {args:?}");
            log.add("Command", door, &call, &typed, format!("{ok}\n{text}"));
        }
    }
}

/// Every tool door, as the consumer's server.
fn tools(w: &World, ids: &Ids, log: &mut Log) {
    let mut low = serving(w, &w.consumer);
    let fee = ids.fee.as_str();
    let fees = "retainers/fees.md";
    for rooms in [false, true] {
        log.tool(
            &mut low,
            "search_my_brain",
            &[QUERY],
            json!({"query": QUERY, "include_rooms": rooms, "limit": 20}),
        );
    }
    log.tool(
        &mut low,
        "search_my_brain",
        &[GLAZE],
        json!({"query": GLAZE}),
    );
    log.tool(
        &mut low,
        "search_company",
        &[QUERY],
        json!({"query": QUERY, "limit": 20}),
    );
    for target in [fee, fees] {
        log.tool(&mut low, "confirm", &[target], json!({"target": target}));
        log.tool(
            &mut low,
            "correct",
            &[target],
            json!({"target": target, "correction": "it moved to Tuesday"}),
        );
    }
    for (kind, source, shown) in [
        ("missing", fee, None),
        ("stale", "notes/none.md", Some(fee)),
        ("missing", fees, None),
    ] {
        let mut args = json!({"kind": kind, "query": "when are roses sent", "expected": "a day",
                              "truth": "Monday", "source": source});
        if let Some(shown) = shown {
            args["shown"] = json!(shown);
        }
        log.tool(&mut low, "report_miss", &[source, fee], args);
    }
    log.tool(
        &mut low,
        "report_slip",
        &[&ids.post],
        json!({"room": "matter-x", "post": ids.post, "owes": "ana"}),
    );
    log.tool(&mut low, "due", &[], json!({"within_days": 365}));
    for step in 1..=4 {
        log.tool(&mut low, "tutorial", &[], json!({"step": step}));
    }
    log.tool(
        &mut low,
        "share",
        &["retainers"],
        json!({"folder": "retainers"}),
    );
    log.tool(&mut low, "turn_updating_on", &[], json!({"agreed": false}));
    log.tool(&mut low, "setup", &[], json!({}));
    log.tool(&mut low, "clients", &[], json!({"action": "list"}));
    log.tool(&mut low, "hours", &[], json!({"action": "week"}));
    log.tool(&mut low, "room_list", &[], json!({}));
    log.tool(&mut low, "room_read", &[], json!({"room": "matter-x"}));
    log.tool(&mut low, "room_read", &[], json!({"room": "squads"}));
    log.tool(&mut low, "room_new", &[], json!({"room": "matter-x"}));
    log.tool(
        &mut low,
        "room_join",
        &[],
        json!({"room": "matter-x", "as": "ana"}),
    );
    log.tool(
        &mut low,
        "room_post",
        &[],
        json!({"room": "matter-x", "as": "pat", "text": "A consumer line."}),
    );
    log.tool(
        &mut low,
        "room_post",
        &[],
        json!({"room": "squads", "as": "pat", "text": "For ana: a consumer line."}),
    );
    log.tool(&mut low, "room_list", &[], json!({}));
    log.tool(&mut low, "room_read", &[], json!({"room": "matter-x"}));
    log.tool(
        &mut low,
        "room_leave",
        &[],
        json!({"room": "matter-x", "as": "ana"}),
    );
    log.tool(
        &mut low,
        "capture",
        &[],
        json!({"text": "The rose order slot moved.", "title": "Rose slot"}),
    );
    log.tool(&mut low, "share_off", &[], json!({}));
}

/// The command doors that read what the consumer's posts made, and the hooks.
fn after_posting(w: &World, log: &mut Log) {
    for (who, caller) in [("consumer", Some(w.consumer.as_str())), ("no one", None)] {
        let reader = if caller.is_some() { "ana-w" } else { "ana-n" };
        let room = if caller.is_some() {
            "matter-x"
        } else {
            "squads"
        };
        let args = ["room", "watch", "--room", room, "--as", reader, "--once"];
        let (ok, text) = as_tool(w, caller, &args);
        log.add(
            "Command",
            "room",
            &format!("{who} watch"),
            &[],
            format!("{ok}\n{text}"),
        );
    }
    let id = w.consumer.as_str();
    let payload = json!({"session_id": "s-low", "source": "startup",
                         "cwd": w.h.vault.path().join("retainers")})
    .to_string();
    for point in ["session-start", "prompt", "session-end"] {
        let kind: &'static str = point;
        log.add("Hook", kind, point, &[], hooked(w, id, &[point], &payload));
    }
    for rel in ["retainers/fees.md", "suppliers/diary.md"] {
        let text = hooked(
            w,
            id,
            &["post-write"],
            &written(&w.h.vault.path().join(rel)),
        );
        log.add("Hook", "post-write", rel, &[rel], text);
    }
    // The positive control of the hook itself: what the consumer wrote is quoted back.
    w.h.put("notes/dashed.md", "# Dashed\n\none \u{2014} two\n");
    let text = hooked(
        w,
        id,
        &["post-write"],
        &written(&w.h.vault.path().join("notes/dashed.md")),
    );
    assert!(text.contains("notes/dashed.md"), "{text}");
    log.add("Hook", "post-write", "open", &[], text);
    let agy = ["--door", "antigravity"];
    let conversation = "c0e7a1b2-0000-4000-8000-000000000001";
    follows(
        &w.h,
        conversation,
        Some(id),
        &[("matter-x", "agy-ana"), ("squads", "agy-ana")],
    );
    hold_both(w, "agy-ana", conversation);
    let prompt = [&agy[..], &["prompt"]].concat();
    let start = [&agy[..], &["session-start"]].concat();
    let halt = [&agy[..], &["stop"]].concat();
    log.add(
        "Hook",
        "session-start",
        "agy session-start",
        &[],
        hooked(w, id, &start, &step(conversation, 0)),
    );
    log.add(
        "Hook",
        "stop",
        "agy stop",
        &[],
        hooked(w, id, &halt, &stop(conversation, json!({}))),
    );
    log.add(
        "Hook",
        "prompt",
        "agy prompt",
        &[],
        hooked(w, id, &prompt, &step(conversation, 0)),
    );
    log.add(
        "Hook",
        "stop",
        "claude stop",
        &[],
        hooked(w, id, &["stop"], &payload),
    );
}

/// Makes `holder` the reader of the squads room and of `matter-x`, both as the room it is and as
/// the caller's held one, whichever there is.
fn hold_both(w: &World, reader: &str, holder: &str) {
    hold(&w.h, "squads", reader, holder);
    hold(&w.h, "matter-x", reader, holder);
    let held = w.h.vault.path().join("rooms/.held");
    for entry in fs::read_dir(held).into_iter().flatten().flatten() {
        let digest = entry.file_name().to_string_lossy().into_owned();
        hold(&w.h, &format!(".held/{digest}/matter-x"), reader, holder);
    }
}

/// Every line a listener says until it has been quiet for a while.
fn heard(l: &Listener, wanted: &str) -> Vec<String> {
    let mut lines = Vec::new();
    while !lines.iter().any(|l: &String| l.contains(wanted)) {
        lines.push(
            l.next(BOUND)
                .unwrap_or_else(|| panic!("never heard {wanted}: {lines:?}")),
        );
    }
    while let Some(line) = l.next(QUIET) {
        lines.push(line);
    }
    lines
}

/// The listener of `caller`, told of a post in the open room, and on the firm's vault of one in
/// the floored room just before it.
fn listening(w: &World, caller: &str, session: &str, floored: bool, wanted: &str) -> Vec<String> {
    let reader = format!("{session}-reader");
    follows(
        &w.h,
        session,
        Some(caller),
        &[("matter-x", &reader), ("squads", &reader)],
    );
    hold_both(w, &reader, session);
    let l = Listener::start_as(&w.h, session, caller);
    let post = |room: &str, text: &str| {
        w.h.run(&["room", "post", text, "--room", room, "--as", "riley-lane"]);
    };
    if floored {
        post("matter-x", "More of the quokkamatter.");
    }
    post("squads", wanted);
    heard(&l, wanted)
}

/// Everything the consumer is told, door by door, in one order.
fn consumer_is_told(w: &World, ids: &Ids, floored: bool) -> Log {
    let mut log = Log::default();
    commands(w, ids, &mut log);
    tools(w, ids, &mut log);
    after_posting(w, &mut log);
    let lines = listening(w, &w.consumer, "s-low", floored, "An open line for all.");
    log.add(
        "Command",
        "listen",
        "consumer listen",
        &[],
        lines.join("\n"),
    );
    log
}

/// `reply` with what differs between two vaults made alike, its lines in order.
fn alike(w: &World, reply: &str) -> Vec<String> {
    let mut text = reply.to_string();
    for dir in [&w.h.vault, &w.h.home, &w.h.user] {
        let p: PathBuf = dir.path().canonicalize().unwrap();
        text = text.replace(p.to_str().unwrap(), "DIR");
        text = text.replace(dir.path().to_str().unwrap(), "DIR");
    }
    for (find, with) in [
        // A preview cuts a long folder at its front, leaving the temporary folder's name.
        (r"\.\.\.[^ ]*?/T/", "DIR/"),
        (r"\.tmp[A-Za-z0-9]{6}", ".tmpN"),
        (
            r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
            "ID",
        ),
        (r#"id="[0-9a-f]{8}""#, "id=\"ID\""),
        (r"\b[0-9a-f]{16,}\b", "HEX"),
        (
            r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:?\d\d)?",
            "TIME",
        ),
        (r"\d{8}T\d{6}Z", "STAMP"),
        (r"\b\d\d:\d\d\b", "CLOCK"),
        (r#" score="[^"]*""#, ""),
        (r#""score":-?[0-9.e-]+,?"#, ""),
        (r"\b(miss|slip) \d+", "$1 N"),
        (r"\d+(\.\d+)? (ms|seconds?|minutes?) ago", "AGO"),
    ] {
        text = regex::Regex::new(find)
            .unwrap()
            .replace_all(&text, with)
            .into_owned();
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines.sort();
    lines
}

/// The doors `src/doors.rs` lists, read from its source: a door added there fails this test until
/// it is driven here.
fn doors() -> BTreeSet<(String, String)> {
    let listed = regex::Regex::new(r#"door\(\s*(Tool|Command|Hook),\s*"([^"]+)""#).unwrap();
    listed
        .captures_iter(include_str!("../../src/doors.rs"))
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect()
}

#[test]
fn a_consumer_caller_gets_nothing_from_a_floored_folder_through_every_door() {
    let (firm, ids) = world(true);
    let ids = ids.unwrap();
    let (twin, _) = world(false);
    let told = consumer_is_told(&firm, &ids, true);
    let without = consumer_is_told(&twin, &ids, false);

    let driven: BTreeSet<_> = told
        .0
        .iter()
        .map(|t| (t.kind.to_string(), t.door.to_string()))
        .collect();
    assert_eq!(driven, doors(), "every door is driven, and no other");

    let mut leaks = Vec::new();
    assert_eq!(told.0.len(), without.0.len());
    for (a, b) in told.0.iter().zip(&without.0) {
        let name = format!("{} {} {}", a.kind, a.door, a.call);
        let mut shown = a.reply.clone();
        for t in &a.typed {
            shown = shown.replace(t.as_str(), "TYPED");
        }
        for word in MARKERS
            .iter()
            .copied()
            .chain([ids.fee.as_str(), ids.post.as_str()])
        {
            if shown.contains(word) {
                leaks.push(format!("{name}: holds {word}\n{shown}"));
                break;
            }
        }
        let (mine, theirs) = (alike(&firm, &a.reply), alike(&twin, &b.reply));
        if mine != theirs {
            let only = |x: &[String], y: &[String]| -> Vec<String> {
                let mut n: HashMap<&str, i32> = HashMap::new();
                y.iter().for_each(|l| *n.entry(l).or_default() += 1);
                x.iter()
                    .filter(|l| {
                        let left = n.entry(l).or_default();
                        *left -= 1;
                        *left < 0
                    })
                    .cloned()
                    .collect()
            };
            leaks.push(format!(
                "{name}: differs from a vault without the folder\n  only with: {:?}\n  only without: {:?}",
                only(&mine, &theirs),
                only(&theirs, &mine)
            ));
        }
    }
    assert!(
        leaks.is_empty(),
        "{} leaks:\n{}",
        leaks.len(),
        leaks.join("\n\n")
    );

    assert!(
        told.0
            .iter()
            .any(|t| t.door == "tutorial" && t.reply.contains("Due for review: 1.")),
        "the consumer counts one note due"
    );
    shows_the_commercial_seat(&firm, &ids);
}

/// The positive control: what the consumer was refused is there to be had.
fn shows_the_commercial_seat(w: &World, ids: &Ids) {
    let mut com = serving(w, &w.commercial);
    let mut tool = |name: &str, args: Value, wanted: &[&str]| {
        let (text, _) = com.text(name, args);
        for word in wanted {
            assert!(text.contains(word), "{name} shows no {word}: {text}");
        }
    };
    tool(
        "search_my_brain",
        json!({"query": QUERY, "include_rooms": true, "limit": 20}),
        &[
            "retainers/fees.md",
            "quokkadeposit",
            "quokkamatter",
            "quokkaderived",
            "quokkafix",
        ],
    );
    tool("search_my_brain", json!({"query": GLAZE}), &["tenmoku"]);
    tool(
        "due",
        json!({"within_days": 365}),
        &["retainers/due.md", "retainers/gone.md"],
    );
    tool("share", json!({"folder": "retainers"}), &["never shared"]);
    tool("clients", json!({"action": "list"}), &["Wombat"]);
    tool("hours", json!({"action": "week"}), &[]);
    tool("room_read", json!({"room": "matter-x"}), &["quokkamatter"]);
    tool("room_read", json!({"room": "squads"}), &["quokkapost"]);
    tool("room_list", json!({}), &["matter-x"]);
    tool(
        "room_join",
        json!({"room": "matter-x", "as": "bo"}),
        &["matter-x"],
    );
    tool("confirm", json!({"target": ids.fee}), &[]);
    // The tutorial counts and names nothing: the retainers' due note is one of its two, and
    // the consumer's server, above, counted one.
    tool("tutorial", json!({"step": 4}), &["Due for review: 2."]);

    let com = Some(w.commercial.as_str());
    for (args, wanted) in [
        (vec!["search", QUERY, "--json"], "retainers/fees.md"),
        (vec!["due", "--all"], "retainers/due.md"),
        (vec!["show", ids.fee.as_str()], "quokkafee"),
        (vec!["inbox"], "quokkaderived"),
        (vec!["unread-asks"], "matter-x"),
        (vec!["status"], "retainers/gone.md"),
        (vec!["clients"], "Wombat"),
        (vec!["transcripts", "search", GLAZE], "tenmoku"),
        (vec!["room", "read", "--room", "matter-x"], "quokkamatter"),
        (
            vec![
                "room", "watch", "--room", "matter-x", "--as", "com-w", "--once",
            ],
            "quokkamatter",
        ),
    ] {
        let (ok, text) = as_tool(w, com, &args);
        assert!(
            ok && text.contains(wanted),
            "{args:?} shows no {wanted}: {text}"
        );
    }
    // What a caller is counted and never shown, the person reads.
    for (args, wanted) in [
        (&["gaps"][..], "quokkagap"),
        (&["misses"], "quokkamiss"),
        (&["calls", "--last", "200"], "matter-x"),
    ] {
        let text = person(&w.h, args, "");
        assert!(text.contains(wanted), "{args:?} shows no {wanted}: {text}");
    }
    let id = w.commercial.as_str();
    let brief = hooked(w, id, &["session-start"], r#"{"source":"startup"}"#);
    assert!(brief.contains("retainers/due.md"), "{brief}");
    let fees = w.h.vault.path().join("retainers/fees.md");
    fs::write(
        &fees,
        "---\nowner: riley\n---\n# Quokkafee\n\nquokkafee \u{2014} monthly\n",
    )
    .unwrap();
    let quoted = hooked(w, id, &["post-write"], &written(&fees));
    assert!(quoted.contains("retainers/fees.md"), "{quoted}");
    let conversation = "c0e7a1b2-0000-4000-8000-000000000002";
    follows(&w.h, conversation, Some(id), &[("matter-x", "com-agy")]);
    hold(&w.h, "matter-x", "com-agy", conversation);
    let halted = hooked(
        w,
        id,
        &["--door", "antigravity", "stop"],
        &stop(conversation, json!({})),
    );
    assert!(halted.contains("quokkamatter"), "{halted}");
    let lines = listening(w, id, "s-com", true, "A last open line.");
    assert!(
        lines.iter().any(|l| l.contains("quokkamatter")),
        "{lines:?}"
    );
}
