//! `brain hook <point>` as Claude Code runs it: the payload on stdin, never a non-zero exit, and
//! nothing said once it has run over its budget.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::{Value, json};
use std::time::{Duration, Instant};

use brain_reflex::{Point, REGISTRY, TRACES, decide};
use omit_agent_trace::{Run, Store};
use rusqlite::config::DbConfig;

use super::Home;
use super::mcp::Mcp;

fn hook(h: &Home, args: &[&str], payload: &str) -> Output {
    h.brain()
        .arg("hook")
        .args(args)
        .write_stdin(payload.to_string())
        .output()
        .unwrap()
}

fn quiet(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

fn traces(h: &Home) -> Store {
    Store::open(&h.home.path().join("data").join(TRACES)).unwrap()
}

/// A run is dropped by whatever next opens the trace file, daemon or not.
#[test]
fn a_hook_drops_runs_past_their_age() {
    let h = Home::new();
    h.init();
    let said = || {
        quiet(&hook(
            &h,
            &["prompt"],
            r#"{"session_id":"s-1","prompt":"hi"}"#,
        ))
    };
    said();
    let db = rusqlite::Connection::open(h.home.path().join("data/traces.db")).unwrap();
    db.execute("UPDATE runs SET started_ns = 1", []).unwrap();
    said();
    let aged: i64 = db
        .query_row("SELECT count(*) FROM runs WHERE started_ns = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(aged, 0);
}

/// A hook opens the trace file before any database of brain's, and not through `db::open`, so only
/// what `main` does first is in place for it. Windows can leave a killed writer's shared memory
/// mapped for a moment after its locks have gone, and only there is anything needed.
#[test]
fn a_hook_is_traced_while_the_trace_files_shared_memory_is_mapped() {
    let h = Home::new();
    h.init();
    let said = || {
        quiet(&hook(
            &h,
            &["prompt"],
            r#"{"session_id":"s-1","prompt":"hi"}"#,
        ))
    };
    said();
    let path = h.home.path().join("data").join(TRACES);
    // Closed as a kill leaves it: the log and the shared memory stay.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    db.query_row("SELECT count(*) FROM runs", [], |_| Ok(()))
        .unwrap();
    db.close().unwrap();
    let mut shared = path.into_os_string();
    shared.push("-shm");
    let file = fs::File::options()
        .read(true)
        .write(true)
        .open(shared)
        .unwrap();
    // SAFETY: the bytes are never read or written through the mapping.
    let mapped = unsafe { memmap2::MmapMut::map_mut(&file) }.unwrap();

    said();
    // This test's own SQLite makes brain's calls only once a test in the same process has opened a
    // database through `db`, so it looks once the mapping has gone.
    drop(mapped);
    assert_eq!(traces(&h).runs().unwrap().len(), 2);
}

/// Codex's hooks take the door Claude Code's do: the same words, the same run, under its own name.
#[test]
fn a_codex_hook_runs_as_a_claude_code_hook_does() {
    let h = Home::new();
    h.init();
    for args in [
        &["--door", "codex", "prompt"][..],
        &["--door=codex", "prompt"],
    ] {
        quiet(&hook(&h, args, r#"{"session_id":"s-1","prompt":"hi"}"#));
    }
    let db = rusqlite::Connection::open(h.home.path().join("data/traces.db")).unwrap();
    let runs: i64 = db
        .query_row("SELECT count(*) FROM runs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(runs, 2);
}

#[test]
fn a_hook_records_a_run_that_replays() {
    let h = Home::new();
    h.init();
    quiet(&hook(
        &h,
        &["prompt"],
        r#"{"session_id":"s-1","prompt":"hello"}"#,
    ));
    let store = traces(&h);
    let runs = store.runs().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].name, "hook prompt");
    assert!(runs[0].ended_ns.is_some());
    let env = brain_reflex::Env {
        data: h.home.path().join("data"),
        vault: h.vault.path().into(),
        me: "riley".into(),
        clock: std::sync::Arc::new(brain_platform::clock::SystemClock),
        indexes: Vec::new(),
        trace_wait: brain_reflex::TRACE_WAIT,
    };
    let mut replay = Run::replay(&store, &runs[0].id).unwrap();
    let decided = decide(Point::Prompt, &[], REGISTRY, &env, &mut replay, || {
        panic!("went live")
    })
    .unwrap();
    assert!(decided.failed.is_empty());
    replay.finish().unwrap();
}

#[test]
fn a_hook_never_exits_non_zero() {
    let h = Home::new();
    // No config yet.
    quiet(&hook(&h, &["prompt"], "{}"));
    h.init();
    quiet(&hook(&h, &[], "{}"));
    quiet(&hook(&h, &["nonsense"], "{}"));
    quiet(&hook(&h, &["--help"], "{}"));
    quiet(&hook(&h, &["prompt", "--more", "words"], "{}"));
    quiet(&hook(&h, &["prompt"], "not json"));
    quiet(&hook(&h, &["prompt"], ""));
    fs::write(h.home.path().join("config/config.toml"), "[[[").unwrap();
    quiet(&hook(&h, &["prompt"], "{}"));
    // The guard stops a prompt whatever else is wrong, and still exits 0.
    let (out, _) = guard(&h, &["prompt"], &key(), Stub::Missing);
    blocked(&out);
}

/// A payload that never arrives: the hook gives up rather than hold the session.
#[test]
fn a_hook_over_budget_says_nothing() {
    let h = Home::new();
    h.init();
    let start = Instant::now();
    let mut child = crate::confined(&crate::built(), h.user.path())
        .args(["hook", "prompt"])
        .env("BRAIN_HOME", h.home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Held open, so the read of the payload never ends.
    let stdin = child.stdin.take();
    let out = child.wait_with_output().unwrap();
    let took = start.elapsed();
    drop(stdin);
    quiet(&out);
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("250 ms"),
        "{out:?}"
    );
}

#[test]
fn a_hook_error_line_holds_no_payload_text() {
    let h = Home::new();
    h.init();
    let out = hook(&h, &["prompt"], r#"{"prompt":"zeppelin-sentinel""#);
    quiet(&out);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.starts_with("brain: hook prompt:"), "{said}");
    assert!(!said.contains("zeppelin-sentinel"), "{said}");
}

/// What Antigravity's CLI sent to each hook of one turn, scrubbed to made-up kiln text.
fn captured(n: usize) -> String {
    include_str!("../fixtures/antigravity-hooks.jsonl")
        .lines()
        .nth(n)
        .unwrap()
        .to_string()
}

const CONVERSATION: &str = "00000000-0000-4000-8000-000000000001";

fn said(h: &Home, args: &[&str], payload: &str) -> Value {
    let out = hook(h, args, payload);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("not JSON: {out:?}"))
}

#[test]
fn antigravity_hook_points_emit_strict_protojson_handle_omitted_proto3_zeros_and_emit_empty_object_on_unknown_flag()
 {
    let h = Home::new();
    let push = h.home.path().join("data/push");
    // Before setup the offer is made, and nothing of a session is written.
    let offer = said(
        &h,
        &["--door", "antigravity", "session-start"],
        &captured(0),
    );
    let keys: Vec<_> = offer.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["injectSteps"], "{offer}");
    let text = offer["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap();
    assert!(text.contains("setup has not run"), "{text}");
    assert_eq!(
        said(&h, &["--door=antigravity", "prompt"], &captured(1)),
        json!({})
    );
    assert!(!push.exists());

    h.init();
    // Configured, a start marks the session running in a private folder.
    said(
        &h,
        &["--door", "antigravity", "session-start"],
        &captured(0),
    );
    let live = push.join(format!("{CONVERSATION}.live"));
    assert!(live.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&push).unwrap().permissions().mode() & 0o077, 0);
    }
    // A second step within the hour leaves the mark as it was.
    let before = fs::metadata(&live).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    for line in [1, 3] {
        said(&h, &["--door", "antigravity", "prompt"], &captured(line));
    }
    let omitted = captured(1).replace(r#""invocationNum":0,"#, "");
    assert!(!omitted.contains("invocationNum"));
    said(&h, &["--door", "antigravity", "prompt"], &omitted);
    assert_eq!(fs::metadata(&live).unwrap().modified().unwrap(), before);

    // Unknown flags, points and the Stop point say `{}` and trace nothing.
    let traced = traces(&h).runs().unwrap().len();
    for args in [
        &["--bogus", "--door", "antigravity", "prompt"][..],
        &["--door=antigravity", "unknown-point"],
        &["--door", "antigravity", "stop"],
        &["--door", "antigravity"],
        &["--door"],
    ] {
        let line = if args.contains(&"stop") { 6 } else { 1 };
        let out = hook(&h, args, &captured(line));
        assert_eq!(out.status.code(), Some(0));
        let said = String::from_utf8_lossy(&out.stdout);
        // `--door` alone is no door, so it is Claude Code's silence.
        let want = if args.iter().any(|a| a.contains("antigravity")) {
            "{}"
        } else {
            ""
        };
        assert_eq!(said.trim(), want, "{args:?}");
    }
    assert_eq!(traces(&h).runs().unwrap().len(), traced);
}

pub(super) fn plugin_on(h: &Home) {
    let hooks = h
        .user
        .path()
        .join(".gemini/config/plugins/brain/hooks.json");
    fs::create_dir_all(hooks.parent().unwrap()).unwrap();
    fs::write(hooks, "{}").unwrap();
}

fn push_files(h: &Home) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(h.home.path().join("data/push"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub(super) fn step(conversation: &str, number: u64) -> String {
    json!({"conversationId": conversation, "hookEventName": "PreInvocation", "invocationNum": number})
        .to_string()
}

pub(super) fn stop(conversation: &str, extra: Value) -> String {
    let mut payload = json!({"conversationId": conversation, "hookEventName": "Stop",
        "terminationReason": "NO_TOOL_CALL", "continuationActive": false});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    payload.to_string()
}

fn start(h: &Home, conversation: &str) {
    let payload = json!({"conversationId": conversation, "hookEventName": "SessionStart"});
    said(
        h,
        &["--door", "antigravity", "session-start"],
        &payload.to_string(),
    );
}

fn post_as(h: &Home, room: &str, author: &str, text: &str) {
    h.run(&["room", "post", text, "--room", room, "--as", author]);
}

fn reason(said: &Value) -> &str {
    said["reason"].as_str().unwrap_or_default()
}

#[test]
fn room_join_asks_for_a_live_conversation_and_a_plugin_that_is_on() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    let join = |m: &mut Mcp, session: Value| {
        m.text(
            "room_join",
            json!({"room": "squads", "as": "agent-a", "session": session}),
        )
        .0
    };
    // No plugin: the command is the way, and nothing is written.
    start(&h, "conv-a");
    let said = join(&mut m, json!("conv-a"));
    assert!(
        said.contains("Connect Antigravity hooks with `brain connect antigravity`"),
        "{said}"
    );
    plugin_on(&h);
    // A prose slug, no session and a conversation no hook has touched are no conversation.
    for session in [
        json!("dont-forget-the-acme-pricing-deal"),
        json!(null),
        json!("conv-never"),
    ] {
        let said = join(&mut m, session);
        assert!(
            said.contains("Pass session (your Conversation ID) to room_join"),
            "{said}"
        );
    }
    assert_eq!(push_files(&h), ["conv-a.live"]);
    // A conversation whose last step was three hours ago is not live.
    let live = h.home.path().join("data/push/conv-a.live");
    let old = fs::metadata(&live).unwrap().modified().unwrap() - Duration::from_secs(3 * 3600);
    fs::File::options()
        .write(true)
        .open(&live)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(join(&mut m, json!("conv-a")).contains("Pass session"));
    // A live one joins, and a later conversation taking the name is told the first lost it.
    start(&h, "conv-a");
    let said = join(&mut m, json!("conv-a"));
    assert!(
        said.contains(
            "Joined squads as agent-a for conversation conv-a. New posts arrive automatically"
        ),
        "{said}"
    );
    assert!(h.home.path().join("data/push/conv-a.json").is_file());
    start(&h, "conv-b");
    let said = join(&mut m, json!("conv-b"));
    assert!(
        said.contains("Another session following squads as agent-a no longer hears it."),
        "{said}"
    );
    // Claude Code's door has no conversation to name.
    let mut cc = Mcp::through(&h, "claude-code", &[], &[]);
    let said = cc
        .text(
            "room_join",
            json!({"room": "other", "as": "agent-c", "session": "conv-a"}),
        )
        .0;
    assert!(
        !said.contains("conversation conv-a") && !said.contains("Pass session"),
        "{said}"
    );
    assert!(
        !fs::read_to_string(h.home.path().join("data/push/conv-a.json"))
            .unwrap()
            .contains("agent-c")
    );
}

#[test]
fn a_hooked_join_gives_an_unbatched_idle_command() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    let join = |m: &mut Mcp| {
        m.text(
            "room_join",
            json!({"room": "squads", "as": "agent-a", "session": "conv-a", "batch_minutes": 5}),
        )
        .0
    };
    // The command ends its line, so a session that runs the line whole runs the command.
    let ends_a_line = |said: &str, end: &str| said.lines().any(|l| l.ends_with(end));
    let said = join(&mut m);
    assert!(ends_a_line(&said, " --batch=300 --once"), "{said}");
    plugin_on(&h);
    start(&h, "conv-a");
    let said = join(&mut m);
    assert!(said.contains("Posts are not batched here"), "{said}");
    assert!(ends_a_line(&said, " --peek --once"), "{said}");
    assert!(!said.contains("--batch"), "{said}");
    let saved = fs::read_to_string(h.home.path().join("data/push/conv-a.json")).unwrap();
    assert!(!saved.contains("\"batch_minutes\":5"), "{saved}");
}

/// A hooked app whose server runs inside a session with a listener joins through that listener, which batches.
#[test]
fn a_join_a_live_listener_takes_stays_batched_in_a_hooked_app() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    start(&h, "conv-a");
    let _listener = super::listen::Listener::start(&h, Some("s1"), &[]);
    let mut m = Mcp::through(&h, "antigravity", &[("CLAUDE_CODE_SESSION_ID", "s1")], &[]);
    let said = m
        .text(
            "room_join",
            json!({"room": "squads", "as": "agent-a", "session": "conv-a", "batch_minutes": 5}),
        )
        .0;
    assert!(!said.contains("Antigravity hooks"), "{said}");
    let saved = fs::read_to_string(h.home.path().join("data/push/s1.json")).unwrap();
    assert!(saved.contains("\"batch_minutes\":5"), "{saved}");
}

