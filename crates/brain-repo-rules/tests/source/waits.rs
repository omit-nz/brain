fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root())
        .args(args)
        .output()
        .expect("git runs");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Every file git tracks or would track, with its text.
fn repo_files() -> Vec<(String, String)> {
    let listed = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])
    .expect("the checkout is a git repository");
    let paths: BTreeSet<&str> = listed.split('\0').filter(|p| !p.is_empty()).collect();
    paths
        .into_iter()
        // A file taken away and not yet staged is not there.
        .filter_map(|p| Some((p.to_string(), std::fs::read(root().join(p)).ok()?)))
        .map(|(p, bytes)| (p, String::from_utf8_lossy(&bytes).into_owned()))
        .collect()
}

/// Prints every wait, for the report: `cargo test -p brain-repo-rules --test source -- --ignored
/// --exact --nocapture waits::print_the_waits`.
#[test]
#[ignore = "prints, and checks nothing"]
fn print_the_waits() {
    for w in waits(&repo_files(), "") {
        println!(
            "{:?}\t{:?}\t{}\t{}:{}\t{}\t{}\t{}",
            w.lang,
            w.kind,
            w.seconds.map_or("?".into(), |s| s.to_string()),
            w.path,
            w.line,
            w.place,
            w.detector,
            w.argument.split_whitespace().collect::<Vec<_>>().join(" "),
        );
    }
}

/// What `waits.toml` allows: how many waits each place in each file may hold.
#[derive(Default)]
struct List {
    allowed: BTreeMap<(String, String), i64>,
    /// How many of them stay, and how many are still to be fixed.
    stays: i64,
    fix: i64,
}

/// Reads the list, refusing an entry that does not say what the rule asks of it.
fn list(text: &str) -> Result<List, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("{LIST}: {e}"))?;
    let mut out = List::default();
    let mut clocks = BTreeSet::new();
    if let Some(other) = table
        .keys()
        .find(|k| !matches!(k.as_str(), "stays" | "fix"))
    {
        return Err(format!("{LIST} holds [[stays]] and [[fix]], not {other}"));
    }
    for part in ["stays", "fix"] {
        let entries = table.get(part).and_then(|p| p.as_array());
        for entry in entries.into_iter().flatten() {
            let entry = entry.as_table().ok_or("an entry is a table")?;
            let word = |key: &str| {
                entry
                    .get(key)
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.trim().is_empty())
            };
            let file = word("file").ok_or("an entry names no file")?;
            let refuse = |why: &str| Err(format!("{file}, under [[{part}]]: {why}"));
            for key in ["event", "reason"] {
                if word(key).is_none() {
                    return refuse(&format!("no {key}"));
                }
            }
            match (part, word("because"), word("clock")) {
                ("stays", Some("program" | "system"), None) | ("fix", None, None) => {}
                ("stays", Some("clock"), Some(clock)) => {
                    if !clocks.insert(clock.to_string()) {
                        return refuse("a clock has one test that it is wired up");
                    }
                }
                ("stays", ..) => {
                    return refuse(
                        "`because` is program or system, or clock with the `clock` it wires up",
                    );
                }
                _ => return refuse("a wait to be fixed has no `because`"),
            }
            let Some(places) = entry.get("in").and_then(|p| p.as_table()) else {
                return refuse("`in` holds how many waits each function has");
            };
            let mut sum = 0;
            for (place, n) in places {
                let Some(n) = n.as_integer().filter(|n| *n > 0) else {
                    return refuse(&format!("{place} has no count"));
                };
                sum += n;
                *out.allowed
                    .entry((file.to_string(), place.clone()))
                    .or_default() += n;
            }
            let count = entry.get("count").and_then(|c| c.as_integer());
            if count != Some(sum) || sum == 0 {
                return refuse(&format!("`count` is {count:?} and `in` adds up to {sum}"));
            }
            if word("because") == Some("clock") && sum != 1 {
                return refuse("a clock has one test that it is wired up");
            }
            match part {
                "stays" => out.stays += sum,
                _ => out.fix += sum,
            }
        }
    }
    Ok(out)
}

