//! What a closed floor says and does at the doors that need no connected tool, so these run on
//! every platform: a caller brain cannot place is below every floor. The vault is a law firm's,
//! `retainers/` floored at `commercial`, beside a florist's open `suppliers/`.

use std::fs;
use std::path::Path;
use std::process::Output;

use brain_platform::fs::Lock;
use serde_json::{Value, json};

use super::Home;
use super::brief::Claude;
use super::hook::{plugin_on, step, stop};
use super::mcp::Mcp;
use super::slips::{slips_in, slips_room, tick, two_asks};

/// `brain args` as the person at a terminal, who types `typed`.
fn person(h: &Home, args: &[&str], typed: &str) -> Output {
    h.brain()
        .env("BRAIN_TEST_TERMINAL", "1")
        .args(args)
        .write_stdin(typed.to_string())
        .output()
        .unwrap()
}

/// `brain args` with no terminal and no caller: a tool's shell.
fn piped(h: &Home, args: &[&str]) -> Output {
    h.brain().args(args).output().unwrap()
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// `brain floor <args>` as the person, who types `yes` and `label`.
fn floored(h: &Home, args: &[&str], label: &str) -> Output {
    let args: Vec<&str> = ["floor"].iter().chain(args).copied().collect();
    person(h, &args, &format!("yes {label}\n"))
}

/// `brain floor set <folder> --min-tier commercial` by the person.
fn set(h: &Home, folder: &str) {
    let out = floored(h, &["set", folder, "--min-tier", "commercial"], folder);
    assert!(out.status.success(), "{}", said(&out));
}

fn configure(h: &Home, tables: &str) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n{tables}\n")).unwrap();
}

/// The firm: `retainers/` floored by the person, `suppliers/` open, both indexed.
fn firm() -> Home {
    let h = Home::with_floors();
    h.init();
    h.put(
        "retainers/fees.md",
        "---\nowner: riley\n---\nPaid monthly.\n",
    );
    h.put("suppliers/roses.md", "---\nowner: riley\n---\nMondays.\n");
    h.run(&["index"]);
    set(&h, "retainers");
    h.run(&["index"]);
    h
}

fn folder(h: &Home, rel: &str) {
    fs::create_dir_all(h.vault.path().join(rel)).unwrap();
}

/// What `share <typed>` answers a caller below every floor, in a shell and over MCP.
fn shared(h: &Home, m: &mut Mcp, typed: &str) -> (String, String, bool) {
    let shell = said(&piped(h, &["share", typed]));
    let (tool, err) = m.text("share", json!({"folder": typed}));
    (shell, tool, err)
}

/// A server with no caller, its first call spent: that one carries the brief.
fn unplaced(h: &Home) -> Mcp {
    let mut m = Mcp::through(h, "other", &[], &[]);
    m.text("room_list", json!({}));
    m
}

/// The asks of `under` whose answer differs from that of the same ask of `absent`, a name the
/// vault does not hold, once the names are made alike.
fn told_apart(h: &Home, m: &mut Mcp, under: &str, absent: &str, rests: &[&str]) -> Vec<String> {
    let mut apart = Vec::new();
    for rest in rests {
        let (mine, theirs) = (format!("{under}{rest}"), format!("{absent}{rest}"));
        let a = shared(h, m, &mine);
        let b = shared(h, m, &theirs);
        // A reply quotes what was typed as Rust does, which on Windows doubles each backslash.
        let alike = |s: &str| {
            [under, absent].iter().fold(s.to_string(), |s, name| {
                let quoted = format!("{name:?}");
                s.replace(&quoted[1..quoted.len() - 1], "X")
                    .replace(*name, "X")
            })
        };
        if (alike(&a.0), alike(&a.1), a.2) != (alike(&b.0), alike(&b.1), b.2) {
            apart.push(format!("{mine}: {a:?}\n{theirs}: {b:?}"));
        }
    }
    apart
}

#[test]
fn share_of_a_file_or_private_folder_under_a_floor_answers_as_a_missing_path() {
    let h = firm();
    for rel in ["retainers/inbox", "retainers/private", "retainers/saved/in"] {
        folder(&h, rel);
    }
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE vaults SET save_folder = 'retainers/saved'", [])
        .unwrap();
    #[allow(unused_mut)]
    let mut rests = vec![
        "",
        "/fees.md",
        "/inbox",
        "/private",
        "/saved",
        "/saved/in",
        "/nothing",
        "/nothing/deeper",
        "/.",
        "/..",
        "/../suppliers",
    ];
    // Making a link needs a privilege on Windows.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            h.vault.path().join("suppliers"),
            h.vault.path().join("retainers/link"),
        )
        .unwrap();
        rests.extend(["/link", "/link/roses.md"]);
    }
    let mut m = unplaced(&h);
    let apart = told_apart(&h, &mut m, "retainers", "clients", &rests);
    assert!(apart.is_empty(), "{}", apart.join("\n\n"));
    // Given whole, the path says no more.
    let whole = |rel: &str| h.vault.path().join(rel).to_str().unwrap().to_string();
    let apart = told_apart(
        &h,
        &mut m,
        &whole("retainers"),
        &whole("clients"),
        &["", "/fees.md", "/inbox"],
    );
    assert!(apart.is_empty(), "{}", apart.join("\n\n"));
}

/// A floored folder whose place a file or a link has taken keeps its floor, by its record.
#[test]
fn share_of_a_floored_name_that_is_no_folder_answers_as_a_missing_path() {
    let h = firm();
    folder(&h, "suppliers/prices");
    set(&h, "suppliers/prices");
    fs::remove_dir_all(h.vault.path().join("suppliers/prices")).unwrap();
    h.put("suppliers/prices", "not a folder\n");
    let mut m = unplaced(&h);
    let apart = told_apart(&h, &mut m, "suppliers/prices", "suppliers/costs", &[""]);
    assert!(apart.is_empty(), "{}", apart.join("\n\n"));
    // A spelling only the disk folds is judged before the file or the link there is told of.
    folder(&h, "suppliers/straße");
    set(&h, "suppliers/straße");
    fs::remove_dir_all(h.vault.path().join("suppliers/straße")).unwrap();
    h.put("suppliers/straße", "not a folder\n");
    #[allow(unused_mut)]
    let mut names = vec![("suppliers/STRASSE", "suppliers/GASSE")];
    // Making a link needs a privilege on Windows.
    #[cfg(unix)]
    {
        folder(&h, "suppliers/maß");
        set(&h, "suppliers/maß");
        fs::remove_dir_all(h.vault.path().join("suppliers/maß")).unwrap();
        std::os::unix::fs::symlink(
            h.vault.path().join("suppliers"),
            h.vault.path().join("suppliers/maß"),
        )
        .unwrap();
        names.push(("suppliers/MASS", "suppliers/GALT"));
    }
    for (folded, absent) in names {
        let apart = told_apart(&h, &mut m, folded, absent, &[""]);
        assert!(apart.is_empty(), "{}", apart.join("\n\n"));
    }
}

/// A disk that folds more than brain's comparison does, as APFS folds `ß` to `ss`, answers for a
/// spelling the floor does not match until it is read back as the disk has it.
#[test]
fn share_of_a_spelling_the_disk_folds_under_a_floor_answers_as_a_missing_path() {
    let h = firm();
    folder(&h, "suppliers/straße/rates");
    set(&h, "suppliers/straße");
    let mut m = unplaced(&h);
    let apart = told_apart(
        &h,
        &mut m,
        "suppliers/STRASSE",
        "suppliers/GASSE",
        &["", "/rates", "/nothing"],
    );
    assert!(apart.is_empty(), "{}", apart.join("\n\n"));
}

/// With the whole vault under a floor, everything in it is a name that is not there.
#[test]
fn share_of_a_floored_vault_answers_a_caller_below_as_a_missing_path() {
    let h = firm();
    set_whole(&h);
    let mut m = unplaced(&h);
    let missing = shared(&h, &mut m, "clients").0.replace("clients", ".");
    assert_eq!(shared(&h, &mut m, ".").0, missing);
}

fn set_whole(h: &Home) {
    let out = floored(h, &["set", ".", "--min-tier", "commercial"], ".");
    assert!(out.status.success(), "{}", said(&out));
}

/// What `brain status --json` says of floors, to the person or to a tool's shell.
fn floors_said(h: &Home, to_person: bool) -> String {
    let args = ["status", "--json"];
    let out = match to_person {
        true => person(h, &args, ""),
        false => piped(h, &args),
    };
    assert!(out.status.success(), "{}", said(&out));
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    status["floors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| format!("{}\n", line.as_str().unwrap()))
        .collect()
}

fn floor_file(folder: &Path, text: &str) {
    fs::write(folder.join(".brain-floor.toml"), text).unwrap();
}

/// The firm with the memory folders `folders` shown at each session start.
fn indexing(folders: &[&Path]) -> Home {
    let h = firm();
    configure(&h, &format!("[session]\nindexes = {}", json!(folders)));
    h
}

#[test]
fn status_names_a_memory_floor_that_is_not_the_one_accepted() {
    let claude = Claude::new();
    // Named with a space, so the command for it is quoted on every platform.
    let synced = claude.memory("-synced desk", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&synced]);
    let path = synced.to_str().unwrap();
    assert_eq!(floors_said(&h, true), "");
    let file = "id = \"f1\"\nmin_tier = \"consumer\"\n";
    floor_file(&synced, file);
    let told = |what: &str, command: &str| {
        let line = floors_said(&h, true);
        assert!(line.contains(path) && line.contains(what), "{line}");
        assert!(line.contains(command), "{line}");
        let other = floors_said(&h, false);
        assert!(other.contains("not as you accepted them: 1;"), "{other}");
        assert!(!other.contains("-synced"), "{other}");
    };
    // cmd.exe reads only double quotes.
    let typed = match cfg!(windows) {
        true => format!("\"{path}\""),
        false => format!("'{path}'"),
    };
    told(
        "is not one you accepted",
        &format!("`brain floor accept {typed}`"),
    );
    let out = floored(&h, &["accept", path], path);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(floors_said(&h, true), "");
    floor_file(&synced, &file.replace("consumer", "commercial"));
    told("differs from the one you accepted", "`brain floor accept ");
    floor_file(&synced, "min_tier = \"consumer\"\n");
    told("differs from the one you accepted", "`brain floor set ");
    floor_file(&synced, "min_tier = [\n");
    told("cannot be read", "brain floor set ");
    fs::remove_file(synced.join(".brain-floor.toml")).unwrap();
    told("its file is gone", "`brain floor set ");
    // A folder that is not there shows a model nothing, so nothing of it is closed unsaid.
    fs::remove_dir_all(&synced).unwrap();
    assert_eq!(floors_said(&h, true), "");
}

/// `accept` refuses a file with no id of its own, and one holding the id another folder's floor
/// is recorded under, so `set` is offered for both.
#[test]
fn status_offers_set_for_a_memory_floor_that_accept_would_refuse() {
    let claude = Claude::new();
    let first = claude.memory("-first", "- [wombat](wombat.md): the merger\n");
    let second = claude.memory("-second", "- [numbat](numbat.md): the sale\n");
    let h = indexing(&[&first, &second]);
    set(&h, first.to_str().unwrap());
    let file = fs::read_to_string(first.join(".brain-floor.toml")).unwrap();
    for text in [
        file.replace("commercial", "consumer"),
        "min_tier = \"consumer\"\n".into(),
    ] {
        floor_file(&second, &text);
        let line = floors_said(&h, true);
        assert!(line.contains("is not one you accepted"), "{line}");
        assert!(line.contains("`brain floor set "), "{line}");
        assert!(!line.contains("brain floor accept"), "{line}");
    }
}

/// A memory index inside the vault is judged by the vault's floors, and said once by them.
#[test]
fn status_names_a_memory_index_inside_the_vault_once() {
    let h = firm();
    folder(&h, "suppliers/memory");
    configure(
        &h,
        &format!(
            "[session]\nindexes = {}",
            json!([h.vault.path().join("suppliers/memory")])
        ),
    );
    floor_file(
        &h.vault.path().join("suppliers/memory"),
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    h.run(&["index"]);
    let line = floors_said(&h, true);
    assert_eq!(line.lines().count(), 1, "{line}");
    assert!(line.contains("suppliers/memory"), "{line}");
}

#[test]
fn a_floor_file_over_the_size_brain_reads_is_not_accepted() {
    let claude = Claude::new();
    let secret = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&secret]);
    let large = format!(
        "id = \"f1\"\nmin_tier = \"consumer\"\n# {}\n",
        "x".repeat(70_000)
    );
    for (folder, typed) in [
        (secret.clone(), secret.to_str().unwrap()),
        (h.vault.path().join("suppliers"), "suppliers"),
    ] {
        floor_file(&folder, &large);
        let out = floored(&h, &["accept", typed], typed);
        assert!(!out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("cannot read"), "{}", said(&out));
        assert!(!said(&out).contains("Type `yes"), "{}", said(&out));
    }
}

/// A note the dash guard has something to say of, written by Antigravity.
fn written(h: &Home, rel: &str) {
    let text = "---\nowner: riley\n---\nSent \u{2014} monthly.\n";
    h.put(rel, text);
    let payload = json!({
        "conversationId": "conv-a",
        "hookEventName": "PostToolUse",
        "error": "",
        "toolCall": {"name": "write_file", "args": {
            "Path": h.vault.path().join(rel), "Content": text, "Append": false,
        }},
    });
    assert_eq!(antigravity(h, "post-write", &payload.to_string()), "{}\n");
}