#[test]
fn room_leave_follows_a_conversation_whose_plugin_went_off_and_makes_no_file_for_a_slug() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    m.text(
        "room_join",
        json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
    );
    let slug = "dont-forget-the-acme-pricing-deal";
    let said = m
        .text(
            "room_leave",
            json!({"room": "squads", "as": "agent-a", "session": slug}),
        )
        .0;
    assert_eq!(said, "This session was not following squads.");
    assert!(
        push_files(&h).iter().all(|f| !f.contains("acme")),
        "{:?}",
        push_files(&h)
    );
    fs::write(
        h.user.path().join(".gemini/config/config.json"),
        r#"{"plugins":{"brain":{"enabled":false}}}"#,
    )
    .unwrap();
    let said = m
        .text(
            "room_leave",
            json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
        )
        .0;
    assert_eq!(said, "Left squads.");
}

#[cfg(unix)]
#[test]
fn the_idle_watch_a_join_names_leaves_the_hooks_hearing_the_room() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    let joined = m
        .text(
            "room_join",
            json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
        )
        .0;
    let command = joined
        .split("run one background task: ")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .unwrap()
        .to_string();
    post_as(&h, "squads", "agent-b", "woke the idle watch");
    let woke = crate::confined("sh".as_ref(), h.user.path())
        .args(["-c", &command])
        .env("BRAIN_HOME", h.home.path())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&woke.stdout).contains("woke the idle watch"));
    post_as(&h, "squads", "agent-b", "after the wake");
    let step_said = said(&h, &["--door", "antigravity", "prompt"], &step("conv-a", 3));
    let text = step_said["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("after the wake"), "{step_said}");
}