/// Where the waits found and the waits listed differ.
fn differences(found: &[Wait], list: &List) -> Vec<String> {
    let mut held: BTreeMap<(String, String), Vec<&Wait>> = BTreeMap::new();
    for wait in found {
        held.entry((wait.path.clone(), wait.place.clone()))
            .or_default()
            .push(wait);
    }
    let mut out = Vec::new();
    for ((file, place), waits) in &held {
        let allowed = list
            .allowed
            .get(&(file.clone(), place.clone()))
            .copied()
            .unwrap_or(0);
        if waits.len() as i64 > allowed {
            let at: Vec<String> = waits
                .iter()
                .map(|w| format!("line {} ({})", w.line, w.detector))
                .collect();
            out.push(format!(
                "a new wait: {file}, in {place}: {} found, {allowed} listed: {}",
                waits.len(),
                at.join(", ")
            ));
        }
    }
    for ((file, place), allowed) in &list.allowed {
        let found = held
            .get(&(file.clone(), place.clone()))
            .map_or(0, |w| w.len() as i64);
        if found < *allowed {
            out.push(format!(
                "a fixed wait still listed: {file}, in {place}: {found} found, {allowed} listed. \
                 Lower its count in {LIST}, or take it out"
            ));
        }
    }
    out
}

/// Where a list allows more than the one before it. A function may move to another file, and an
/// entry from `fix` to `stays`; neither adds a wait.
fn grown(before: &List, now: &List) -> Vec<String> {
    let by_place = |list: &List| {
        let mut out: BTreeMap<String, i64> = BTreeMap::new();
        for ((_, place), n) in &list.allowed {
            *out.entry(place.clone()).or_default() += n;
        }
        out
    };
    let before = by_place(before);
    by_place(now)
        .into_iter()
        .filter_map(|(place, n)| {
            let had = before.get(&place).copied().unwrap_or(0);
            (n > had).then(|| format!("{LIST} grew: {place} had {had} waits listed, now {n}"))
        })
        .collect()
}

/// The list as it was: on the commit a pull request, the queue or a push starts from in CI, and
/// where this branch left main on a person's computer. None where that commit had no list.
fn list_before() -> Option<String> {
    let commit = |name: &str| {
        git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ])
        .map(|c| c.trim().to_string())
    };
    let base = if std::env::var_os("GITHUB_ACTIONS").is_some() {
        commit("HEAD^1").expect("the checkout holds HEAD's first parent: `fetch-depth: 2`")
    } else {
        git(&["merge-base", "HEAD", "origin/main"])
            .map(|c| c.trim().to_string())
            .or_else(|| commit("HEAD"))
            .expect("the checkout has a commit")
    };
    git(&["show", &format!("{base}:{LIST}")])
}

/// Test files in a language this check does not read, which could hold any wait unseen.
fn unread(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, text)| is_test_path(path) && lang(path, text).is_none())
        .filter(|(path, _)| {
            let name = path.rsplit('/').next().unwrap();
            match name.rsplit_once('.') {
                Some((_, ext)) => !name.starts_with('.') && !DATA.contains(&ext),
                None => false,
            }
        })
        .map(|(path, _)| format!("{path}: no detector reads this language"))
        .collect()
}

#[test]
fn no_test_waits_a_fixed_time() {
    let files = repo_files();
    let text = std::fs::read_to_string(root().join(LIST)).unwrap();
    let mut bad = unread(&files);
    bad.extend(differences(&waits(&files, ""), &list(&text).unwrap()));
    assert!(bad.is_empty(), "{}\n\n{WHAT_TO_DO}", bad.join("\n"));
}

#[test]
fn the_list_of_waits_only_shrinks() {
    let text = std::fs::read_to_string(root().join(LIST)).unwrap();
    let Some(before) = list_before() else {
        return;
    };
    let bad = grown(&list(&before).unwrap(), &list(&text).unwrap());
    assert!(bad.is_empty(), "{}\n\n{WHAT_TO_DO}", bad.join("\n"));
}

/// One file of test code in each language, by the path that makes it one.
const RS: &str = "crates/a/tests/it/a.rs";
const JS: &str = "tools/a.test.mjs";
const SH: &str = "scripts/a.test.sh";
const SWIFT: &str = "plugins/a/Tests/ATests/A.swift";
const PY: &str = "scripts/a.test.py";
const PS: &str = "scripts/a.test.ps1";

fn file(path: &str, text: &str) -> Vec<(String, String)> {
    vec![(path.into(), text.replace('@', ""))]
}

fn found(path: &str, text: &str) -> Vec<&'static str> {
    let waits = waits(&file(path, text), "");
    waits.iter().map(|w| w.detector).collect()
}

