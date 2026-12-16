//! Sessions that share one daemon's models. Each test starts a live daemon and several `brain mcp`
//! children, and asks what each child loaded for itself. The checks are counts a child reports on
//! exit and the daemon's own status, never how long a search took, so a slow runner cannot fail
//! them.

use std::path::PathBuf;

use brain_index::infer;
use serde_json::{Value, json};

use super::Home;
use super::daemon::{Daemon, until};
use super::mcp::{Mcp, indexed};
use super::sessions::{ago, session, turn};

const BUSY: &str = "brain search is busy with other requests right now; try again in a moment.";

/// What the daemon runs on: the hash embedder and the word-overlap scorer, which need no model.
const HOST: [(&str, &str); 1] = [("BRAIN_TEST_EMBEDDER", "1")];
const AUDIT: &str = "BRAIN_TEST_INFER_AUDIT";

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

fn serving(h: &Home) {
    until(
        "the daemon serves its models",
        || infer::status(&data(h)).is_some(),
        || "not serving".into(),
    );
}

/// What a server reported as it went: its models asked of the daemon and loaded here.
#[derive(Debug)]
struct Audit {
    ort_loaded: bool,
    local_loads: usize,
    remote_calls: usize,
    busy_hits: usize,
}

fn audit(h: &Home, mut m: Mcp, err: &str) -> Audit {
    m.hang_up();
    m.exited();
    let said = std::fs::read_to_string(h.home.path().join(err)).unwrap();
    let line = said
        .lines()
        .find(|l| l.starts_with("infer_audit "))
        .unwrap_or_else(|| panic!("no audit line in {said}"));
    let field = |name: &str| -> &str {
        line.split_whitespace()
            .find_map(|w| w.strip_prefix(&format!("{name}=")))
            .unwrap()
    };
    Audit {
        ort_loaded: field("ort_loaded") == "true",
        local_loads: field("local_loads").parse().unwrap(),
        remote_calls: field("remote_calls").parse().unwrap(),
        busy_hits: field("busy_hits").parse().unwrap(),
    }
}

fn ask(m: &mut Mcp, tool: &str, query: &str) -> (String, bool) {
    m.text(tool, json!({"query": query}))
}

/// Starts `n` servers and has each search at once, once all are up.
fn together(
    h: &Home,
    n: usize,
    tool: &'static str,
    query: &'static str,
) -> Vec<(String, bool, Audit)> {
    let servers: Vec<(Mcp, String)> = (0..n)
        .map(|i| {
            let err = format!("mcp{i}.err");
            (Mcp::start_logging(h, &[(AUDIT, "1")], &err), err)
        })
        .collect();
    let gate = std::sync::Arc::new(std::sync::Barrier::new(n));
    let runs: Vec<_> = servers
        .into_iter()
        .map(|(mut m, err)| {
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.wait();
                let (text, failed) = ask(&mut m, tool, query);
                #[cfg(unix)]
                eprintln!(
                    "mcp rss kb: {}",
                    String::from_utf8_lossy(
                        &std::process::Command::new("ps")
                            .args(["-o", "rss=", "-p", &m.pid().to_string()])
                            .output()
                            .unwrap()
                            .stdout
                    )
                    .trim()
                );
                (text, failed, m, err)
            })
        })
        .collect();
    runs.into_iter()
        .map(|run| {
            let (text, failed, m, err) = run.join().unwrap();
            (text, failed, audit(h, m, &err))
        })
        .collect()
}

#[test]
fn six_concurrent_mcp_sessions_share_one_daemon_model_pair() {
    let h = indexed(&[("a.md", "the gate code is behind the mailbox\n")]);
    let _daemon = Daemon::start_with(&h, &HOST);
    serving(&h);
    let found = together(&h, 6, "search_my_brain", "mailbox");
    for (text, failed, audit) in &found {
        assert!(!failed, "{text}");
        assert!(text.contains("path=\"a.md\""), "{text}");
        assert!(!audit.ort_loaded, "{audit:?}");
        assert_eq!(audit.local_loads, 0, "{audit:?}");
        assert!(audit.remote_calls >= 2, "{audit:?}");
        assert_eq!(audit.busy_hits, 0, "{audit:?}");
    }
    let host = infer::status(&data(&h)).unwrap();
    assert!(host.embed_calls >= 6, "{host:?}");
    assert!(host.rerank_calls >= 6, "{host:?}");
    assert_eq!(host.busy_rejections, 0, "{host:?}");
}