fn antigravity(h: &Home, point: &str, payload: &str) -> String {
    let out = h
        .brain()
        .args(["hook", "--door", "antigravity", point])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// While brain cannot say what is floored it quotes nothing, and drops nothing either: what was
/// staged before and during that is said once it can.
#[test]
fn a_finding_staged_before_an_update_is_said_after_it() {
    let h = firm();
    configure(&h, "[guards]\ndashes = true");
    plugin_on(&h);
    let made = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_MADE);
    let aside = made.with_extension("aside");
    written(&h, "suppliers/memo.md");
    // As a restored or synced vault is, before a pass has read its floors into this record.
    fs::rename(&made, &aside).unwrap();
    written(&h, "suppliers/later.md");
    let during = antigravity(&h, "prompt", &step("conv-a", 1));
    assert!(
        !during.contains("memo") && !during.contains("later"),
        "{during}"
    );
    fs::rename(&aside, &made).unwrap();
    let after = antigravity(&h, "prompt", &step("conv-a", 1));
    assert!(after.contains("suppliers/memo.md"), "{after}");
    assert!(after.contains("suppliers/later.md"), "{after}");
}

/// A turn can end with brain still unable to say what is floored: what it held back then is not
/// let go unsaid.
#[test]
fn a_finding_outlives_a_turn_that_ends_during_an_update() {
    let h = firm();
    configure(&h, "[guards]\ndashes = true");
    plugin_on(&h);
    let made = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_MADE);
    let aside = made.with_extension("aside");
    written(&h, "suppliers/memo.md");
    fs::rename(&made, &aside).unwrap();
    assert_eq!(antigravity(&h, "prompt", &step("conv-a", 1)), "{}\n");
    assert_eq!(antigravity(&h, "stop", &stop("conv-a", json!({}))), "{}\n");
    fs::rename(&aside, &made).unwrap();
    let after = antigravity(&h, "prompt", &step("conv-a", 1));
    assert!(after.contains("suppliers/memo.md"), "{after}");
}

#[test]
fn an_index_pass_tells_only_the_person_what_it_counted() {
    let h = firm();
    h.put("retainers/later.md", "A new retainer.\n");
    let out = piped(&h, &["index"]);
    assert!(out.status.success(), "{}", said(&out));
    // With no runtime the embedding is skipped, so this claims only that the pass ran.
    assert_eq!(String::from_utf8_lossy(&out.stdout), "the index pass ran\n");
    h.put("retainers/again.md", "Another retainer.\n");
    let out = person(&h, &["index"], "");
    assert!(said(&out).contains("1 added"), "{}", said(&out));
}

/// Who each row of the activity store says asked it, as `table: tier`.
fn askers(h: &Home) -> Vec<String> {
    let db = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = db
        .prepare(
            "SELECT 'gap ' || query || ': ' || by_tier FROM gaps
             UNION ALL SELECT 'miss ' || query || ': ' || by_tier FROM misses
             UNION ALL SELECT 'slip ' || source || ': ' || by_tier FROM slips",
        )
        .unwrap();
    let mut rows: Vec<String> = st
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.sort();
    rows
}

#[test]
fn every_row_a_door_keeps_says_who_asked_it() {
    let h = firm();
    let mut m = unplaced(&h);
    assert!(piped(&h, &["search", "alpacawidget"]).status.success());
    assert!(person(&h, &["search", "llamawidget"], "").status.success());
    let (found, err) = m.text("search_my_brain", json!({"query": "zebrafinch"}));
    assert!(!err, "{found}");
    let miss = |query: &str| {
        [
            "misses",
            "report",
            "--kind",
            "missing",
            "--query",
            query,
            "--expected",
            "x",
            "--truth",
            "y",
            "--source",
            "none.md",
        ]
        .map(String::from)
    };
    let shell = miss("shellmiss");
    assert!(
        piped(&h, &shell.each_ref().map(String::as_str))
            .status
            .success()
    );
    let (said_miss, err) = m.text(
        "report_miss",
        json!({"kind": "missing", "query": "toolmiss", "expected": "x", "truth": "y",
               "source": "none.md"}),
    );
    assert!(!err, "{said_miss}");
    h.run(&[
        "room",
        "post",
        "--room",
        "lane-bo",
        "--as",
        "bo",
        "For ana, from bo: the export is in.",
    ]);
    let post = fs::read_dir(h.vault.path().join("rooms/lane-bo"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with(".md"))
        .unwrap();
    let post = format!("rooms/lane-bo/{post}");
    let slip = [
        "unread-asks",
        "report",
        "--room",
        "lane-bo",
        "--post",
        &post,
        "--owes",
    ];
    let out = piped(&h, &[&slip[..], &["ana"]].concat());
    assert!(out.status.success(), "{}", said(&out));
    let (kept, err) = m.text(
        "report_slip",
        json!({"room": "lane-bo", "post": post, "owes": "cy"}),
    );
    assert!(!err, "{kept}");
    assert_eq!(
        askers(&h),
        [
            "gap alpacawidget: unknown",
            "gap llamawidget: owner",
            "gap zebrafinch: unknown",
            "miss shellmiss: unknown",
            "miss toolmiss: unknown",
            "slip cli: unknown",
            "slip other: unknown",
        ]
    );
}

/// The recheck searches each gap as the one that asked, so a gap a caller below a floor logged is
/// not answered from what is under it.
#[test]
fn a_gap_is_rechecked_as_the_one_who_asked_it() {
    let h = firm();
    assert!(piped(&h, &["search", "alpacawidget"]).status.success());
    assert!(person(&h, &["search", "llamawidget"], "").status.success());
    h.put(
        "retainers/new.md",
        "The alpacawidget and the llamawidget are in the retainer.\n",
    );
    h.run(&["index"]);
    let gaps = person(&h, &["gaps", "--json"], "");
    let gaps: Value = serde_json::from_slice(&gaps.stdout).unwrap();
    assert_eq!(gaps["open"][0]["query"], "alpacawidget", "{gaps}");
    assert_eq!(gaps["open"].as_array().unwrap().len(), 1, "{gaps}");
    assert_eq!(gaps["filled_last_30_days"], 1, "{gaps}");
}

/// Asks one question as the person and as a caller below a floor, the person first where
/// `person_first`, and answers it from under the floor: who has a gap, and whether it is filled.
fn asked_by_both(person_first: bool) -> Vec<(String, bool)> {
    let h = firm();
    let args = ["search", "alpacawidget"];
    if person_first {
        owner(&h, &args);
        shell(&h, &args);
    } else {
        shell(&h, &args);
        owner(&h, &args);
    }
    h.put("retainers/new.md", "The alpacawidget is in the retainer.\n");
    h.run(&["index"]);
    let db = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = db
        .prepare("SELECT by_tier, filled_at IS NOT NULL FROM gaps ORDER BY by_tier")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_question_a_caller_below_asked_first_is_still_filled_for_the_person() {
    let each = [("owner".to_string(), true), ("unknown".to_string(), false)];
    assert_eq!(asked_by_both(false), each);
}

#[test]
fn a_question_the_person_asked_first_is_not_filled_for_a_caller_below() {
    let each = [("owner".to_string(), true), ("unknown".to_string(), false)];
    assert_eq!(asked_by_both(true), each);
}

/// A caller below that asks what the person has open already sees its own count rise as for any
/// other question, so the count says nothing of what the person asked.
#[test]
fn the_count_of_gaps_does_not_tell_a_caller_below_what_the_person_asked() {
    let h = firm();
    owner(&h, &["search", "llamawidget"]);
    let open = || {
        let gaps: Value = serde_json::from_str(&shell(&h, &["gaps", "--json"])).unwrap();
        gaps["open"].as_u64().unwrap()
    };
    assert_eq!(open(), 0);
    shell(&h, &["search", "zebrafinch"]);
    assert_eq!(open(), 1);
    shell(&h, &["search", "llamawidget"]);
    assert_eq!(open(), 2);
}

/// A gap from before askers were recorded was the person's to ask: it is looked for as theirs.
#[test]
fn a_gap_with_no_asker_is_rechecked_as_the_person() {
    let h = firm();
    assert!(piped(&h, &["search", "alpacawidget"]).status.success());
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "UPDATE gaps SET by_tier = NULL, by_provider = NULL, by_person = NULL",
            [],
        )
        .unwrap();
    h.put("retainers/new.md", "The alpacawidget is in the retainer.\n");
    h.run(&["index"]);
    let gaps = person(&h, &["gaps", "--json"], "");
    let gaps: Value = serde_json::from_slice(&gaps.stdout).unwrap();
    assert_eq!(gaps["filled_last_30_days"], 1, "{gaps}");
}

/// What `brain <args>` prints with no terminal, where it must succeed.
fn shell(h: &Home, args: &[&str]) -> String {
    let out = piped(h, args);
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8(out.stdout).unwrap()
}

/// What `brain <args>` prints for the person at a terminal, where it must succeed.
fn owner(h: &Home, args: &[&str]) -> String {
    let out = person(h, args, "");
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8(out.stdout).unwrap()
}

/// A question, a miss and calls name folders and clients: a caller below the person reads how many
/// and not one word of them.
#[test]
fn a_caller_below_reads_counts_of_gaps_misses_and_calls_and_no_word_of_them() {
    let h = firm();
    let mut m = unplaced(&h);
    owner(&h, &["search", "llamawidget"]);
    m.text("search_my_brain", json!({"query": "zebrafinch"}));
    let (reply, err) = m.text(
        "report_miss",
        json!({"kind": "missing", "query": "quokkaclientquery", "expected": "the fee",
               "truth": "monthly", "source": "retainers/fees.md"}),
    );
    assert!(!err, "{reply}");
    assert_eq!(
        shell(&h, &["gaps"]),
        "1 open; 0 filled in the last 30 days\n"
    );
    let gaps: Value = serde_json::from_str(&shell(&h, &["gaps", "--json"])).unwrap();
    assert_eq!(gaps, json!({"open": 1, "filled_last_30_days": 0}));
    assert_eq!(shell(&h, &["misses"]), "1 miss reported\n");
    let misses: Value = serde_json::from_str(&shell(&h, &["misses", "--json"])).unwrap();
    assert_eq!(misses, json!({"misses": 1}));
    assert_eq!(
        shell(&h, &["misses", "cases"]),
        "1 miss reported; the cases hold what was asked, which is for the person at a terminal\n"
    );
    // One the person reports is counted to no caller below them.
    owner(
        &h,
        &[
            "misses",
            "report",
            "--query",
            "wombatquery",
            "--kind",
            "missing",
            "--expected",
            "the fee",
            "--truth",
            "monthly",
            "--source",
            "retainers/fees.md",
        ],
    );
    assert_eq!(shell(&h, &["misses"]), "1 miss reported\n");
    assert!(shell(&h, &["misses", "cases"]).starts_with("1 miss reported;"));
    assert_eq!(
        shell(&h, &["calls"]),
        "report_miss: 1\nroom_list: 1\nsearch_my_brain: 1\n"
    );
    let calls: Value = serde_json::from_str(&shell(&h, &["calls", "--json"])).unwrap();
    assert_eq!(
        calls,
        json!({"calls": {"report_miss": 1, "room_list": 1, "search_my_brain": 1}})
    );
    // The person reads the words.
    let gaps = owner(&h, &["gaps"]);
    assert!(
        gaps.contains("zebrafinch") && gaps.contains("llamawidget"),
        "{gaps}"
    );
    let misses = owner(&h, &["misses"]);
    assert!(misses.contains("quokkaclientquery"), "{misses}");
    let calls = owner(&h, &["calls"]);
    assert!(calls.contains("zebrafinch"), "{calls}");
    // Who made a call is how it is filtered, and no part of what is listed.
    let calls: Value = serde_json::from_str(&owner(&h, &["calls", "--json"])).unwrap();
    assert_eq!(calls[0].get("by"), None, "{calls}");
    assert_eq!(calls[0]["tool"], "report_miss", "{calls}");
}

/// A call from before askers were kept was the person's to read.
#[test]
fn a_call_with_no_asker_is_the_persons_alone() {
    let mut h = firm();
    h.floors = false;
    let mut before = unplaced(&h);
    before.text("search_my_brain", json!({"query": "zebrafinch"}));
    drop(before);
    h.floors = true;
    assert_eq!(shell(&h, &["calls"]), "no calls recorded\n");
    assert!(owner(&h, &["calls"]).contains("zebrafinch"));
}

/// `status` names no shared folder, window failure, count or guarded name a caller below may not
/// read.
#[test]
fn status_names_nothing_under_a_floor_to_a_caller_below_it() {
    let h = firm();
    let config = h.home.path().join("config");
    configure(&h, "[guards]\nrequire_in = [\"../retainers-gone\"]");
    fs::write(
        config.join("rooms-guard.toml"),
        "guarded = [\"retainers-room\"]\nnames_lists = ['retainers-names.txt']\n",
    )
    .unwrap();
    // Shared and then floored: the grant stands in the record.
    h.share(Some("retainers"));
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: retainers is gone")
        .unwrap();
    fs::write(h.home.path().join("data/import-ledger.json"), "not json").unwrap();
    for args in [&["status"][..], &["status", "--json"]] {
        let below = shell(&h, args);
        assert!(!below.contains("retainers"), "{args:?}: {below}");
        assert!(!below.contains("ledger"), "{args:?}: {below}");
        let all = owner(&h, args);
        assert!(all.contains("retainers"), "{args:?}: {all}");
    }
    let below = shell(&h, &["status"]);
    assert!(
        below.contains("the last window did not work; `brain status` at your terminal says why"),
        "{below}"
    );
    let below: Value = serde_json::from_str(&shell(&h, &["status", "--json"])).unwrap();
    assert_eq!(below["behind_source"], Value::Null, "{below}");
    assert_eq!(below["memories_archived"], Value::Null, "{below}");
    assert_eq!(below["shared_folder"], Value::Null, "{below}");
    let all = owner(&h, &["status"]);
    assert!(all.contains("shared folder: retainers"), "{all}");
    assert!(
        all.contains("retainers is gone") && all.contains("ledger"),
        "{all}"
    );
    // `share` says the same of the last window before it asks anything.
    let below = said(&piped(&h, &["share", "suppliers"]));
    assert!(
        below.contains("did not work;") && !below.contains("retainers"),
        "{below}"
    );
}

/// What `share` answers over MCP starts with the last window's failure, which may name a folder.
#[test]
fn the_share_tool_says_no_name_from_the_last_window_to_a_caller_below() {
    let h = firm();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: retainers is gone")
        .unwrap();
    let _daemon = brain_platform::fs::Lock::acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::DAEMON_LOCK),
    )
    .unwrap();
    // A stand-in for the window, which nothing here opens, so `share` answers on every platform.
    let mut m = Mcp::through(&h, "other", &[("BRAIN_TEST_DIALOG", "none")], &[]);
    m.text("room_list", json!({}));
    let (reply, err) = m.text("share", json!({"folder": "suppliers"}));
    assert!(!err, "{reply}");
    assert!(
        reply.contains("did not work;") && !reply.contains("retainers"),
        "{reply}"
    );
}