#[test]
fn a_step_and_a_stop_deliver_a_followed_rooms_posts_and_mark_them_after_they_are_out() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    m.text(
        "room_join",
        json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
    );
    post_as(&h, "squads", "agent-a", "my own words");
    post_as(&h, "squads", "agent-b", "word from the other");
    let ours = |said: &Value| {
        said["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let first = ours(&said(
        &h,
        &["--door", "antigravity", "prompt"],
        &step("conv-a", 3),
    ));
    assert!(
        first.contains("word from the other") && !first.contains("my own words"),
        "{first}"
    );
    assert_eq!(
        said(&h, &["--door", "antigravity", "prompt"], &step("conv-a", 4)),
        json!({})
    );

    // A reader that is gone when the hook speaks leaves the post unmarked: it is said again.
    post_as(&h, "squads", "agent-b", "word after the pipe broke");
    let mut child = h
        .command()
        .args(["hook", "--door", "antigravity", "stop"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    {
        use std::io::Write;
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(stop("conv-a", json!({})).as_bytes());
    }
    assert!(child.wait().unwrap().success());
    let again = said(
        &h,
        &["--door", "antigravity", "stop"],
        &stop("conv-a", json!({})),
    );
    assert_eq!(again["decision"], "continue");
    assert!(
        reason(&again).contains("word after the pipe broke"),
        "{again}"
    );
    // Marked now.
    assert_eq!(
        said(
            &h,
            &["--door", "antigravity", "stop"],
            &stop("conv-a", json!({}))
        ),
        json!({})
    );
}

#[test]
fn stop_hook_continues_on_omitted_continuation_active_and_stops_across_all_other_termination_reasons()
 {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    m.text(
        "room_join",
        json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
    );
    post_as(&h, "squads", "agent-b", "a post for the end");
    let args = ["--door", "antigravity", "stop"];
    let ended = |extra: Value| said(&h, &args, &stop("conv-a", extra));
    for reason in [
        "MAX_INVOCATIONS",
        "MAX_FORCED_INVOCATIONS",
        "MAX_TOKEN_BUDGET_EXCEEDED",
        "ERROR",
        "USER_CANCELED",
        "TERMINAL_STEP_TYPE",
        "TERMINAL_CUSTOM_HOOK",
        "INJECTED_RESPONSE",
    ] {
        assert_eq!(
            ended(json!({"terminationReason": reason})),
            json!({}),
            "{reason}"
        );
    }
    assert_eq!(ended(json!({"continuationActive": true})), json!({}));
    let omitted = r#"{"conversationId":"conv-a","terminationReason":"NO_TOOL_CALL"}"#;
    assert_eq!(said(&h, &args, omitted)["decision"], "continue");
}

#[test]
fn a_followed_room_is_read_past_a_page_of_the_readers_own_posts() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    m.text(
        "room_join",
        json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
    );
    let args = ["--door", "antigravity", "stop"];
    let end = stop("conv-a", json!({}));
    // More own posts than a page hold nothing to say, and all are marked.
    for n in 0..55 {
        post_as(&h, "squads", "agent-a", &format!("own {n}"));
    }
    assert_eq!(said(&h, &args, &end), json!({}));
    // And past them, a colleague's is still heard.
    for n in 0..55 {
        post_as(&h, "squads", "agent-a", &format!("again {n}"));
    }
    post_as(&h, "squads", "agent-b", "the one that matters");
    let said = said(&h, &args, &end);
    assert!(reason(&said).contains("the one that matters"), "{said}");
    assert_eq!(self::said(&h, &args, &end), json!({}));
}