/// A wait for each detector, which it alone finds.
const PLANTS: &[(&str, &str, &str)] = &[
    ("rust sleep", RS, "fn t() { std::thread::sl@eep(D); }"),
    ("rust sleep", RS, "fn t() { sl@eep(D).await; }"),
    ("rust sleep", RS, "fn t() { let nap = thread::sl@eep; }"),
    ("rust sleep", RS, "use std::thread::sl@eep as nap;"),
    (
        "rust sleep",
        RS,
        "fn t() { tokio::time::sl@eep_until(t).await; }",
    ),
    ("rust park", RS, "fn t() { thread::park_@timeout(D); }"),
    (
        "rust timed receive",
        RS,
        "fn t() { rx.recv_@timeout(D).unwrap(); }",
    ),
    (
        "rust timed receive",
        RS,
        "fn t() { cv.wait_@timeout_while(g, D, f); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { conn.busy_@timeout(D).unwrap(); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { s.set_read_@timeout(Some(D)); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { tokio::time::time@out(D, f).await; }",
    ),
    (
        "rust tokio timer",
        RS,
        "fn t() { tokio::time::inter@val(D); }",
    ),
    (
        "rust yield",
        RS,
        "fn t() { while !on() { thread::yield_@now(); } }",
    ),
    (
        "rust yield",
        RS,
        "fn t() { while !on() { std::hint::spin_@loop(); } }",
    ),
    (
        RUST_POLL,
        RS,
        "fn t() { while at.elapsed() < D { if done() { break; } } }",
    ),
    (
        RUST_POLL,
        RS,
        "fn t() { loop { if rx.try_recv().is_ok() { break; } } }",
    ),
    (RUST_POLL, RS, "fn t() { while !on.load(SeqCst) {} }"),
    (
        ARGUMENT,
        RS,
        "fn t() { script(\"#!/bin/sh\\nsl@eep 30\\n\"); }",
    ),
    (
        ARGUMENT,
        RS,
        "fn t() { Command::new(\"sl@eep\").arg(\"5\"); }",
    ),
    (
        "node timer",
        JS,
        "await new Promise((r) => setTime@out(r, 50));",
    ),
    ("node timer", JS, "const nap = promisify(setTime@out);"),
    ("node timer", JS, "setInter@val(look, 50);"),
    (
        "node timer",
        JS,
        "import { setTimeout as nap } from 'node:timers/promises';\nawait n@ap(50);",
    ),
    ("node blocking wait", JS, "Atomics.wa@it(cell, 0, 0, 50);"),
    (
        "node time limit",
        JS,
        "fetch(u, { signal: AbortSignal.time@out(50) });",
    ),
    (
        "node time limit",
        JS,
        "spawnSync('x', [], { time@out: 5000 });",
    ),
    (
        NODE_POLL,
        JS,
        "while (Date.now() < end) { if (done()) break; }",
    ),
    ("shell sleep", SH, "until [ -e x ]; do sl@eep 0.1; done"),
    ("shell sleep", SH, "cat >stub <<'E'\nsl@eep 5\nE"),
    (
        "shell sleep",
        ".github/workflows/ci.yml",
        "      - run: |\n          sl@eep 5\n",
    ),
    ("shell time limit", SH, "time@out 5 ./server"),
    ("shell time limit", SH, "read -r -t@ 5 line"),
    ("shell empty loop", SH, "until [ -e x ]; do@ :; done"),
    (
        "swift sleep",
        SWIFT,
        "func t() async { try await Task.sl@eep(for: .seconds(1)) }",
    ),
    ("swift sleep", SWIFT, "func t() { usl@eep(500) }"),
    (
        "swift timer",
        SWIFT,
        "func t() { queue.async@After(deadline: .now() + 1) { x() } }",
    ),
    (
        "swift time limit",
        SWIFT,
        "func t() { wait(for: [e], time@out: 5) }",
    ),
    (
        "swift yield",
        SWIFT,
        "func t() async { while !done { await Task.yi@eld() } }",
    ),
    (
        SWIFT_POLL,
        SWIFT,
        "func t() { while Date() < end { if done { break } } }",
    ),
    ("python sleep", PY, "def t():\n    time.sl@eep(1)\n"),
    (
        "python sleep",
        PY,
        "from time import sleep as nap\nn@ap(1)\n",
    ),
    ("python time limit", PY, "subprocess.run(x, time@out=5)\n"),
    ("python time limit", PY, "done.wa@it(5)\n"),
    ("python timer", PY, "threading.Tim@er(5, f).start()\n"),
    (
        PYTHON_POLL,
        PY,
        "while time.monotonic() < end:\n    if done():\n        break\n",
    ),
    (ARGUMENT, PY, "subprocess.run([\"sl@eep\", \"5\"])\n"),
    ("powershell sleep", PS, "Start-Sl@eep -Seconds 1"),
    ("powershell time limit", PS, "$p.WaitFor@Exit(5000)"),
    (
        POWERSHELL_POLL,
        PS,
        "while ((Get-Date) -lt $end) { Test-Path x }",
    ),
    // Two waits: the one in the helper, and the one its caller asks it for.
    (
        HELPER,
        RS,
        "fn quiet(d: Duration) { nap(d); }\nfn nap(d: Duration) { thread::sl@eep(d); }\n\
         fn t() { quiet(Duration::from_secs(5)); }",
    ),
];