/// `show` of a path under a floor answers as `show` of one that holds nothing, however the path
/// is spelled.
#[test]
fn show_of_a_path_under_a_floor_answers_as_a_missing_one() {
    let h = firm();
    h.put("suppliers/straße/rates.md", "quokkarate\n");
    h.run(&["index"]);
    set(&h, "suppliers/straße");
    let asked = |path: &str| {
        let out = piped(&h, &["show", path]);
        assert!(!out.status.success(), "{path}");
        said(&out).replace(path, "PATH")
    };
    // Each beside a path that holds nothing and shares its words, since a miss lists the notes the
    // caller reads that share most words of what it named.
    for (path, missing) in [
        ("retainers/fees.md", "retainers/none.md"),
        ("retainers", "retainerz"),
        // A disk that folds more than brain's comparison does, as APFS folds `ß` to `ss`.
        ("suppliers/STRASSE/rates.md", "suppliers/STRASSX/rates.md"),
        (
            "suppliers/../retainers/fees.md",
            "suppliers/../retainers/none.md",
        ),
    ] {
        let said = asked(path);
        assert_eq!(said, asked(missing), "{path}");
        assert!(
            !said.contains("fees.md") && !said.contains("rates.md"),
            "{said}"
        );
    }
    assert_eq!(
        shell(&h, &["show", "suppliers/roses.md"]).lines().last(),
        Some("Mondays.")
    );
    assert!(owner(&h, &["show", "retainers/fees.md"]).contains("Paid monthly."));
    assert!(owner(&h, &["show", "suppliers/straße/rates.md"]).contains("quokkarate"));
}

#[test]
fn the_inbox_shows_and_moves_nothing_under_a_floor_for_a_caller_below_it() {
    let h = firm();
    h.put("0-inbox/clients/draft.md", "quokkadraft\n");
    h.put("0-inbox/idea.md", "peonyidea\n");
    h.put("0-inbox/other.md", "peonyother\n");
    h.run(&["index"]);
    set(&h, "0-inbox/clients");
    let listed = shell(&h, &["inbox"]);
    assert!(
        listed.contains("idea.md") && !listed.contains("draft.md"),
        "{listed}"
    );
    assert!(owner(&h, &["inbox"]).contains("draft.md"));
    let asked = |verb: &str, target: &str| {
        let mut args = vec!["inbox", verb, target];
        if verb == "keep" {
            args.extend(["--to", "fleeting"]);
        }
        let out = piped(&h, &args);
        assert!(!out.status.success(), "{args:?}");
        said(&out).replace(target, "TARGET")
    };
    for verb in ["keep", "skip"] {
        assert_eq!(
            asked(verb, "0-inbox/clients/draft.md"),
            asked(verb, "0-inbox/none.md")
        );
    }
    // Nor is an open note moved into a floored folder, whatever is there by that name.
    h.put("1-fleeting/kept.md", "a retainer\n");
    set(&h, "1-fleeting");
    let fresh = asked("keep", "0-inbox/idea.md");
    h.put("1-fleeting/idea.md", "the same name\n");
    assert_eq!(asked("keep", "0-inbox/idea.md"), fresh);
    assert!(h.vault.path().join("0-inbox/idea.md").is_file());
    h.put("_archive/kept.md", "a retainer\n");
    set(&h, "_archive");
    asked("skip", "0-inbox/idea.md");
    assert!(h.vault.path().join("0-inbox/idea.md").is_file());
    // The person moves it, and a caller moves what lands in the open.
    assert!(owner(&h, &["inbox", "skip", "0-inbox/idea.md"]).contains("archived"));
    let moved = shell(
        &h,
        &["inbox", "keep", "0-inbox/other.md", "--to", "permanent"],
    );
    assert_eq!(moved, "kept: 3-permanent/other.md\n");
}

#[test]
fn the_tutorial_counts_and_names_nothing_under_a_floor_for_a_caller_below_it() {
    let h = firm();
    h.put("0-inbox/clients/draft.md", "quokkadraft\n");
    h.run(&["index"]);
    let mut m = unplaced(&h);
    let (open, _) = m.text("tutorial", json!({"step": 4}));
    assert!(open.contains("In the inbox: 1."), "{open}");
    set(&h, "0-inbox/clients");
    let (floored, _) = m.text("tutorial", json!({"step": 4}));
    assert!(floored.contains("In the inbox: 0."), "{floored}");
    // With every note under a floor and a writer at work, a caller below is not told brain is
    // still reading them.
    fs::remove_file(h.vault.path().join("suppliers/roses.md")).unwrap();
    h.run(&["index"]);
    let _writing =
        brain_platform::fs::Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    let (none, _) = m.text("tutorial", json!({"step": 1}));
    assert!(none.contains("holds no notes yet"), "{none}");
    h.put("suppliers/new.md", "Tuesdays.\n");
    let (reading, _) = m.text("tutorial", json!({"step": 1}));
    assert!(reading.contains("still reading"), "{reading}");
}

/// The id and vault path of the first post in `room` that holds `words`.
fn post(h: &Home, room: &str, words: &str) -> (String, String) {
    let dir = h.vault.path().join("rooms").join(room);
    let mut posts: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    posts.sort();
    let (file, text) = posts
        .iter()
        .map(|p| (p, fs::read_to_string(p).unwrap_or_default()))
        .find(|(_, text)| text.contains(words))
        .unwrap();
    let id = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    let file = file.file_name().unwrap().to_str().unwrap();
    (id.trim().into(), format!("rooms/{room}/{file}"))
}

fn report<'a>(room: &'a str, post: &'a str, owes: &'a str) -> [&'a str; 8] {
    [
        "unread-asks",
        "report",
        "--room",
        room,
        "--post",
        post,
        "--owes",
        owes,
    ]
}

/// An unread ask about a post under a floor answers as one about a post that is not there, its
/// copy in an open room included.
#[test]
fn a_report_of_a_floored_post_answers_as_one_of_no_post() {
    let h = firm();
    two_asks(&h);
    let (floored, rel) = post(&h, "lane-bo", "the export is in");
    let (copy, _) = post(&h, "lane-ana", "copy_of: ");
    set(&h, "rooms/lane-bo");
    let random = uuid::Uuid::new_v4().to_string();
    let mut m = unplaced(&h);
    let mut told = |room: &str, id: &str| {
        let shell = said(&piped(&h, &report(room, id, "ana")));
        let (tool, err) = m.text(
            "report_slip",
            json!({"room": room, "post": id, "owes": "ana"}),
        );
        let alike = |s: String| s.replace(id, "ID").replace(room, "ROOM");
        (alike(shell), alike(tool), err)
    };
    let none = told("lane-bo", &random);
    assert!(none.2 && none.1.contains("no post ID in ROOM"), "{none:?}");
    assert_eq!(told("lane-bo", &floored), none);
    assert_eq!(told("lane-bo", &rel), none);
    assert_eq!(told("lane-ana", &copy), none);
    assert_eq!(told("lane-zz", &random), none);
    // The person's report of the same post is kept.
    assert!(owner(&h, &report("lane-ana", &copy, "ana")).starts_with("unread ask "));
}

#[test]
fn a_caller_below_counts_the_unread_asks_it_may_read_and_reads_no_word_of_them() {
    let h = firm();
    let ask = |room: &str, text: &str| {
        h.run(&["room", "post", "--room", room, "--as", "bo", text]);
    };
    ask("lane-cy", "For ana: the spring catalogue.");
    ask("lane-bo", "For ana: the export is in.");
    let (open, _) = post(&h, "lane-cy", "spring");
    let (floored, _) = post(&h, "lane-bo", "export");
    let mine = report("lane-cy", &open, "ana");
    let what: Vec<&str> = mine
        .iter()
        .copied()
        .chain(["--what", "quokkawhat"])
        .collect();
    shell(&h, &what);
    shell(&h, &report("lane-bo", &floored, "ana"));
    owner(&h, &report("lane-cy", &open, "dee"));
    set(&h, "rooms/lane-bo");
    assert_eq!(shell(&h, &["unread-asks"]), "1 unread ask\n");
    let listed: Value = serde_json::from_str(&shell(&h, &["unread-asks", "--json"])).unwrap();
    assert_eq!(listed, json!({"unread_asks": 1}));
    assert_eq!(
        shell(&h, &["unread-asks", "cases"]),
        "1 unread ask; the cases hold what was asked, which is for the person at a terminal\n"
    );
    let listed = owner(&h, &["unread-asks"]);
    assert_eq!(listed.lines().count(), 3, "{listed}");
    assert!(listed.contains("(quokkawhat)"), "{listed}");
    let listed: Value = serde_json::from_str(&owner(&h, &["unread-asks", "--json"])).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 3, "{listed}");
    assert_eq!(owner(&h, &["unread-asks", "cases"]).lines().count(), 3);
}

/// brain numbers misses and unread asks over everyone's, so the number tells how many the person
/// has: only the person is told it.
#[test]
fn a_caller_below_is_told_no_number_of_a_miss_or_an_unread_ask() {
    let h = firm();
    let miss = |query: &'static str| {
        [
            "misses",
            "report",
            "--kind",
            "missing",
            "--query",
            query,
            "--expected",
            "x",
            "--truth",
            "y",
            "--source",
            "none.md",
        ]
    };
    for n in 1..=6 {
        assert_eq!(owner(&h, &miss("mine")), format!("miss {n}\n"));
    }
    let mut m = unplaced(&h);
    let (told, err) = m.text(
        "report_miss",
        json!({"kind": "missing", "query": "theirs", "expected": "x", "truth": "y",
               "source": "none.md"}),
    );
    assert!(!err, "{told}");
    assert_eq!(
        told,
        "Recorded. If the truth belongs in their notes, offer capture."
    );
    assert_eq!(shell(&h, &miss("theirs")), "Recorded.\n");
    assert_eq!(owner(&h, &miss("mine")), "miss 9\n");

    let ask = "For ana: the spring catalogue.";
    h.run(&["room", "post", "--room", "lane-cy", "--as", "bo", ask]);
    let (id, _) = post(&h, "lane-cy", "spring");
    assert_eq!(owner(&h, &report("lane-cy", &id, "ana")), "unread ask 1\n");
    let (told, err) = m.text(
        "report_slip",
        json!({"room": "lane-cy", "post": id, "owes": "dee"}),
    );
    assert!(!err, "{told}");
    assert_eq!(told, "Recorded.");
    assert_eq!(shell(&h, &report("lane-cy", &id, "eli")), "Recorded.\n");
    assert_eq!(owner(&h, &report("lane-cy", &id, "fay")), "unread ask 4\n");
}