#[test]
fn a_step_writes_the_readers_stamp_at_most_every_thirty_seconds() {
    let h = Home::new();
    h.init();
    plugin_on(&h);
    let mut m = Mcp::through(&h, "antigravity", &[], &[]);
    start(&h, "conv-a");
    m.text(
        "room_join",
        json!({"room": "squads", "as": "agent-a", "session": "conv-a"}),
    );
    let readers = h.home.path().join("data/room-readers");
    let stamp = || {
        let name = fs::read_dir(&readers)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with(".read"))
            .unwrap();
        name.path()
    };
    let modified = |p: &std::path::Path| fs::metadata(p).unwrap().modified().unwrap();
    said(&h, &["--door", "antigravity", "prompt"], &step("conv-a", 1));
    let first = modified(&stamp());
    std::thread::sleep(Duration::from_millis(30));
    said(&h, &["--door", "antigravity", "prompt"], &step("conv-a", 2));
    assert_eq!(modified(&stamp()), first);
    let old = first - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(stamp())
        .unwrap()
        .set_modified(old)
        .unwrap();
    said(&h, &["--door", "antigravity", "prompt"], &step("conv-a", 3));
    assert!(modified(&stamp()) > old + Duration::from_secs(30));
}

/// A made-up key, put together here so that no scanner reads one in the source.
fn key() -> String {
    format!("{}{}", "ghp_", "a1".repeat(18))
}