#[test]
fn every_detector_finds_its_wait_and_no_other_does() {
    for (name, path, text) in PLANTS {
        let plant = file(path, text);
        let of = |without: &str| {
            let mut found: Vec<&str> = waits(&plant, without).iter().map(|w| w.detector).collect();
            if *name == HELPER {
                found.retain(|d| *d != "rust sleep");
            }
            found
        };
        assert_eq!(of(""), [*name], "{text}");
        assert!(of(name).is_empty(), "{text}: found without {name}");
    }
    let planted: BTreeSet<&str> = PLANTS.iter().map(|p| p.0).collect();
    let detectors = DETECTORS.iter().map(|d| d.name);
    let all: BTreeSet<&str> = detectors.chain(STRUCTURAL.iter().copied()).collect();
    assert_eq!(planted, all, "each detector has a wait only it finds");
}

#[test]
fn a_test_with_a_clock_it_controls_passes() {
    for (path, text) in [
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn t() {\n    tokio::time::sl@eep(D).await;\n    \
             tokio::time::advance(D).await;\n}",
        ),
        (
            RS,
            "#[tokio::test]\nasync fn t() {\n    tokio::time::pause();\n    tokio::time::sl@eep(D).await;\n}",
        ),
        (
            RS,
            "fn t() { let clock = FixedClock(at); assert!(due(&clock)); }",
        ),
        (RS, "fn t() { clock.sleep(D); waiter.wait(Some(D)); }"),
        (
            JS,
            "test('a', (t) => {\n  t.mock.timers.enable({ apis: ['setTimeout'] });\n  \
             setTime@out(f, 9000);\n  t.mock.timers.tick(9000);\n});",
        ),
        (
            JS,
            "describe('a', () => {\n  beforeEach(() => {\n    mock.timers.enable();\n  });\n  \
             it('b', () => {\n    setTime@out(f, 9000);\n    mock.timers.tick(9000);\n  });\n});",
        ),
        (
            SWIFT,
            "func t() async { try await clock.sleep(for: .seconds(9)) }",
        ),
        (
            PY,
            "time.sleep = fake\nwith mock.patch(\"time.sleep\"):\n    run()\n",
        ),
    ] {
        assert_eq!(found(path, text), Vec::<&str>::new(), "{text}");
    }
}

#[test]
fn a_controlled_clock_excuses_only_what_it_moves() {
    for (path, text) in [
        // Another test's clock.
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn a() {}\n#[tokio::test]\nasync fn b() { \
             tokio::time::sl@eep(D).await; }",
        ),
        // A paused tokio clock does not move the thread's.
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn a() { std::thread::sl@eep(D); }",
        ),
        // The date alone is mocked.
        (
            JS,
            "test('a', (t) => {\n  t.mock.timers.enable({ apis: ['Date'] });\n  setTime@out(f, 9000);\n});",
        ),
        // The mock is over, or was another test's.
        (
            JS,
            "test('a', () => {\n  mock.timers.enable();\n  mock.timers.reset();\n  setTime@out(f, 9000);\n});",
        ),
        (
            JS,
            "test('a', () => {\n  mock.timers.enable();\n});\ntest('b', () => {\n  setTime@out(f, 9000);\n});",
        ),
    ] {
        assert_eq!(found(path, text).len(), 1, "{text}");
    }
}