/// A slip names a post's room and title, so it is written only where no one reads who could not
/// read the post.
#[test]
fn a_tick_writes_no_slip_about_a_floored_post_into_a_lower_room() {
    let h = firm();
    slips_room(&h, "slips-inbox");
    h.put("rooms/lane-bo/readme.txt", "x\n");
    h.put("rooms/slips-inbox/readme.txt", "x\n");
    set(&h, "rooms/lane-bo");
    two_asks(&h);
    assert_eq!(
        owner(
            &h,
            &["--now", "2026-12-06T07:24:36Z", "unread-asks", "tick"]
        ),
        "0 unread asks posted\n"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
    // Held back, not lost: a room floored as the post's is takes them.
    set(&h, "rooms/slips-inbox");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z"),
        "the unread asks due now were raised\n"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
}

/// With no index there are no floors to hold a slip to, so it waits; floors off, none is looked
/// for.
#[test]
fn a_tick_posts_nothing_while_the_index_is_being_made() {
    for floors in [true, false] {
        let mut h = firm();
        h.floors = floors;
        slips_room(&h, "slips-inbox");
        two_asks(&h);
        let cache = h.home.path().join("data").join(brain_index::files::CACHE);
        let away = cache.with_extension("away");
        fs::rename(&cache, &away).unwrap();
        let told = owner(
            &h,
            &["--now", "2026-12-06T07:24:36Z", "unread-asks", "tick"],
        );
        let said = if floors { "0 unread" } else { "2 unread" };
        assert!(told.starts_with(said), "floors {floors}: {told}");
        let posted = slips_in(&h, "slips-inbox").len();
        assert_eq!(posted, if floors { 0 } else { 2 }, "floors {floors}");
        fs::rename(&away, &cache).unwrap();
        owner(
            &h,
            &["--now", "2026-12-06T07:34:36Z", "unread-asks", "tick"],
        );
        assert_eq!(slips_in(&h, "slips-inbox").len(), 2, "floors {floors}");
        // brain raised them for no one in particular, so a caller below the floors reads them.
        let listed = shell(&h, &["unread-asks"]);
        if floors {
            assert_eq!(listed, "2 unread asks\n");
        } else {
            assert_eq!(listed.lines().count(), 2, "{listed}");
        }
    }
}

/// An index of another notes folder holds that folder's floors, so a tick trusts none of them.
#[test]
fn a_tick_raises_nothing_into_a_vault_the_index_does_not_hold() {
    let h = firm();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with("vault = "))
        .collect();
    fs::write(
        &path,
        format!("vault = {}\n{}", json!(other), kept.join("\n")),
    )
    .unwrap();
    let db = rusqlite::Connection::open(h.store_db()).unwrap();
    db.execute("DELETE FROM activity_meta WHERE key = 'slips_since'", [])
        .unwrap();
    let out = person(
        &h,
        &["--now", "2026-12-06T07:24:36Z", "unread-asks", "tick"],
        "",
    );
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!other.join("rooms").exists(), "{}", said(&out));
    // Nor is anything kept of the look: the next tick over the right folder starts afresh.
    let since: i64 = db
        .query_row(
            "SELECT count(*) FROM activity_meta WHERE key = 'slips_since'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(since, 0);
}

/// The client list and the hours take their floors from the config: open unless written, and the
/// person's alone where what is written cannot be read.
#[test]
fn the_client_list_and_the_hours_take_their_floors_from_the_config() {
    let h = firm();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let written = |tables: &str| fs::write(&path, format!("{config}\n{tables}\n")).unwrap();
    let mut m = unplaced(&h);
    let mut doors = || {
        let clients = m.text("clients", json!({"action": "list"}));
        let hours = m.text("hours", json!({"action": "week"}));
        [
            (piped(&h, &["clients"]).status.success(), clients),
            (piped(&h, &["hours"]).status.success(), hours),
        ]
    };
    let open = |doors: [(bool, (String, bool)); 2]| {
        doors.map(|(shell, (reply, err))| {
            assert_eq!(shell, !err, "{reply}");
            assert!(!err || reply.contains("not open to this tool"), "{reply}");
            !err
        })
    };
    assert_eq!(open(doors()), [true, true]);
    written("[floors.clients]\nmin_tier = \"consumer\"");
    assert_eq!(open(doors()), [false, true]);
    written("[floors.hours]\nmin_tier = \"owner\"");
    assert_eq!(open(doors()), [true, false]);
    // A table that is no floor, or a name brain does not floor, closes what it may have meant.
    written("[floors.hours]\nmin_tier = \"gold\"");
    assert_eq!(open(doors()), [true, false]);
    written("[floors.client]\nmin_tier = \"commercial\"");
    assert_eq!(open(doors()), [false, false]);
    for args in [&["clients"][..], &["hours"]] {
        let out = person(&h, args, "");
        assert!(out.status.success(), "{args:?}: {}", said(&out));
    }
    let refused = said(&piped(&h, &["clients"]));
    assert!(
        refused.contains("the client list is not open to this tool"),
        "{refused}"
    );
    let refused = said(&piped(&h, &["hours", "off"]));
    assert!(
        refused.contains("the hours are not open to this tool"),
        "{refused}"
    );
}

/// Hours name clients, so what they say of one is under the floor of the client list too: a caller
/// below it is told the minutes, and no name or id, by any door of the hours.
#[test]
fn hours_name_no_client_to_a_caller_below_the_client_lists_floor() {
    let h = firm();
    let start: jiff::Timestamp = "2026-11-02T10:00:00Z".parse().unwrap();
    let hour = |n: i64| start + jiff::SignedDuration::from_hours(n);
    let hours = brain_hours::Hours::open(&h.home.path().join("data")).unwrap();
    hours.set_switch(brain_hours::Switch::On).unwrap();
    hours
        .client_add(&brain_hours::Client {
            id: "wombatid".into(),
            name: "Quokka Florists".into(),
            active: true,
        })
        .unwrap();
    let (from, to) = (hour(0).as_millisecond(), hour(1).as_millisecond());
    hours.move_range(from, to, Some("wombatid"), to).unwrap();
    let mut m = unplaced(&h);
    let week = ["hours", "--week", "2026-11-02"];
    let week_json = [&week[..], &["--json"]].concat();
    let mut move_to = |to: &str| {
        m.text(
            "hours",
            json!({"action": "move", "start": hour(1).to_string(), "end": hour(2).to_string(),
                   "to": to}),
        )
    };
    let (moved, failed) = move_to("wombatid");
    assert!(!failed && moved.contains("Quokka"), "{moved}");
    let mut m = unplaced(&h);
    let mut answers = || {
        let tool = m.text("hours", json!({"action": "week", "week": "2026-11-02"}));
        assert!(!tool.1, "{tool:?}");
        [shell(&h, &week), shell(&h, &week_json), tool.0]
    };
    let names = |said: &str| said.contains("Quokka") || said.contains("wombatid");
    for said in answers() {
        assert!(names(&said), "{said}");
    }
    configure(&h, "[floors.clients]\nmin_tier = \"consumer\"");
    for said in answers() {
        assert!(!names(&said), "{said}");
    }
    // Time is given to no client by a caller that is told none, whichever it names, and nothing is
    // written. It may still take time out of the count.
    let known = move_to("wombatid");
    assert!(known.1, "{known:?}");
    assert_eq!(known, move_to("numbatid"));
    // The hours themselves are still told, and the person is still told whose they are.
    let below: Value = serde_json::from_str(&shell(&h, &week_json)).unwrap();
    let client = &below["days"][0]["clients"][0];
    assert_eq!(client["minutes"], 120, "{below}");
    assert_eq!(client["by_source"]["person"], 120, "{below}");
    for args in [&week[..], &week_json] {
        assert!(names(&owner(&h, args)), "{args:?}");
    }
    let (out, failed) = move_to("out");
    assert!(!failed && out.contains("out of the count"), "{out}");
    let refused = move_to("wombatid");
    assert_eq!(refused, known);
    let after: Value = serde_json::from_str(&shell(&h, &week_json)).unwrap();
    assert_eq!(after["days"][0]["clients"][0]["minutes"], 60, "{after}");
}

/// A projects folder holds what a computer puts in any folder: a file there is no project, so it
/// holds no memory and no floor, and a tool with nothing floored sets up and follows as before.
#[test]
fn a_file_among_the_projects_is_no_floor() {
    let claude = Claude::new();
    memory_fact(&claude, "-work-open", "peonymemory");
    fs::write(claude.projects().join(".DS_Store"), "\0").unwrap();
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    let projects = claude.projects();
    let follow = ["memory", "follow", projects.to_str().unwrap()];
    assert!(person(&h, &follow, "").status.success());
    let out = piped(&h, &follow);
    assert!(out.status.success(), "{}", said(&out));
    let from = tempfile::tempdir().unwrap();
    let from = from.path().to_str().unwrap();
    let import = [
        "import",
        "learning-loop",
        "--from",
        from,
        "--memory",
        follow[2],
        "--dry-run",
    ];
    let out = piped(&h, &import);
    assert!(out.status.success(), "{}", said(&out));
    // A project whose memory is floored is one all the same.
    let memory = projects.join("-work-open/memory");
    fs::write(
        memory.join(".brain-floor.toml"),
        "id = \"f9\"\nmin_tier = \"owner\"\n",
    )
    .unwrap();
    assert!(!piped(&h, &follow).status.success());
}

/// The memory of `project`, holding one fact about `word`.
fn memory_fact(claude: &Claude, project: &str, word: &str) -> std::path::PathBuf {
    let dir = claude.memory(project, "- [fees](fees.md): fees\n");
    fs::write(
        dir.join("fees.md"),
        format!("---\nname: fees\ndescription: the {word} fees are monthly\ntype: project\n---\n"),
    )
    .unwrap();
    dir
}

fn follow(h: &Home, claude: &Claude) -> Output {
    let projects = claude.projects();
    person(h, &["memory", "follow", projects.to_str().unwrap()], "")
}

/// The floor file of brain's copy folder for `project`, where it has one.
fn copy_floor(h: &Home, project: &str) -> Option<String> {
    let folder = h.vault.path().join("working-memory").join(project);
    fs::read_to_string(folder.join(".brain-floor.toml")).ok()
}

fn copied(h: &Home, project: &str, file: &str) -> bool {
    h.vault
        .path()
        .join("working-memory")
        .join(project)
        .join(file)
        .is_file()
}

/// Whether a search of a caller below every floor names the copy folder of `project`.
fn found_below(h: &Home, word: &str, project: &str) -> bool {
    said(&piped(h, &["search", word])).contains(&format!("working-memory/{project}/"))
}

#[test]
fn a_floored_memorys_copy_lands_under_the_same_floor() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    memory_fact(&claude, "-work-open", "peonymemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    let out = follow(&h, &claude);
    assert!(out.status.success(), "{}", said(&out));
    let floor = copy_floor(&h, "-retainers-work").expect("no floor on the copy");
    assert!(floor.contains("min_tier = \"commercial\""), "{floor}");
    assert!(copied(&h, "-retainers-work", "fees.md"));
    assert!(copied(&h, "-work-open", "fees.md"));
    assert_eq!(copy_floor(&h, "-work-open"), None);
    assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
    assert!(found_below(&h, "peonymemory", "-work-open"));
    let mine = said(&person(&h, &["search", "quokkamemory"], ""));
    assert!(mine.contains("working-memory/-retainers-work/"), "{mine}");
}

/// The copies made before the person floored the memory are floored at the next pass, also where
/// the pass has nothing left to read there.
#[test]
fn a_floor_put_on_a_memory_reaches_the_copy_it_already_has() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    memory_fact(&claude, "-work-open", "peonymemory");
    let h = indexing(&[&secret]);
    follow(&h, &claude);
    assert!(found_below(&h, "quokkamemory", "-retainers-work"));
    set(&h, secret.to_str().unwrap());
    // Not UTF-8, so no source of this project is read.
    fs::write(secret.join("fees.md"), [0xff, 0xfe]).unwrap();
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        copy_floor(&h, "-retainers-work").is_some(),
        "{}",
        said(&out)
    );
    assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
}

#[test]
fn a_memory_whose_copy_folder_is_held_looser_is_not_copied() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    follow(&h, &claude);
    let copy = "working-memory/-retainers-work";
    let out = floored(&h, &["set", copy, "--min-tier", "consumer"], copy);
    assert!(out.status.success(), "{}", said(&out));
    fs::write(secret.join("plans.md"), "the numbat plan\n").unwrap();
    // Two passes, so a source taken for gone would be archived.
    for _ in 0..2 {
        let out = person(&h, &["memory", "run"], "");
        assert!(out.status.success(), "{}", said(&out));
        let told = said(&out);
        assert!(
            told.contains("skipped: memory/-retainers-work: unreadable: not copied, under a floor"),
            "{told}"
        );
    }
    assert!(copied(&h, "-retainers-work", "fees.md"));
    assert!(!copied(&h, "-retainers-work", "plans.md"));
}

/// An import run by a tool that meets every floor names no project whose memory it could not hold
/// at its floor: nothing of it was read, so any of it may say `no-ai`.
#[cfg(unix)]
#[test]
fn a_project_whose_floor_cannot_be_held_is_named_by_an_import_to_no_model() {
    use super::callers::{config_folder, seat};
    use super::connect::install;
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    follow(&h, &claude);
    let copy = "working-memory/-retainers-work";
    let out = floored(&h, &["set", copy, "--min-tier", "consumer"], copy);
    assert!(out.status.success(), "{}", said(&out));
    let from = tempfile::tempdir().unwrap();
    let projects = claude.projects();
    let args = [
        "import",
        "learning-loop",
        "--from",
        from.path().to_str().unwrap(),
        "--memory",
        projects.to_str().unwrap(),
    ];
    let config = config_folder("held-own");
    install(&h);
    let id = seat(&h, "owner", config.path());
    let mut tool = h.command();
    tool.args(args)
        .env("BRAIN_CALLER", &id)
        .env("CLAUDE_CONFIG_DIR", config.path())
        .stdin(std::process::Stdio::null());
    let told = said(&tool.output().unwrap());
    assert!(
        told.contains(" 0 skipped") && !told.contains("retainers-work"),
        "{told}"
    );
    assert!(owner(&h, &args).contains("memory/-retainers-work"));
}