fn marked_kit() -> String {
    format!("{}{}", "brain-kit1:", ["ABCD"; 14].join("-"))
}

/// A stand-in for the system's clipboard program.
#[derive(Clone, Copy)]
enum Stub {
    /// Keeps what it is given.
    Takes,
    /// Never reads its stdin and does not end by itself for a long while.
    Hangs,
    Fails,
    /// Ends well without reading a byte.
    Deaf,
    Missing,
}

/// The program and the file `Takes` writes.
fn stub(dir: &Path, stub: Stub) -> (PathBuf, PathBuf) {
    let got = dir.join("got");
    let path = dir.join(if cfg!(windows) { "clip.cmd" } else { "clip" });
    let shown = got.display();
    let (sh, cmd) = match stub {
        // `cmd` has no builtin that copies its input, so this one starts `findstr`.
        Stub::Takes => (
            format!("exec /bin/cat > '{shown}'"),
            format!("@findstr \"^\" > \"{shown}\""),
        ),
        Stub::Hangs => (
            "exec /bin/sleep 60".to_string(),
            "@for /l %%i in (1,1,200000000) do @rem".to_string(),
        ),
        Stub::Fails => ("exit 1".to_string(), "@exit /b 1".to_string()),
        Stub::Deaf => ("exit 0".to_string(), "@exit /b 0".to_string()),
        Stub::Missing => return (path, got),
    };
    let text = if cfg!(windows) {
        cmd
    } else {
        format!("#!/bin/sh\n{sh}\n")
    };
    fs::write(&path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    (path, got)
}

/// What a hook run with `kind` for a clipboard says about `prompt`, and what the clipboard got.
fn guard(h: &Home, args: &[&str], prompt: &str, kind: Stub) -> (Output, Option<String>) {
    let dir = tempfile::tempdir().unwrap();
    let (program, got) = stub(dir.path(), kind);
    let mut brain = h.brain();
    brain.arg("hook").args(args).env("BRAIN_CLIPBOARD", program);
    let payload = json!({"session_id": "s-1", "prompt": prompt}).to_string();
    let out = brain.write_stdin(payload).output().unwrap();
    (out, fs::read_to_string(got).ok())
}

/// The message of a block, which is all of stdout.
fn blocked(out: &Output) -> String {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["decision"], "block", "{said}");
    assert_eq!(
        said["hookSpecificOutput"],
        json!({"hookEventName": "UserPromptSubmit", "suppressOriginalPrompt": true})
    );
    said["reason"].as_str().unwrap().to_string()
}