#[test]
fn busy_overload_never_loads_local_models() {
    let h = indexed(&[("a.md", "the gate code is behind the mailbox\n")]);
    let _daemon = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_INFER_QUEUE_CAP", "1"),
            ("BRAIN_TEST_INFER_PAUSE_MS", "1500"),
        ],
    );
    serving(&h);
    let found = together(&h, 4, "search_my_brain", "mailbox");
    let busy: Vec<_> = found
        .iter()
        .filter(|(text, ..)| text.contains(BUSY))
        .collect();
    assert!(!busy.is_empty(), "{found:?}");
    for (text, failed, audit) in &found {
        assert!(!audit.ort_loaded, "{audit:?}");
        assert_eq!(audit.local_loads, 0, "{audit:?}");
        // An answer is the notes, and anything else is the retryable message.
        assert!(
            text.contains("path=\"a.md\"") || (*failed && text.contains(BUSY)),
            "{text}"
        );
    }
    assert!(
        busy.iter()
            .all(|(_, failed, audit)| *failed && audit.busy_hits >= 1)
    );
    assert!(infer::status(&data(&h)).unwrap().busy_rejections >= 1);
}

#[test]
fn daemon_down_falls_back_locally() {
    let h = indexed(&[("a.md", "the gate code is behind the mailbox\n")]);
    let mut m = Mcp::start_logging(&h, &[(AUDIT, "1"), HOST[0]], "mcp0.err");
    let (text, failed) = ask(&mut m, "search_my_brain", "mailbox");
    assert!(!failed, "{text}");
    assert!(text.contains("path=\"a.md\""), "{text}");
    let audit = audit(&h, m, "mcp0.err");
    assert!(audit.local_loads >= 1, "{audit:?}");
    assert_eq!(audit.remote_calls, 0, "{audit:?}");
}

/// A daemon that holds no models, beside the socket a killed one left, serves no one: sessions
/// load their own and are never told the host is busy.
#[test]
fn a_daemon_with_no_models_is_not_busy_for_ever() {
    let h = indexed(&[("a.md", "the gate code is behind the mailbox\n")]);
    let mut first = Daemon::start_with(&h, &HOST);
    serving(&h);
    first.kill();
    // A runtime that is not there and no test embedder: nothing to serve, and nothing fetched.
    let gone = h.home.path().join("no-runtime");
    let bare = Daemon::start_with(&h, &[("ORT_DYLIB_PATH", gone.to_str().unwrap())]);
    bare.wait_for_passes(1);
    let mut m = Mcp::start_logging(&h, &[(AUDIT, "1"), HOST[0]], "mcp0.err");
    let (text, failed) = ask(&mut m, "search_my_brain", "mailbox");
    assert!(!failed, "{text}");
    assert!(!text.contains(BUSY), "{text}");
    assert!(text.contains("path=\"a.md\""), "{text}");
    let audit = audit(&h, m, "mcp0.err");
    assert!(audit.local_loads >= 1, "{audit:?}");
    assert_eq!(audit.busy_hits, 0, "{audit:?}");
}

#[test]
fn shared_only_scope_never_leaks_private_notes() {
    let h = indexed(&[
        ("shared.md", "quokka in the open\n"),
        ("private/p.md", "quokka in the private folder\n"),
        (
            "hidden.md",
            "---\nvisibility: private\n---\nquokka declared private\n",
        ),
    ]);
    h.share_all();
    let _daemon = Daemon::start_with(&h, &HOST);
    serving(&h);
    let runs: Vec<_> = [
        "search_company",
        "search_my_brain",
        "search_company",
        "search_company",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, tool)| {
        let mut m = Mcp::start_logging(&h, &[(AUDIT, "1")], &format!("mcp{i}.err"));
        std::thread::spawn(move || {
            let (text, failed) = ask(&mut m, tool, "quokka");
            (tool, text, failed, m)
        })
    })
    .collect();
    for run in runs {
        let (tool, text, failed, _m) = run.join().unwrap();
        assert!(!failed, "{text}");
        assert!(text.contains("shared.md"), "{text}");
        if tool == "search_company" {
            assert!(!text.contains("private/p.md"), "{text}");
            assert!(!text.contains("hidden.md"), "{text}");
            assert!(!text.contains("private folder"), "{text}");
        }
    }
}