/// A connected tool of `tier`, minted as `brain connect` does: the id its registration carries.
fn connected(h: &Home, tier: brain_note::floor::Tier) -> String {
    let id = "00112233445566778899aabbccddeeff";
    let new = brain_index::callers::NewCaller {
        provider: "anthropic",
        tool: "claude-code",
        tier,
        person: None,
        config_dir: None,
        sessions_root: None,
    };
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .mint_caller(id, &new, "2026-12-17T00:00:00Z")
        .unwrap();
    id.into()
}

/// A floor brain itself put on a memory's copies follows the memory's floor up, whether or not
/// the person has accepted that file since, so no copy stays open at the floor it was made under.
#[test]
fn a_tightened_memory_floor_tightens_the_floor_brain_gave_its_copy() {
    for accepted_since in [false, true] {
        let claude = Claude::new();
        let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
        let h = indexing(&[&secret]);
        let memory = secret.to_str().unwrap();
        let copy = "working-memory/-retainers-work";
        let out = floored(&h, &["set", memory, "--min-tier", "consumer"], memory);
        assert!(out.status.success(), "{}", said(&out));
        follow(&h, &claude);
        let floor = copy_floor(&h, "-retainers-work").expect("no floor on the copy");
        assert!(floor.contains("min_tier = \"consumer\""), "{floor}");
        if accepted_since {
            let out = floored(&h, &["accept", copy], copy);
            assert!(out.status.success(), "{}", said(&out));
        }
        let consumer = connected(&h, brain_note::floor::Tier::Consumer);
        let found = || {
            let out = piped(&h, &["--caller", &consumer, "search", "quokkamemory"]);
            said(&out).contains(copy)
        };
        assert!(found());

        let out = floored(&h, &["set", memory, "--min-tier", "owner"], memory);
        assert!(out.status.success(), "{}", said(&out));
        fs::write(secret.join("plans.md"), "the numbat plan\n").unwrap();
        let out = person(&h, &["memory", "run"], "");
        assert!(out.status.success(), "{}", said(&out));
        let floor = copy_floor(&h, "-retainers-work").unwrap();
        assert!(floor.contains("min_tier = \"owner\""), "{floor}");
        assert!(!said(&out).contains("skipped:"), "{}", said(&out));
        assert!(copied(&h, "-retainers-work", "plans.md"));
        assert!(!found());
        // It is accepted too: nothing is left for the person to settle.
        assert_eq!(floors_said(&h, true), "");
    }
}

/// The person's own floor on a copy folder is theirs, the same words as brain's or stricter: a
/// pass never writes over it.
#[test]
fn a_tightened_memory_floor_leaves_the_floor_the_person_put_on_the_copy() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    let memory = secret.to_str().unwrap();
    let copy = "working-memory/-retainers-work";
    let set_to = |folder: &str, tier: &str| {
        let out = floored(&h, &["set", folder, "--min-tier", tier], folder);
        assert!(out.status.success(), "{}", said(&out));
    };
    set_to(memory, "consumer");
    follow(&h, &claude);
    let skipped = "skipped: memory/-retainers-work: unreadable: not copied, under a floor";
    // What the person sets, whether a pass finds it lower or higher than the memory's.
    for (theirs, memorys, skips) in [
        ("consumer", "commercial", true),
        ("owner", "commercial", false),
    ] {
        set_to(copy, theirs);
        let before = copy_floor(&h, "-retainers-work");
        set_to(memory, memorys);
        let out = person(&h, &["memory", "run"], "");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(said(&out).contains(skipped), skips, "{}", said(&out));
        assert_eq!(copy_floor(&h, "-retainers-work"), before, "{theirs}");
    }
}

/// A floor file on a copy folder that brain gave and a hand has changed since is no longer
/// brain's: it is not written over, and reads as owner only until the person settles it.
#[test]
fn a_tightened_memory_floor_leaves_a_floor_file_changed_by_hand() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    let memory = secret.to_str().unwrap();
    for tier in ["consumer", "commercial"] {
        let out = floored(&h, &["set", memory, "--min-tier", tier], memory);
        assert!(out.status.success(), "{}", said(&out));
        if tier == "consumer" {
            follow(&h, &claude);
            let given = copy_floor(&h, "-retainers-work").unwrap();
            let folder = h.vault.path().join("working-memory/-retainers-work");
            floor_file(&folder, &format!("{given}people = [\"riley\"]\n"));
        }
    }
    let before = copy_floor(&h, "-retainers-work").unwrap();
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(copy_floor(&h, "-retainers-work").unwrap(), before);
    assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
}

/// A floor file changed by hand is read as owner only until a pass sees it, and holds no copy for
/// longer: a new memory waits until the folder is held as high as its memory for good.
#[test]
fn a_copy_folder_changed_by_hand_takes_no_memory_its_accepted_floor_would_let_out() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    let memory = secret.to_str().unwrap();
    let set_to = |tier: &str| {
        let out = floored(&h, &["set", memory, "--min-tier", tier], memory);
        assert!(out.status.success(), "{}", said(&out));
    };
    set_to("consumer");
    let id = connected(&h, brain_note::floor::Tier::Consumer);
    let found = |word: &str| {
        let out = piped(&h, &["--caller", &id, "search", word]);
        said(&out).contains("working-memory/-retainers-work/")
    };
    follow(&h, &claude);
    let given = copy_floor(&h, "-retainers-work").unwrap();
    let folder = h.vault.path().join("working-memory/-retainers-work");
    floor_file(&folder, &format!("{given}# mine\n"));
    h.run(&["index"]);
    assert!(found("quokkamemory"));
    floor_file(&folder, &format!("{given}# mine, again\n"));
    set_to("commercial");
    fs::write(secret.join("plans.md"), "the numbat plan\n").unwrap();
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    h.run(&["index"]);
    assert!(!found("numbat"));
    assert!(!copied(&h, "-retainers-work", "plans.md"));
    // Put back as brain wrote it, it is tightened and takes the memory.
    floor_file(&folder, &given);
    let out = person(&h, &["memory", "run"], "");
    assert!(copied(&h, "-retainers-work", "plans.md"), "{}", said(&out));
    h.run(&["index"]);
    assert!(!found("numbat"));
}

/// A floor the person accepted on a folder above holds a memory's copy as one on its own would.
#[test]
fn a_copy_under_a_floor_above_it_needs_none_of_its_own() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set_whole(&h);
    folder(&h, "working-memory/-retainers-work");
    let copy = "working-memory/-retainers-work";
    let out = floored(&h, &["set", copy, "--min-tier", "consumer"], copy);
    assert!(out.status.success(), "{}", said(&out));
    let before = copy_floor(&h, "-retainers-work");
    set(&h, secret.to_str().unwrap());
    let out = follow(&h, &claude);
    assert!(copied(&h, "-retainers-work", "fees.md"), "{}", said(&out));
    assert_eq!(copy_floor(&h, "-retainers-work"), before);
    assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
}

/// So does the memory of a renamed project keep the floor of its old copies, by a relative path too.
#[cfg(unix)]
#[test]
fn an_import_by_a_relative_path_keeps_a_renamed_projects_floor() {
    let claude = Claude::new();
    memory_fact(&claude, "-retainers-old", "quokkamemory");
    let h = firm();
    let from = tempfile::tempdir().unwrap();
    let projects = claude.projects();
    learn(&h, from.path(), &claude);
    set(&h, "working-memory/-retainers-old");
    let (old, new) = (
        projects.join("-retainers-old"),
        projects.join("-retainers-new"),
    );
    fs::rename(&old, &new).unwrap();
    std::os::unix::fs::symlink(&new, &old).unwrap();
    let from = from.path().to_str().unwrap();
    let args = ["import", "learning-loop", "--no-ll-config", "--from", from];
    let mut c = h.brain();
    c.env("BRAIN_TEST_TERMINAL", "1")
        .args(args)
        .args(["--memory", "projects"]);
    let out = c.current_dir(projects.parent().unwrap()).output().unwrap();
    assert!(copied(&h, "-retainers-new", "fees.md"), "{}", said(&out));
    assert!(copy_floor(&h, "-retainers-new").is_some(), "{}", said(&out));
}

/// An import finds the floor of a memory by any path to it: one written from the folder brain is
/// run in too, and with the floor's file gone.
#[test]
fn an_import_by_a_relative_path_lands_under_the_memorys_floor() {
    for path in ["projects", "./projects", "projects/../projects"] {
        let claude = Claude::new();
        let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
        let h = indexing(&[&secret]);
        set(&h, secret.to_str().unwrap());
        fs::remove_file(secret.join(".brain-floor.toml")).unwrap();
        let from = tempfile::tempdir().unwrap();
        let args = [
            "import",
            "learning-loop",
            "--no-ll-config",
            "--from",
            from.path().to_str().unwrap(),
            "--memory",
            path,
        ];
        let mut c = h.brain();
        c.env("BRAIN_TEST_TERMINAL", "1").args(args);
        let out = c.current_dir(claude.projects().parent().unwrap()).output();
        let told = said(&out.unwrap());
        assert!(copied(&h, "-retainers-work", "fees.md"), "{path}: {told}");
        assert!(
            copy_floor(&h, "-retainers-work").is_some(),
            "{path}: {told}"
        );
        assert!(
            !found_below(&h, "quokkamemory", "-retainers-work"),
            "{path}"
        );
    }
}

/// A projects folder brain cannot list may hold a floored memory, so a tool is not let past it.
/// One that is not there holds none. Root lists any folder, so it says nothing there.
#[cfg(unix)]
#[test]
fn a_projects_folder_that_cannot_be_listed_is_not_read_as_open() {
    use std::os::unix::fs::PermissionsExt;
    let claude = Claude::new();
    memory_fact(&claude, "-work-open", "peonymemory");
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    let projects = claude.projects();
    let follow = ["memory", "follow", projects.to_str().unwrap()];
    assert!(person(&h, &follow, "").status.success());
    let mode = |m| fs::set_permissions(&projects, fs::Permissions::from_mode(m)).unwrap();
    mode(0o300);
    let shut = fs::read_dir(&projects).is_err();
    let out = piped(&h, &["memory", "unfollow"]);
    mode(0o700);
    if !shut {
        return;
    }
    assert!(!out.status.success(), "{}", said(&out));
    fs::remove_dir_all(&projects).unwrap();
    let out = piped(&h, &["memory", "unfollow"]);
    assert!(out.status.success(), "{}", said(&out));
}

/// A copy folder whose floor file is gone is not written back looser than the memory's floor
/// because a looser one was accepted for it.
#[test]
fn a_memory_copy_folder_with_a_looser_accepted_floor_and_no_file_is_narrowed() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    follow(&h, &claude);
    let copy = "working-memory/-retainers-work";
    let out = floored(&h, &["set", copy, "--min-tier", "consumer"], copy);
    assert!(out.status.success(), "{}", said(&out));
    fs::remove_file(h.vault.path().join(copy).join(".brain-floor.toml")).unwrap();
    set(&h, secret.to_str().unwrap());
    fs::write(secret.join("plans.md"), "the numbat plan\n").unwrap();
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    let floor = copy_floor(&h, "-retainers-work").expect("no floor on the copy");
    assert!(floor.contains("min_tier = \"commercial\""), "{floor}");
    let index = brain_index::Index::open(&h.home.path().join("data")).unwrap();
    let accepted = index.accepted_floor(copy).unwrap().unwrap();
    assert_eq!(accepted.tier, Some(brain_note::floor::Tier::Commercial));
    assert!(copied(&h, "-retainers-work", "plans.md"), "{}", said(&out));
}

#[test]
fn an_import_of_a_floored_memory_lands_under_the_same_floor() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    let (from, projects) = (tempfile::tempdir().unwrap(), claude.projects());
    let args = [
        "import",
        "learning-loop",
        "--from",
        from.path().to_str().unwrap(),
        "--memory",
        projects.to_str().unwrap(),
        "--no-ll-config",
    ];
    let dry: Vec<&str> = args.iter().chain(&["--dry-run"]).copied().collect();
    let out = person(&h, &dry, "");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(copy_floor(&h, "-retainers-work"), None);
    let out = person(&h, &args, "");
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        copy_floor(&h, "-retainers-work").is_some(),
        "{}",
        said(&out)
    );
    assert!(copied(&h, "-retainers-work", "fees.md"));
    assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
}

/// The floor is on the index as the person listed it, which here is through a link, while brain
/// follows the folder by its own path.
#[cfg(unix)]
#[test]
fn a_floor_on_a_memory_listed_by_another_path_holds_its_copy() {
    let claude = Claude::new();
    memory_fact(&claude, "-retainers-work", "quokkamemory");
    let aliased = tempfile::tempdir().unwrap();
    let alias = aliased.path().join("projects");
    std::os::unix::fs::symlink(claude.projects(), &alias).unwrap();
    let listed = alias.join("-retainers-work/memory");
    let h = indexing(&[&listed]);
    set(&h, listed.to_str().unwrap());
    follow(&h, &claude);
    assert!(copy_floor(&h, "-retainers-work").is_some());
}