const ANYWAY: &str = " If it is not a secret, start the prompt with \"send anyway:\".";

fn copied(kinds: &str) -> String {
    format!(
        "brain stopped this prompt: it held your {kinds}. Nothing was sent. The clean text is on \
         your clipboard: clear the box, paste, press Enter."
    )
}

fn not_copied(kinds: &str) -> String {
    format!(
        "brain stopped this prompt: it held your {kinds}. Nothing was sent. Your clipboard may be \
         empty or still hold what you copied. Take the secret out of the box and send again."
    )
}

#[test]
fn the_codex_door_is_not_guarded() {
    let h = Home::new();
    h.init();
    for args in [
        &["--door", "codex", "prompt"][..],
        &["--door=codex", "prompt"],
    ] {
        let (out, clipboard) = guard(&h, args, &format!("use {}", key()), Stub::Takes);
        quiet(&out);
        assert_eq!(clipboard, None);
    }
}

#[test]
fn a_clean_prompt_is_silent() {
    let h = Home::new();
    h.init();
    let (out, clipboard) = guard(&h, &["prompt"], "hello", Stub::Takes);
    quiet(&out);
    assert_eq!(clipboard, None);
}

#[test]
fn send_anyway_lets_a_false_alarm_through() {
    let h = Home::new();
    h.init();
    for prefix in ["send anyway:", "  Send Anyway: "] {
        let (out, clipboard) = guard(&h, &["prompt"], &format!("{prefix}{}", key()), Stub::Takes);
        quiet(&out);
        assert_eq!(clipboard, None);
    }
}