#[test]
fn what_only_reads_like_a_wait_passes() {
    for (path, text) in [
        (
            RS,
            "// thread::sl@eep(D)\n/* rx.recv_@timeout(D) */\nfn t() {}",
        ),
        (
            RS,
            "fn t() { assert!(ok, \"the threads sleep until woken\"); }",
        ),
        (RS, "use std::thread::sleep;\nfn sleep(d: Duration) {}"),
        (
            RS,
            "fn t() { conn.busy_@timeout(Duration::ZERO); s.set_read_@timeout(None); }",
        ),
        (
            RS,
            "fn t() { let c = '\"'; let l: &'static str = \"\"; rx.recv().unwrap(); }",
        ),
        (
            RS,
            "fn t() { while let Ok(x) = rx.try_recv() { got.push(x); } }",
        ),
        (
            RS,
            "fn t() { let r = r#\"a \" thread::sl@eep(D) \"#; child.wait(); }",
        ),
        // Not a poll: the clock is read to say how long it took.
        (
            RS,
            "fn t() { loop { let at = Instant::now(); if go(at) { break; } } }",
        ),
        (
            JS,
            "const at = 4 / 2; // setTime@out(f, 5)\nconst p = /'/; run();",
        ),
        (SH, "# sl@eep 5\ncat >\"$work/sleep\" <<'E'\nE\nwait"),
        (SH, "for f in \"$@\"; do :; done"),
        (SWIFT, "func f(timeout: Duration) { /* Task.sl@eep(1) */ }"),
        (
            PY,
            "def f(timeout=5):\n    \"\"\"time.sl@eep(5)\"\"\"\n".trim_end_matches('\n'),
        ),
        (
            PY,
            "assert \"sl@eep 20\" in said\nthread.join()\nproc.wait()\n",
        ),
        // A person's program may wait; its tests may not.
        ("crates/a/src/a.rs", "fn f() { std::thread::sl@eep(D); }"),
        ("scripts/a.sh", "sl@eep 5"),
        // How long it takes is what a benchmark is for.
        ("scripts/perf-bench.py", "time.sl@eep(1)"),
    ] {
        let expected: Vec<&str> = if text.contains("\"\"\"") {
            // Code in a string is taken for a program the test runs, a docstring too.
            vec![ARGUMENT]
        } else {
            Vec::new()
        };
        assert_eq!(found(path, text), expected, "{text}");
    }
}

#[test]
fn test_code_is_found_wherever_it_is() {
    let nap = "fn t() { std::thread::sl@eep(D); }";
    let ours = |files: &[(&str, String)]| {
        let files: Vec<_> = files
            .iter()
            .map(|(p, t)| (p.to_string(), t.replace('@', "")))
            .collect();
        waits(&files, "")
            .iter()
            .map(|w| w.path.clone())
            .collect::<Vec<_>>()
    };
    let src = "crates/a/src/a.rs";
    for text in [
        format!("#[cfg(test)]\nmod tests {{ {nap} }}"),
        format!("#[cfg(all(test, unix))]\nmod tests {{ {nap} }}"),
        format!("#[cfg(feature = \"testing\")]\npub mod fake {{ {nap} }}"),
        format!("#[test]\n#[ignore]\n{nap}"),
        format!("#![cfg(test)]\n{nap}"),
    ] {
        assert_eq!(ours(&[(src, text.clone())]), [src], "{text}");
    }
    // The code after a test item is a person's again.
    for text in [
        format!("#[cfg(test)]\nuse a::b;\n{nap}"),
        format!("#[cfg(test)]\nmod tests {{}}\n{nap}"),
        format!("#[cfg(not(test))]\n{nap}"),
    ] {
        assert_eq!(ours(&[(src, text.clone())]), Vec::<String>::new(), "{text}");
    }
    // A module a test declares is test code, and so is one that one declares.
    let declared = [
        (src, "#[cfg(test)]\nmod tests;\nmod plain;".to_string()),
        (
            "crates/a/src/a/tests.rs",
            "#[path = \"more.rs\"]\nmod m;".to_string(),
        ),
        ("crates/a/src/a/more.rs", nap.to_string()),
        ("crates/a/src/a/plain.rs", nap.to_string()),
    ];
    assert_eq!(ours(&declared), ["crates/a/src/a/more.rs"]);
    // Helpers and fixtures, by their folder; a script with no extension, by its first line.
    for (path, text) in [
        ("crates/a/tests/fixtures/stub.sh", "sl@eep 5"),
        ("tools/fixtures/stub.sh", "sl@eep 5"),
        ("crates/a/tests/fixtures/stub", "#!/bin/sh\nsl@eep 5"),
        (
            "plugins/a/Tests/ATests/Fakes.swift",
            "func f() { usl@eep(5) }",
        ),
        ("scripts/push-wake.py", "time.sl@eep(5)"),
    ] {
        assert_eq!(ours(&[(path, text.to_string())]), [path], "{path}");
    }
}