/// A project renamed with a link left behind takes the floor of its old copies with it.
#[cfg(unix)]
#[test]
fn a_renamed_projects_memory_keeps_the_floor_of_its_old_copies() {
    let claude = Claude::new();
    memory_fact(&claude, "-retainers-old", "quokkamemory");
    let h = firm();
    follow(&h, &claude);
    set(&h, "working-memory/-retainers-old");
    let (old, new) = (
        claude.projects().join("-retainers-old"),
        claude.projects().join("-retainers-new"),
    );
    fs::rename(&old, &new).unwrap();
    std::os::unix::fs::symlink(&new, &old).unwrap();
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    assert!(copied(&h, "-retainers-new", "fees.md"), "{}", said(&out));
    assert!(copy_floor(&h, "-retainers-new").is_some(), "{}", said(&out));
    assert!(!found_below(&h, "quokkamemory", "-retainers-new"));
}

/// What a pass names, and how many it copied, is for the person.
#[test]
fn a_memory_pass_tells_a_caller_below_no_name_and_no_count() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    let projects = claude.projects();
    let follows = ["memory", "follow", projects.to_str().unwrap()];
    owner(&h, &follows);
    fs::write(secret.join("plans.md"), "the numbat plan\n").unwrap();
    let told = shell(&h, &["memory", "run"]);
    assert!(told.contains("at your terminal"), "{told}");
    assert!(
        !told.contains("retainers") && !told.contains("copied"),
        "{told}"
    );
    assert!(copied(&h, "-retainers-work", "plans.md"));
    assert!(said(&person(&h, &["memory", "run"], "")).contains("copied"));
}

#[test]
fn show_of_an_archived_file_answers_a_caller_below_as_a_missing_one() {
    let h = firm();
    let rel = "_archive/retainers/fees.md";
    h.put(rel, "the quokka fee\n");
    let shown = |rel: &str| said(&piped(&h, &["show", rel])).replace(rel, "X");
    assert_eq!(shown(rel), shown("_archive/retainers/none.md"));
    assert!(said(&person(&h, &["show", rel], "")).contains("the quokka fee"));
}

/// The index holds other notes than the ones the config names now, so the floor of the copy
/// folder cannot be kept for them.
#[test]
fn a_memory_pass_copies_nothing_floored_into_a_vault_the_index_does_not_hold() {
    let claude = Claude::new();
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&secret]);
    set(&h, secret.to_str().unwrap());
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with("vault = "))
        .collect();
    fs::write(
        &path,
        format!("vault = {}\n{}", json!(other), kept.join("\n")),
    )
    .unwrap();
    let out = follow(&h, &claude);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(
        !other
            .join("working-memory/-retainers-work/fees.md")
            .exists(),
        "{}",
        said(&out)
    );
}

/// With no floor anywhere a pass asks the index nothing, so one that is being made holds up no
/// copy.
#[test]
fn a_memory_pass_with_nothing_floored_needs_no_index() {
    let claude = Claude::new();
    memory_fact(&claude, "-work-open", "peonymemory");
    let h = firm();
    follow(&h, &claude);
    fs::remove_file(h.home.path().join("data").join(brain_index::files::CACHE)).unwrap();
    memory_fact(&claude, "-work-next", "tulipmemory");
    let out = person(&h, &["memory", "run"], "");
    assert!(out.status.success(), "{}", said(&out));
    assert!(copied(&h, "-work-next", "fees.md"), "{}", said(&out));
}

/// With the whole vault under a floor, sharing all of it is nothing to a caller below.
#[test]
fn status_tells_a_caller_below_no_share_of_a_floored_vault() {
    let h = firm();
    h.share_all();
    set_whole(&h);
    let told = shell(&h, &["status"]);
    assert!(told.contains("shared folder: none"), "{told}");
    let v: Value = serde_json::from_str(&shell(&h, &["status", "--json"])).unwrap();
    assert_eq!(v["shared_folder"], Value::Null);
    let mine = owner(&h, &["status"]);
    assert!(mine.contains("the whole notes folder"), "{mine}");
}

/// What walks the whole vault and speaks of what it finds, or writes over it, is run by no
/// caller below a floor of the notes.
#[test]
fn an_import_by_a_caller_below_names_and_writes_nothing() {
    let claude = Claude::new();
    memory_fact(&claude, "-work-open", "peonymemory");
    let h = firm();
    let merger = "retainers/wombat-merger.md";
    let words = "---\nreview: 2026-05-01\n---\nwords\n";
    h.put(merger, words);
    let settlement = h.vault.path().join("retainers/quokka-settlement.md");
    fs::write(settlement, [0xff, 0xfe]).unwrap();
    let from = tempfile::tempdir().unwrap();
    let said_so = from.path().join("memories.txt");
    fs::write(&said_so, "Riley likes short answers.\n").unwrap();
    let (from, said_so) = (from.path().to_str().unwrap(), said_so.to_str().unwrap());
    let projects = claude.projects();
    let projects = projects.to_str().unwrap();
    let clear = [
        "import",
        "clear-review-dates",
        "--imported-on",
        "2026-04-02",
    ];
    let apply: Vec<&str> = clear.iter().chain(&["--apply"]).copied().collect();
    let learn = [
        "import",
        "learning-loop",
        "--from",
        from,
        "--memory",
        projects,
        "--dry-run",
    ];
    let refused = |args: &[&str]| {
        let out = piped(&h, args);
        let told = said(&out);
        assert!(!out.status.success(), "{args:?}: {told}");
        for word in ["retainers", "wombat", "quokka"] {
            assert!(!told.contains(word), "{args:?}: {told}");
        }
    };
    refused(&apply);
    refused(&learn);
    for provider in ["chatgpt", "claude", "gemini"] {
        refused(&["import", provider, "--memory", said_so]);
    }
    assert!(!h.vault.path().join("ai-history").exists());
    assert_eq!(
        fs::read_to_string(h.vault.path().join(merger)).unwrap(),
        words
    );
    let out = person(&h, &clear, "");
    assert!(
        said(&out).contains("1 review date would be cleared"),
        "{}",
        said(&out)
    );
    // With the index gone brain cannot say what is floored, so it refuses all the same.
    fs::remove_file(h.index_db()).unwrap();
    refused(&apply);
    assert_eq!(
        fs::read_to_string(h.vault.path().join(merger)).unwrap(),
        words
    );
}

#[test]
fn an_import_into_notes_with_no_floor_is_run_by_any_caller() {
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    let out = piped(
        &h,
        &[
            "import",
            "clear-review-dates",
            "--imported-on",
            "2026-04-02",
        ],
    );
    assert!(out.status.success(), "{}", said(&out));
}

#[test]
fn shared_only_search_tells_a_caller_below_no_share_of_a_floored_vault() {
    let args = ["search", "--shared-only", "--json", "monthly"];
    for (share, whole) in [("retainers", false), ("", true)] {
        let h = firm();
        let mut m = unplaced(&h);
        let ask = |m: &mut Mcp| m.text("search_company", json!({"query": "monthly"}));
        let never = (shell(&h, &args), ask(&mut m));
        h.share(Some(share));
        if whole {
            set_whole(&h);
        }
        assert_eq!((shell(&h, &args), ask(&mut m)), never, "{share:?}");
        let mine = owner(&h, &args);
        assert!(!mine.contains("no folder is shared"), "{mine}");
    }
}

#[test]
fn meetings_lists_nothing_under_a_floor_for_a_caller_below_it() {
    let h = firm();
    h.put(
        "meetings/2026-12-01-1000-meeting.md",
        "---\nminutes: 30\n---\nwords\n",
    );
    h.run(&["index"]);
    assert!(shell(&h, &["meetings"]).contains("30 min"));
    set(&h, "meetings");
    assert_eq!(shell(&h, &["meetings"]), "no meetings yet\n");
    let out = piped(&h, &["meetings", "open", "1"]);
    assert!(
        said(&out).contains("there is no meeting 1"),
        "{}",
        said(&out)
    );
    assert!(owner(&h, &["meetings"]).contains("30 min"));
}

/// A meeting kept from every AI is listed to the person alone and opened for no one else, with
/// nothing floored too.
#[test]
fn a_held_meeting_is_the_persons_alone() {
    let h = firm();
    let note = "---\nminutes: 47\n---\nwords\n";
    let held = h.home.path().join("data/plugins/meet/notes");
    fs::create_dir_all(&held).unwrap();
    fs::write(held.join("2026-12-02-1400-meeting.md"), note).unwrap();
    assert_eq!(shell(&h, &["meetings"]), "no meetings yet\n");
    h.put("meetings/2026-12-01-1000-meeting.md", note);
    h.run(&["index"]);
    assert_eq!(shell(&h, &["meetings"]), "1  2026-12-01 10:00  47 min\n");
    // Not a program, so no editor is started whatever is found.
    let out = h
        .brain()
        .env("BRAIN_OPEN", h.home.path().join("no-editor"))
        .args(["meetings", "open", "2"])
        .output()
        .unwrap();
    assert!(
        said(&out).contains("there is no meeting 2"),
        "{}",
        said(&out)
    );
    assert_eq!(owner(&h, &["meetings"]).lines().count(), 2);
}

/// What was sent counts the notes due under every floor.
#[test]
fn usage_shows_no_count_to_a_caller_below_a_floor() {
    let h = firm();
    let out = piped(&h, &["usage"]);
    let told = said(&out);
    assert!(
        !out.status.success() && !told.contains("Today so far"),
        "{told}"
    );
    assert!(owner(&h, &["usage"]).contains("Today so far"));
    // Sending less is anyone's to ask.
    shell(&h, &["usage", "off"]);
}

/// A folder inside a floored one holds no floor file of its own, so brain pointed at it would
/// read it as open.
#[test]
fn a_caller_below_points_brain_at_no_other_folder() {
    let h = firm();
    h.put(
        "retainers/2026/memo.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\n---\nThe quokka retainer.\n",
    );
    h.run(&["index"]);
    let sub = h.vault.path().join("retainers/2026");
    let sub = sub.to_str().unwrap();
    let config = h.home.path().join("config/config.toml");
    let before = fs::read_to_string(&config).unwrap();
    let init = ["init", "--me", "riley", "--vault", sub];
    let setup = [
        "setup",
        "--vault",
        sub,
        "--memory",
        "off",
        "--sessions",
        "off",
    ];
    for args in [&init[..], &setup[..]] {
        // `no` answers a question about a moved folder, should one be asked.
        let out = h.brain().args(args).write_stdin("no\n").output().unwrap();
        piped(&h, &["index"]);
        let found = said(&piped(&h, &["search", "quokka"]));
        assert!(!out.status.success(), "{args:?}: {}\n{found}", said(&out));
        assert_eq!(fs::read_to_string(&config).unwrap(), before, "{args:?}");
    }
    let same = h.vault.path().to_str().unwrap().to_string();
    shell(&h, &["init", "--me", "riley", "--vault", &same]);
    let out = person(&h, &init, "no\n");
    assert!(out.status.success(), "{}", said(&out));
}

/// Points the config at `vault`, which no pass has read.
fn point_at(h: &Home, vault: &Path) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with("vault = "))
        .collect();
    let vault = format!("vault = {}\n{}", json!(vault), kept.join("\n"));
    fs::write(&path, vault).unwrap();
}

/// One meeting note and one inbox note in the folder `vault`.
fn a_meeting_and_a_capture(vault: &Path) {
    folder_in(vault, "meetings");
    folder_in(vault, "0-inbox");
    fs::write(
        vault.join("meetings/2026-12-01-1000-meeting.md"),
        "---\nminutes: 30\n---\nwords\n",
    )
    .unwrap();
    fs::write(vault.join("0-inbox/tulips.md"), "Order tulips.\n").unwrap();
}

fn folder_in(vault: &Path, rel: &str) {
    fs::create_dir_all(vault.join(rel)).unwrap();
}

const CLEAR: [&str; 4] = [
    "import",
    "clear-review-dates",
    "--imported-on",
    "2026-04-02",
];

#[test]
fn a_vault_with_no_floor_is_open_to_a_shell_the_index_cannot_answer_for() {
    for held_elsewhere in [true, false] {
        let h = Home::with_floors();
        h.init();
        h.run(&["index"]);
        let other = tempfile::tempdir().unwrap();
        let vault = if held_elsewhere {
            let vault = other.path().canonicalize().unwrap();
            point_at(&h, &vault);
            vault
        } else {
            fs::remove_file(h.index_db()).unwrap();
            h.vault.path().to_path_buf()
        };
        a_meeting_and_a_capture(&vault);
        assert!(shell(&h, &["meetings"]).contains("30 min"));
        let inbox = shell(&h, &["inbox"]);
        assert!(inbox.contains("tulips"), "{held_elsewhere}: {inbox}");
        shell(&h, &["usage"]);
        let out = piped(&h, &CLEAR);
        let told = said(&out);
        assert!(!told.contains("floor"), "{told}");
        if !held_elsewhere {
            assert!(out.status.success(), "{told}");
        }
    }
}