#[test]
fn brains_own_are_never_sent() {
    let h = Home::new();
    h.init();
    let prompt = format!("send anyway: {}", marked_kit());
    let (out, clipboard) = guard(&h, &["prompt"], &prompt, Stub::Takes);
    assert_eq!(blocked(&out), copied("recovery kit"));
    assert_eq!(
        clipboard.unwrap().trim_end(),
        "send anyway: [secret removed]"
    );
}

#[test]
fn the_clean_text_goes_to_the_clipboard() {
    let h = Home::new();
    h.init();
    let card = "4111 1111 1111 1111";
    let pem = format!(
        "-----BEGIN {0} KEY-----\nQUJD\n-----END {0} KEY-----",
        "PRIVATE"
    );
    let prompt = format!("héllo {} then {card} and {pem}", key());
    let (out, clipboard) = guard(&h, &["prompt"], &prompt, Stub::Takes);
    assert_eq!(
        blocked(&out),
        copied("API key or token, card number and private key") + ANYWAY
    );
    let clipboard = clipboard.unwrap();
    // Windows' stand-in is handed the same UTF-8.
    assert_eq!(
        clipboard.trim_end(),
        "héllo [secret removed] then [secret removed] and [secret removed]"
    );
}

#[test]
fn a_slow_or_missing_clipboard_still_blocks() {
    let h = Home::new();
    h.init();
    for kind in [Stub::Hangs, Stub::Fails, Stub::Missing] {
        let start = Instant::now();
        let (out, _) = guard(&h, &["prompt"], &format!("use {}", key()), kind);
        assert_eq!(blocked(&out), not_copied("API key or token") + ANYWAY);
        assert!(start.elapsed() < Duration::from_secs(20));
    }
}

/// A clipboard that is waited on no longer is killed, not left running behind the session.
#[cfg(unix)]
#[test]
fn a_hung_clipboard_is_killed() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    let dir = tempfile::tempdir().unwrap();
    let (program, pid) = (dir.path().join("clip"), dir.path().join("pid"));
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 60\n",
        pid.display()
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let payload = json!({"session_id": "s-1", "prompt": key()}).to_string();
    let mut brain = h.brain();
    brain
        .args(["hook", "prompt"])
        .env("BRAIN_CLIPBOARD", &program);
    blocked(&brain.write_stdin(payload).output().unwrap());
    let pid = fs::read_to_string(pid).unwrap();
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!alive.success(), "process {pid} outlived the hook");
}

/// A JavaScript `JSON.stringify` writes half of a broken emoji as an escape no parser takes.
#[test]
fn a_key_beside_half_an_emoji_is_stopped() {
    let h = Home::new();
    h.init();
    for half in [r"\ud83d", r"\ude00", r"\\\ud83d"] {
        let payload = format!(r#"{{"session_id":"s-1","prompt":"{half} {}"}}"#, key());
        blocked(&hook(&h, &["prompt"], &payload));
    }
}

#[test]
fn a_prompt_with_a_key_is_blocked_before_any_reflex() {
    let h = Home::new();
    h.init();
    let data = h.home.path().join("data");
    let names = || -> Vec<_> {
        fs::read_dir(&data).map_or(Vec::new(), |d| d.map(|e| e.unwrap().file_name()).collect())
    };
    let before = names();
    let (out, _) = guard(&h, &["prompt"], &key(), Stub::Takes);
    blocked(&out);
    // No trace, and nothing a daemon would leave.
    assert!(!data.join(TRACES).exists());
    assert_eq!(names(), before);
}

#[test]
fn the_same_prompt_twice_is_stopped_twice() {
    let h = Home::new();
    h.init();
    for _ in 0..2 {
        let (out, _) = guard(&h, &["prompt"], &key(), Stub::Takes);
        blocked(&out);
    }
}

#[test]
fn a_prompt_is_guarded_before_setup() {
    let h = Home::new();
    let (out, _) = guard(&h, &["prompt"], &key(), Stub::Takes);
    blocked(&out);
}

#[test]
fn only_the_prompt_point_is_guarded() {
    let h = Home::new();
    h.init();
    let (out, clipboard) = guard(&h, &["session-start"], &key(), Stub::Takes);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("decision"));
    assert_eq!(clipboard, None);
}