#[test]
fn a_test_in_a_language_no_detector_reads_is_refused() {
    let files = |path: &str| vec![(path.to_string(), String::new())];
    for path in ["scripts/a.test.rb", "crates/a/tests/helper.go"] {
        assert_eq!(unread(&files(path)).len(), 1, "{path}");
    }
    for path in [
        RS,
        JS,
        SH,
        SWIFT,
        PY,
        PS,
        "crates/a/tests/fixtures/a.json",
        "src/a.go",
    ] {
        assert_eq!(unread(&files(path)), Vec::<String>::new(), "{path}");
    }
}

/// An entry of `n` waits in `t` of the Rust plant's file.
fn entry(part: &str, n: i64, more: &str) -> String {
    format!(
        "[[{part}]]\nfile = \"{RS}\"\ncount = {n}\nevent = \"e\"\nreason = \"r\"\nin = {{ t = {n} }}\n{more}\n"
    )
}

#[test]
fn a_new_wait_and_a_fixed_one_still_listed_are_both_red() {
    let of = |n: usize| {
        let nap = "std::thread::sl@eep(D); ".repeat(n);
        waits(&file(RS, &format!("fn t() {{ {nap}}}")), "")
    };
    let one = list(&entry("fix", 1, "")).unwrap();
    assert_eq!(differences(&of(1), &one), Vec::<String>::new());
    let more = differences(&of(2), &one).join("\n");
    assert!(
        more.contains("a new wait") && more.contains("2 found, 1 listed"),
        "{more}"
    );
    let fewer = differences(&of(0), &one).join("\n");
    assert!(fewer.contains("a fixed wait still listed"), "{fewer}");
    // One taken out of a function pays for none put in another.
    let moved = waits(&file(RS, "fn u() { std::thread::sl@eep(D); }"), "");
    assert_eq!(differences(&moved, &one).len(), 2);
    for told in [
        "FixedClock",
        "start_paused",
        "mock.timers",
        "waits for the event itself",
    ] {
        assert!(
            WHAT_TO_DO.contains(told),
            "the message does not name {told}"
        );
    }
}

#[test]
fn an_entry_says_its_count_its_reason_and_the_missing_event() {
    let system = "because = \"system\"";
    let wired = "because = \"clock\"\nclock = \"tokio\"";
    let good = list(&format!(
        "{}{}",
        entry("stays", 2, system),
        entry("fix", 1, "")
    ))
    .unwrap();
    assert_eq!((good.stays, good.fix), (2, 1));
    assert!(list(&entry("stays", 1, wired)).is_ok());
    for bad in [
        entry("fix", 1, "").replace("reason = \"r\"", ""),
        entry("fix", 1, "").replace("event = \"e\"", "event = \" \""),
        entry("fix", 1, "").replace("count = 1", "count = 2"),
        entry("fix", 1, "").replace("count = 1", ""),
        entry("fix", 0, ""),
        entry("fix", 1, "").replace("{ t = 1 }", "{}"),
        entry("fix", 1, system),
        entry("stays", 1, ""),
        entry("stays", 1, "because = \"slow\""),
        entry("stays", 1, "because = \"clock\""),
        entry("stays", 2, wired),
        format!("{0}{0}", entry("stays", 1, wired)),
        entry("later", 1, ""),
    ] {
        assert!(list(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_list_that_grew_is_refused() {
    let system = "because = \"system\"";
    let of = |text: String| list(&text).unwrap();
    let two = of(entry("fix", 2, ""));
    for fine in [
        entry("fix", 1, ""),
        entry("stays", 2, system),
        entry("fix", 2, "").replace("it/a.rs", "it/b.rs"),
        String::new(),
    ] {
        assert_eq!(
            grown(&two, &of(fine.clone())),
            Vec::<String>::new(),
            "{fine}"
        );
    }
    for more in [
        entry("fix", 3, ""),
        format!("{}{}", entry("fix", 2, ""), entry("stays", 1, system)),
        entry("fix", 1, "").replace("{ t = 1 }", "{ u = 1 }"),
    ] {
        assert_eq!(grown(&two, &of(more.clone())).len(), 1, "{more}");
    }
}