/// `brain usage` from a shell, which is refused as of floors brain cannot tell.
fn untold(h: &Home, case: &str) {
    let out = piped(h, &["usage"]);
    let told = said(&out);
    assert!(!out.status.success(), "{case}: {told}");
    assert!(told.contains("cannot tell yet"), "{case}: {told}");
    assert!(!told.contains("are under a floor"), "{case}: {told}");
}

/// A vault indexed with nothing floored, then `retainers/` given a floor file by hand.
fn hand_floored() -> Home {
    let h = Home::with_floors();
    h.init();
    h.put("retainers/fees.md", "Paid monthly.\n");
    h.run(&["index"]);
    floor_file(
        &h.vault.path().join("retainers"),
        "id = \"retainers\"\nmin_tier = \"commercial\"\n",
    );
    h
}

fn no_index(h: &Home) {
    fs::remove_file(h.index_db()).unwrap();
}

fn no_floor_file(h: &Home) {
    fs::remove_file(h.vault.path().join("retainers/.brain-floor.toml")).unwrap();
}

#[test]
fn what_may_be_floored_is_not_read_as_open_while_the_index_cannot_answer() {
    // A floor file no pass has seen and no one accepted.
    let h = hand_floored();
    no_index(&h);
    untold(&h, "a file");

    // Seen by a pass, never accepted, and gone since.
    let h = hand_floored();
    h.run(&["index"]);
    no_floor_file(&h);
    no_index(&h);
    untold(&h, "a file a pass saw");

    // Accepted, gone, and forgotten by the pass that found it gone.
    let h = firm();
    no_floor_file(&h);
    h.run(&["index"]);
    no_index(&h);
    untold(&h, "a record");

    // A note stamped above the caller.
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES ('notes/a.md', 'path', 'commercial')",
            [],
        )
        .unwrap();
    no_index(&h);
    untold(&h, "a stamp");

    // A notes folder that is away may hold any floor.
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    no_index(&h);
    point_at(&h, &h.vault.path().join("away"));
    untold(&h, "no folder");
}

/// What is under a folder that cannot be listed may be a floor file.
#[cfg(unix)]
#[test]
fn a_folder_brain_cannot_read_is_not_read_as_open() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    no_index(&h);
    let shut = h.vault.path().join("shut");
    fs::create_dir(&shut).unwrap();
    let mode = |m| fs::set_permissions(&shut, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    untold(&h, "unread");
    mode(0o755);
}

/// Where brain cannot tell what is floored it says so, and never that there is nothing.
#[test]
fn a_shell_below_is_not_told_there_is_nothing_where_brain_cannot_tell() {
    let h = firm();
    a_meeting_and_a_capture(h.vault.path());
    slips_room(&h, "slips-inbox");
    no_index(&h);
    let none = [
        "no meetings yet",
        "there is no meeting",
        "the inbox is empty",
        "no note in the inbox",
        "no unread asks",
        "0 unread asks",
        "\"unread_asks\"",
        "no post",
        "are under a floor",
    ];
    let report = report("lane-cy", "none", "ana");
    let asks: [&[&str]; 9] = [
        &["meetings"],
        &["meetings", "open", "1"],
        &["inbox"],
        &["inbox", "skip", "0-inbox/tulips.md"],
        &["unread-asks"],
        &["unread-asks", "--json"],
        &["unread-asks", "cases"],
        &report,
        &CLEAR,
    ];
    for args in asks {
        let told = said(&piped(&h, args));
        assert!(told.contains("cannot tell yet"), "{args:?}: {told}");
        for word in none {
            assert!(!told.contains(word), "{args:?}: {told}");
        }
    }
}

/// A home with nothing floored in the notes, and the memory of one project its config names.
fn open_notes_and_a_memory(claude: &Claude) -> (Home, std::path::PathBuf) {
    let h = Home::with_floors();
    h.init();
    h.put("suppliers/roses.md", "---\nowner: riley\n---\nMondays.\n");
    h.run(&["index"]);
    let secret = memory_fact(claude, "-retainers-work", "quokkamemory");
    configure(&h, &format!("[session]\nindexes = {}", json!([&secret])));
    (h, secret)
}

fn config_text(h: &Home) -> String {
    fs::read_to_string(h.home.path().join("config/config.toml")).unwrap()
}

/// A folder inside a floored one holds no floor of its own, so meeting every floor is not enough
/// to point brain at it: only the person does, wherever anything is floored.
#[test]
fn a_tool_that_meets_every_floor_points_brain_at_no_other_folder() {
    let h = firm();
    h.put(
        "retainers/2026/memo.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\n---\nThe quokka retainer.\n",
    );
    h.run(&["index"]);
    let id = connected(&h, brain_note::floor::Tier::Commercial);
    let sub = h.vault.path().join("retainers/2026");
    let sub = sub.to_str().unwrap();
    let before = config_text(&h);
    for args in [
        &["--caller", &id, "init", "--me", "riley", "--vault", sub][..],
        &["--caller", &id, "setup", "--vault", sub, "--memory", "off"],
    ] {
        let out = h.brain().args(args).write_stdin("no\n").output().unwrap();
        assert!(!out.status.success(), "{args:?}: {}", said(&out));
        assert!(said(&out).contains("terminal"), "{args:?}: {}", said(&out));
        assert_eq!(config_text(&h), before, "{args:?}");
    }
}

#[test]
fn with_nothing_floored_any_caller_points_brain_at_another_folder() {
    let claude = Claude::new();
    for command in ["init", "setup"] {
        let (h, _) = open_notes_and_a_memory(&claude);
        let other = tempfile::tempdir().unwrap();
        let other = other.path().canonicalize().unwrap().join("notes");
        let to = other.to_str().unwrap();
        shell(&h, &[command, "--me", "riley", "--vault", to]);
        assert!(config_text(&h).contains("notes"), "{command}");
        assert!(other.is_dir(), "{command}");
    }
}

/// What is followed, trimmed and set up decides what brain keeps of a floored memory, and trimming
/// writes inside it. With a floor anywhere, a memory outside the notes included, only the person
/// changes it; with none, any caller does, as before.
#[test]
fn only_the_person_changes_what_is_followed_once_a_floor_is_in_force() {
    for floored_memory in [false, true] {
        let claude = Claude::new();
        let (h, secret) = open_notes_and_a_memory(&claude);
        let projects = claude.projects();
        let follow = ["memory", "follow", projects.to_str().unwrap()];
        if floored_memory {
            set(&h, secret.to_str().unwrap());
        }
        owner(&h, &follow);
        let trim = h.home.path().join("data/memory-trim.json");
        let kept = || (config_text(&h), fs::read_to_string(&trim).ok());
        for args in [
            &["memory", "trim", "on"][..],
            &["memory", "trim", "off"],
            &["memory", "trim", "undo"],
            &["memory", "unfollow"],
            &follow,
            &["setup", "--memory", "off", "--sessions", "off"],
        ] {
            let before = kept();
            let out = piped(&h, args);
            let told = said(&out);
            assert_eq!(out.status.success(), !floored_memory, "{args:?}: {told}");
            if floored_memory {
                assert!(told.contains("in a terminal"), "{args:?}: {told}");
                assert!(!told.contains("retainers"), "{args:?}: {told}");
                assert_eq!(kept(), before, "{args:?}");
            }
        }
        for args in [&["memory", "trim", "off"][..], &["memory", "unfollow"]] {
            owner(&h, args);
        }
    }
}

/// An import names and counts the memories it reads, so it is for a caller that meets the floors
/// on them too, whether the person accepted one or it waits for them.
#[test]
fn an_import_is_refused_to_a_caller_below_the_floor_of_a_memory_outside_the_notes() {
    let from = tempfile::tempdir().unwrap();
    for accepted in [true, false] {
        let claude = Claude::new();
        let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
        let h = Home::with_floors();
        h.init();
        h.run(&["index"]);
        let id = connected(&h, brain_note::floor::Tier::Commercial);
        let projects = claude.projects();
        let import = [
            "import",
            "learning-loop",
            "--from",
            from.path().to_str().unwrap(),
            "--memory",
            projects.to_str().unwrap(),
            "--dry-run",
        ];
        shell(&h, &import);
        if accepted {
            configure(&h, &format!("[session]\nindexes = {}", json!([&secret])));
            set(&h, secret.to_str().unwrap());
        } else {
            floor_file(&secret, "id = \"f1\"\nmin_tier = \"commercial\"\n");
        }
        let out = piped(&h, &import);
        assert!(!out.status.success(), "{accepted}: {}", said(&out));
        assert!(!said(&out).contains("retainers"), "{}", said(&out));
        let as_tool = [&["--caller", &id][..], &import].concat();
        // One waiting for the person is the person's alone.
        let out = piped(&h, &as_tool);
        assert_eq!(out.status.success(), accepted, "{}", said(&out));
        owner(&h, &import);
    }
}

/// A note leaves a floored inbox folder only for a folder held as high, whoever reads it: moved
/// into the open, or into the archive, it would be read by all. The person moves it where they say.
#[test]
fn a_tool_moves_no_floored_capture_out_from_under_its_floor() {
    let h = firm();
    h.put("0-inbox/clients/draft.md", "quokkadraft\n");
    h.put("0-inbox/clients/other.md", "quokkaother\n");
    h.put("0-inbox/idea.md", "peonyidea\n");
    h.run(&["index"]);
    set(&h, "0-inbox/clients");
    let id = connected(&h, brain_note::floor::Tier::Commercial);
    let tool = |args: &[&str]| piped(&h, &[&["--caller", &id, "inbox"][..], args].concat());
    let draft = "0-inbox/clients/draft.md";
    assert!(said(&tool(&[])).contains(draft));
    for args in [&["keep", draft, "--to", "permanent"][..], &["skip", draft]] {
        let out = tool(args);
        assert!(!out.status.success(), "{args:?}: {}", said(&out));
        assert!(h.vault.path().join(draft).is_file(), "{args:?}");
    }
    // One in the open goes where it is asked to, and a floored one into a folder held as high.
    assert!(
        tool(&["keep", "0-inbox/idea.md", "--to", "fleeting"])
            .status
            .success()
    );
    folder(&h, "3-permanent");
    set(&h, "3-permanent");
    let out = tool(&["keep", draft, "--to", "permanent"]);
    assert!(out.status.success(), "{}", said(&out));
    owner(
        &h,
        &["inbox", "keep", "0-inbox/clients/other.md", "--to", "maps"],
    );
}

/// What the person reported is told to no caller below them, not by its own report counting for
/// nothing either: each keeps the one it made.
#[test]
fn a_report_of_an_ask_the_person_reported_is_kept_as_the_callers_own() {
    let h = firm();
    let ask = "For ana: the spring catalogue.";
    h.run(&["room", "post", "--room", "lane-cy", "--as", "bo", ask]);
    let (id, _) = post(&h, "lane-cy", "spring");
    let report = report("lane-cy", &id, "ana");
    assert_eq!(owner(&h, &report), "unread ask 1\n");
    assert_eq!(shell(&h, &["unread-asks"]), "0 unread asks\n");
    for _ in 0..2 {
        shell(&h, &report);
        assert_eq!(shell(&h, &["unread-asks"]), "1 unread ask\n");
    }
    assert_eq!(owner(&h, &report), "unread ask 1\n");
    let listed = owner(&h, &["unread-asks"]);
    assert_eq!(listed.matches("reported (cli)").count(), 2, "{listed}");
}

/// What a tick could not do names rooms and asks, so only the person is told it.
#[test]
fn a_tick_says_what_went_wrong_to_the_person_alone() {
    let h = firm();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    h.put("rooms/slips-inbox", "a file where the room would be\n");
    let tick = ["--now", "2026-12-06T07:24:36Z", "unread-asks", "tick"];
    let out = piped(&h, &tick);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(said(&out), "the unread asks due now were raised\n");
    let out = person(&h, &tick, "");
    assert!(said(&out).contains("not posted"), "{}", said(&out));
}

/// A pass that finds no memory to read takes nothing for gone, but the copies it has still take
/// the floor the person put on their memory, its folder emptied or away.
#[test]
fn a_memory_floor_reaches_the_copies_of_a_followed_folder_with_nothing_to_read() {
    for away in [false, true] {
        let claude = Claude::new();
        let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
        let h = indexing(&[&secret]);
        follow(&h, &claude);
        assert!(found_below(&h, "quokkamemory", "-retainers-work"));
        set(&h, secret.to_str().unwrap());
        fs::remove_file(secret.join("fees.md")).unwrap();
        let projects = claude.projects();
        if away {
            fs::rename(&projects, projects.with_extension("away")).unwrap();
        }
        let out = person(&h, &["memory", "run"], "");
        assert!(!out.status.success(), "{}", said(&out));
        assert!(copied(&h, "-retainers-work", "fees.md"), "{away}");
        assert!(copy_floor(&h, "-retainers-work").is_some(), "{away}");
        assert!(!found_below(&h, "quokkamemory", "-retainers-work"));
    }
}

/// `brain import learning-loop` of `from` with the memories of `claude`, by the person.
fn learn(h: &Home, from: &Path, claude: &Claude) -> String {
    let (from, projects) = (from.to_str().unwrap(), claude.projects());
    let args = ["import", "learning-loop", "--no-ll-config", "--from", from];
    let memory = ["--memory", projects.to_str().unwrap()];
    owner(h, &[&args[..], &memory].concat())
}