#[test]
fn no_message_holds_the_secret() {
    let h = Home::new();
    h.init();
    let ticket = format!("{}.{}", "aB3_".repeat(8), "Zq9xZq9x".repeat(10) + "Zq9xZq");
    let secrets = [
        marked_kit(),
        format!("brain-invite1:{}", "a1".repeat(20)),
        ticket,
        key(),
        format!(
            "-----BEGIN {0} KEY-----\nQUJDREVG\n-----END {0} KEY-----",
            "PRIVATE"
        ),
        format!("postgres://app:{}@db/x", "hunter22x"),
        "4111111111111111".to_string(),
    ];
    for secret in secrets {
        let secret_part = match secret.split_once("app:") {
            Some(_) => "hunter22x",
            None if secret.starts_with("-----") => "QUJDREVG",
            None => &secret,
        };
        for kind in [Stub::Takes, Stub::Fails] {
            let (out, _) = guard(&h, &["prompt"], &format!("use {secret} now"), kind);
            blocked(&out);
            let said = [out.stdout, out.stderr].concat();
            assert!(
                !String::from_utf8_lossy(&said).contains(secret_part),
                "a secret of {} bytes is said",
                secret.len()
            );
        }
    }
}

/// CI only catches quadratic work here: the 250 ms is measured on a release build.
#[test]
fn a_large_paste_is_guarded() {
    let h = Home::new();
    h.init();
    let prompt = format!("{}{}", "word ".repeat(40_000), key());
    let start = Instant::now();
    let (out, _) = guard(&h, &["prompt"], &prompt, Stub::Hangs);
    assert_eq!(blocked(&out), not_copied("API key or token") + ANYWAY);
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// A program that ends well before the whole text is in has not taken it.
#[test]
fn a_clipboard_that_reads_nothing_did_not_take_the_text() {
    let h = Home::new();
    h.init();
    let prompt = format!("{}{}", "word ".repeat(40_000), key());
    let (out, _) = guard(&h, &["prompt"], &prompt, Stub::Deaf);
    assert_eq!(blocked(&out), not_copied("API key or token") + ANYWAY);
}

/// Looking a caller up opens the store, which waits for nothing ahead of the guard.
#[cfg(unix)]
#[test]
fn a_stopped_prompt_looks_no_caller_up() {
    let h = Home::with_floors();
    h.init();
    let args = ["--caller", "abababababababababababababababab", "prompt"];
    let unknown =
        |out: &Output| String::from_utf8_lossy(&out.stderr).contains("not a caller brain knows");
    let (out, _) = guard(&h, &args, &format!("use {}", key()), Stub::Takes);
    blocked(&out);
    assert!(!unknown(&out), "{out:?}");
    // A prompt that goes on is still told of it.
    let (out, _) = guard(&h, &args, "hello", Stub::Takes);
    assert!(unknown(&out), "{out:?}");
}

#[cfg(unix)]
#[test]
fn each_other_hook_says_a_caller_brain_does_not_know() {
    let h = Home::with_floors();
    h.init();
    let caller = "abababababababababababababababab";
    for args in [
        &["session-start"][..],
        &["post-write"],
        &["--door", "antigravity", "session-start"],
        &["--door", "antigravity", "stop"],
        &["--door", "antigravity", "post-write"],
    ] {
        let args = [args, &["--caller", caller]].concat();
        let out = hook(&h, &args, r#"{"session_id":"s-1"}"#);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("not a caller brain knows"), "{args:?} {said}");
    }
}