#[test]
fn capture_withdraw_and_past_sessions_stay_remote() {
    let h = indexed(&[]);
    h.run(&["transcripts", "on"]);
    session(
        &h,
        "-work",
        "f0",
        &turn(
            "s1",
            "s1",
            "/work/kiln",
            ago(3_600),
            "where is the celadon glaze kept",
            "The celadon glaze is kept on the top shelf of the kiln shed.",
        ),
    );
    h.run(&["transcripts", "run"]);
    let _daemon = Daemon::start_with(&h, &HOST);
    serving(&h);
    let mut m = Mcp::start_logging(&h, &[(AUDIT, "1")], "mcp0.err");
    // A question no note answers is a gap, and the past session answers it.
    let (text, failed) = ask(&mut m, "search_my_brain", "where is the celadon glaze kept");
    assert!(!failed, "{text}");
    assert!(text.contains("logged as a gap"), "{text}");
    assert!(text.contains("<session id=\"s1\""), "{text}");
    // The save that answers it takes the gap back, which asks the daemon's scorer.
    let (text, failed) = m.text(
        "capture",
        json!({"title": "Celadon glaze",
               "text": "where is the celadon glaze kept: on the top shelf."}),
    );
    assert!(!failed, "{text}");
    let audit = audit(&h, m, "mcp0.err");
    assert!(!audit.ort_loaded, "{audit:?}");
    assert_eq!(audit.local_loads, 0, "{audit:?}");
    let gaps: Value = serde_json::from_str(&h.run(&["gaps", "--json"])).unwrap();
    assert!(!gaps.to_string().contains("celadon"), "{gaps}");
    let host = infer::status(&data(&h)).unwrap();
    assert!(host.rerank_calls >= 2, "{host:?}");
}

#[test]
fn two_concurrent_callers_with_past_sessions_never_hit_busy() {
    let h = indexed(&[(
        "glaze.md",
        "the celadon glaze is kept on the top shelf of the kiln shed\n",
    )]);
    h.run(&["transcripts", "on"]);
    session(
        &h,
        "-work",
        "f0",
        &turn(
            "s1",
            "s1",
            "/work/kiln",
            ago(3_600),
            "where is the celadon glaze kept",
            "The celadon glaze is kept on the top shelf of the kiln shed.",
        ),
    );
    h.run(&["transcripts", "run"]);
    let _daemon = Daemon::start_with(&h, &HOST);
    serving(&h);
    let runs: Vec<_> = (0..2)
        .map(|i| {
            let mut m = Mcp::start_logging(&h, &[(AUDIT, "1")], &format!("mcp{i}.err"));
            std::thread::spawn(move || {
                let res = ask(&mut m, "search_my_brain", "where is the celadon glaze kept");
                (res, m)
            })
        })
        .collect();
    for run in runs {
        let ((text, failed), _m) = run.join().unwrap();
        assert!(!failed, "{text}");
        assert!(text.contains("path=\"glaze.md\""), "{text}");
        assert!(text.contains("<session id=\"s1\""), "{text}");
    }
    let host = infer::status(&data(&h)).unwrap();
    assert_eq!(host.busy_rejections, 0, "{host:?}");
    assert!(host.rerank_calls >= 4, "{host:?}");
}

#[test]
fn status_names_the_shared_models() {
    let h = indexed(&[]);
    assert!(h.run(&["status"]).contains("Shared models: off"));
    let _daemon = Daemon::start_with(&h, &HOST);
    serving(&h);
    let said = h.run(&["status"]);
    assert!(
        said.contains("Shared models: ready (1 workers, reranking on cpu, embedding on cpu, 0 searches, 0 busy)"),
        "{said}"
    );
}