/// A folder of the notes imported beside the memories is no project of theirs: its name floors
/// nothing, and what holds a project's memory back holds no note back.
#[test]
fn an_import_judges_only_the_memories_by_the_floors_of_their_projects() {
    let claude = Claude::new();
    // Its index alone: there is no memory in it to copy.
    let bare = claude.memory("-bare-work", "- [fees](fees.md): fees\n");
    let held = memory_fact(&claude, "-retainers-work", "quokkamemory");
    let h = indexing(&[&bare, &held]);
    set(&h, bare.to_str().unwrap());
    set(&h, held.to_str().unwrap());
    let copy = "working-memory/-retainers-work";
    folder(&h, copy);
    let out = floored(&h, &["set", copy, "--min-tier", "consumer"], copy);
    assert!(out.status.success(), "{}", said(&out));
    let from = tempfile::tempdir().unwrap();
    for rel in [
        "-bare-work/roses.md",
        "working-memory/-retainers-work/own.md",
    ] {
        let file = from.path().join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "Mondays.\n").unwrap();
    }
    let told = learn(&h, from.path(), &claude);
    assert!(h.vault.path().join("-bare-work/roses.md").is_file());
    assert_eq!(copy_floor(&h, "-bare-work"), None, "{told}");
    assert!(copied(&h, "-retainers-work", "own.md"), "{told}");
    assert!(!copied(&h, "-retainers-work", "fees.md"), "{told}");
}

/// Runs `search` until it holds at the gate it is given, once it has read the notes, revokes the
/// connected tool, and lets it finish.
fn revoked_during(h: &Home, id: &str, search: impl FnOnce(&Path) + Send) {
    let gate = h.home.path().join("searched");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    std::thread::scope(|s| {
        let running = s.spawn(|| search(&gate));
        while !waiting.exists() {
            assert!(!running.is_finished(), "the search met no gate");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
        assert!(store.revoke_caller(id).unwrap());
        fs::remove_file(&waiting).unwrap();
    });
}

/// A call answers as one asker from end to end: a tool revoked while its search runs has read as
/// itself, so the question and the call are kept as its own and not as anyone's.
#[test]
fn what_a_tool_revoked_during_its_call_asked_is_kept_as_its_own() {
    const GATE: &str = "BRAIN_TEST_SEARCHED_GATE";
    let h = firm();
    let id = connected(&h, brain_note::floor::Tier::Commercial);
    revoked_during(&h, &id, |gate| {
        let out = h
            .brain()
            .env(GATE, gate)
            .args(["--caller", &id, "search", "zebrafinch"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
    });
    assert_eq!(askers(&h), ["gap zebrafinch: commercial"]);

    let h = firm();
    let id = connected(&h, brain_note::floor::Tier::Commercial);
    revoked_during(&h, &id, |gate| {
        let env = [(GATE, gate.to_str().unwrap())];
        let mut m = Mcp::through(&h, "other", &env, &["--caller", &id]);
        let (reply, err) = m.text("search_my_brain", json!({"query": "zebrafinch"}));
        assert!(!err, "{reply}");
    });
    assert_eq!(askers(&h), ["gap zebrafinch: commercial"]);
    let calls = shell(&h, &["calls"]);
    assert!(!calls.contains("search_my_brain"), "{calls}");
    assert!(owner(&h, &["calls"]).contains("zebrafinch"));
}

/// A note the index names whose file is no longer there by that name answers as a name no note
/// has, and says no path that was not asked for.
#[test]
fn show_of_a_note_whose_file_is_gone_by_its_name_says_no_path() {
    let h = firm();
    fs::rename(
        h.vault.path().join("suppliers/roses.md"),
        h.vault.path().join("suppliers/ROSES.md"),
    )
    .unwrap();
    let asked = |target: &str| {
        let out = piped(&h, &["show", target]);
        assert!(!out.status.success(), "{target}: {}", said(&out));
        said(&out).replace(target, "TARGET")
    };
    assert_eq!(asked("roses"), asked("tulip"));
}

/// The count of misses is from no note, so a tool is told it with no index to read.
#[test]
fn a_caller_below_counts_miss_cases_with_no_index() {
    let h = firm();
    no_index(&h);
    let told = shell(&h, &["misses", "cases"]);
    assert!(told.starts_with("0 misses reported;"), "{told}");
}

/// The tutorial says brain is reading a memory only to who may read it.
#[test]
fn the_tutorial_tells_a_caller_below_nothing_of_a_floored_memory() {
    let claude = Claude::new();
    let h = Home::with_floors();
    h.init();
    h.run(&["index"]);
    let secret = memory_fact(&claude, "-retainers-work", "quokkamemory");
    configure(
        &h,
        &format!(
            "[session]\nindexes = {}\n[memory]\nprojects = {}",
            json!([&secret]),
            json!(claude.projects())
        ),
    );
    let mut m = unplaced(&h);
    let _writing =
        brain_platform::fs::Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    let mut told = || m.text("tutorial", json!({"step": 1})).0;
    assert!(told().contains("still reading"));
    set(&h, secret.to_str().unwrap());
    assert!(told().contains("holds no notes yet"));
    memory_fact(&claude, "-work-open", "peonymemory");
    assert!(told().contains("still reading"));
    // Its copies under a floor of their own are kept from the caller too.
    folder(&h, "working-memory");
    set(&h, "working-memory");
    assert!(told().contains("holds no notes yet"));
}

/// A path in the config that brain cannot compare is one folder to fix, not the end of status.
#[test]
fn status_names_a_memory_index_brain_cannot_compare_and_says_the_rest() {
    let h = firm();
    let beside = tempfile::tempdir_in(h.vault.path().parent().unwrap()).unwrap();
    let name = beside.path().file_name().unwrap().to_str().unwrap();
    let listed = format!("../{name}");
    configure(&h, &format!("[session]\nindexes = {}", json!([listed])));
    let line = floors_said(&h, true);
    assert!(
        line.contains(&listed) && line.contains("cannot be read"),
        "{line}"
    );
    let other = floors_said(&h, false);
    assert!(other.contains("not as you accepted them: 1;"), "{other}");
}

/// `accept` refuses a name the prompt could not show as one word, so `set` is offered.
#[test]
fn status_offers_set_for_a_floor_file_that_names_no_plain_word() {
    let claude = Claude::new();
    let memory = claude.memory("-desk", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&memory]);
    let file = "min_tier = \"consumer\"\nproviders = [\"one\\ntwo\"]\n";
    for (folder, id) in [(h.vault.path().join("suppliers"), "f1"), (memory, "f2")] {
        floor_file(&folder, &format!("id = \"{id}\"\n{file}"));
    }
    let said = floors_said(&h, true);
    assert_eq!(said.matches("is not one you accepted").count(), 2, "{said}");
    assert_eq!(said.matches("`brain floor set ").count(), 2, "{said}");
    assert!(!said.contains("brain floor accept"), "{said}");
}

/// A file too large to be a floor names no id for the new one to take.
#[test]
fn set_takes_no_id_from_a_floor_file_over_the_size_brain_reads() {
    let h = firm();
    let suppliers = h.vault.path().join("suppliers");
    let text = format!(
        "id = \"f1\"\nmin_tier = \"consumer\"\n#{}\n",
        "x".repeat(64 * 1024)
    );
    floor_file(&suppliers, &text);
    set(&h, "suppliers");
    let now = fs::read_to_string(suppliers.join(".brain-floor.toml")).unwrap();
    // Quoted whole: a new id is random and may hold those letters.
    assert!(
        now.contains("commercial") && !now.contains("\"f1\""),
        "{now}"
    );
}

#[test]
fn the_command_offered_for_a_folder_named_like_a_flag_runs() {
    let h = firm();
    folder(&h, "-retainers");
    floor_file(
        &h.vault.path().join("-retainers"),
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    let line = floors_said(&h, true);
    assert!(line.contains("`brain floor accept ./-retainers`"), "{line}");
    let out = floored(&h, &["accept", "./-retainers"], "-retainers");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(floors_said(&h, true), "");
}

/// The firm with a followed memory of its retainers work, its copy floored by the person.
fn following(claude: &Claude) -> (Home, std::path::PathBuf) {
    let fact = claude
        .memory("-retainers-work", "- [fees](fees.md): fees\n")
        .join("fees.md");
    fs::write(
        &fact,
        "---\nname: fees\ndescription: the fees are monthly\ntype: project\n---\n",
    )
    .unwrap();
    let h = firm();
    let projects = fact.ancestors().nth(3).unwrap().to_str().unwrap();
    let out = person(&h, &["memory", "follow", projects], "");
    assert!(out.status.success(), "{}", said(&out));
    set(&h, "working-memory/-retainers-work");
    (h, fact)
}

#[test]
fn status_counts_copies_behind_or_archived_to_the_person_alone() {
    let claude = Claude::new();
    let (h, fact) = following(&claude);
    let counts = |out: Output| -> (Value, Value) {
        let status: Value = serde_json::from_slice(&out.stdout).unwrap();
        (
            status["behind_source"].clone(),
            status["memories_archived"].clone(),
        )
    };
    let args = ["status", "--json"];
    fs::write(&fact, "the fees are weekly\n").unwrap();
    assert_eq!(counts(person(&h, &args, "")), (json!(1), json!(0)));
    assert_eq!(counts(piped(&h, &args)), (Value::Null, Value::Null));
    assert!(said(&person(&h, &["status"], "")).contains("behind its source"));
    assert!(!said(&piped(&h, &["status"])).contains("behind its source"));
}

#[test]
fn how_the_last_window_failed_is_told_to_the_person_alone() {
    let h = firm();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: \"retainers\" is gone")
        .unwrap();
    for args in [&["share", "suppliers"][..], &["status"]] {
        let below = said(&piped(&h, args));
        assert!(
            below.contains("the last window did not work;") && !below.contains("retainers"),
            "{args:?}: {below}"
        );
        let all = said(&person(&h, args, ""));
        assert!(all.contains("\"retainers\" is gone"), "{args:?}: {all}");
    }
    // The share tool says the same once its ask goes through, which takes a daemon to leave it to
    // and a computer that can open a window.
    let lock = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::DAEMON_LOCK);
    let _daemon = Lock::acquire(&lock).unwrap();
    let mut m = Mcp::through(&h, "other", &[("BRAIN_TEST_DIALOG", "a-window")], &[]);
    m.text("room_list", json!({}));
    let (told, err) = m.text("share", json!({"folder": "suppliers"}));
    assert!(!err, "{told}");
    assert!(
        told.contains("the last window did not work;") && !told.contains("retainers"),
        "{told}"
    );
}

#[test]
fn a_memory_pass_tells_only_the_person_what_it_did() {
    let claude = Claude::new();
    let (h, fact) = following(&claude);
    // One is left, or the folder itself would be taken for lost.
    fs::copy(&fact, fact.with_file_name("hours.md")).unwrap();
    fs::remove_file(&fact).unwrap();
    // A source is only taken for gone when two passes in a row find it so.
    for _ in 0..2 {
        let out = piped(&h, &["memory", "run"]);
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(
            said(&out),
            "brain made a pass over your auto-memory; what it did is said only at your terminal\n"
        );
    }
    let copy = "_archive/working-memory/-retainers-work/fees.md";
    assert!(h.vault.path().join(copy).exists());
    let all = said(&person(&h, &["memory", "run"], ""));
    assert!(all.contains("copied"), "{all}");
}

#[test]
fn an_index_with_no_note_for_the_caller_is_not_called_empty() {
    let h = firm();
    set_whole(&h);
    let below = said(&piped(&h, &["status"]));
    assert!(below.contains("0 notes"), "{below}");
    assert!(!below.contains("the index is empty"), "{below}");
    let new = Home::with_floors();
    new.init();
    new.run(&["index"]);
    let all = said(&person(&new, &["status"], ""));
    assert!(all.contains("the index is empty"), "{all}");
}

/// The vault's floors hold over a memory index in a folder its walk passes over, so a looser floor
/// there is said to be held tighter, as for any folder.
#[test]
fn a_floor_on_a_memory_index_says_when_the_vault_holds_it_tighter() {
    let h = firm();
    for rel in ["retainers/.x/memory", "suppliers/.x/memory"] {
        h.put(
            &format!("{rel}/MEMORY.md"),
            "- [wombat](wombat.md): the merger\n",
        );
    }
    let root = h.vault.path().canonicalize().unwrap();
    let held = root.join("retainers/.x/memory");
    let free = root.join("suppliers/.x/memory");
    configure(&h, &format!("[session]\nindexes = {}", json!([held, free])));
    let (held, free) = (held.to_str().unwrap(), free.to_str().unwrap());
    let loosened = |path: &str| said(&floored(&h, &["set", path, "--min-tier", "consumer"], path));
    let told = loosened(held);
    assert!(
        told.contains("but commercial and above is in force"),
        "{told}"
    );
    assert!(!told.contains("is now"), "{told}");
    let told = said(&floored(&h, &["accept", held], held));
    assert!(
        told.contains("but commercial and above is in force"),
        "{told}"
    );
    let told = loosened(free);
    assert!(told.contains("is now consumer and above"), "{told}");
    assert!(!told.contains("in force"), "{told}");
}
