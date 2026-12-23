//! The doors that hand a model a note, its path or a count of notes, held to the floor of the one
//! asking. The vault is a law firm's: `retainers/` is floored at `commercial`, `suppliers/` is
//! open. A caller below the floor is answered as if the folder held nothing.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::Home;
use super::brief::Claude;
use super::callers::{RETAINER, config_folder, firm, said, search, seat, typed};
use super::hook::{plugin_on, step};
use super::mcp::Mcp;

/// A caller and the config folder it was connected on, which it is presented from.
struct Seat {
    id: String,
    config: TempDir,
}

impl Seat {
    fn folder(&self) -> &str {
        self.config.path().to_str().unwrap()
    }

    /// Its server, behind a door that runs no session start hook.
    fn served(&self, h: &Home) -> Mcp {
        let env = [("CLAUDE_CONFIG_DIR", self.folder())];
        Mcp::through(h, "other", &env, &["--caller", &self.id])
    }
}

fn seated(h: &Home, tier: &str) -> Seat {
    let config = config_folder("doors");
    let id = seat(h, tier, config.path());
    Seat { id, config }
}

/// A consumer seat and a commercial one.
fn seats(h: &Home) -> (Seat, Seat) {
    (seated(h, "consumer"), seated(h, "commercial"))
}

/// What `args` prints for the person at a terminal, who reads everything.
fn person(h: &Home, args: &[&str]) -> String {
    let mut c = h.command();
    c.args(args);
    let out = typed(c, "");
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// What `args` does with no terminal, as `seat` where one is given: a tool's shell.
fn piped(h: &Home, seat: Option<&Seat>, args: &[&str]) -> Output {
    let mut c = h.command();
    if let Some(seat) = seat {
        c.env("CLAUDE_CONFIG_DIR", seat.folder())
            .args(["--caller", &seat.id]);
    }
    c.args(args);
    fed(c, "")
}

fn fed(mut command: Command, stdin: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// What `brain hook <args>` prints for `payload`, as `seat` where one is given.
fn hooked(h: &Home, seat: Option<&Seat>, args: &[&str], payload: &Value) -> String {
    let mut c = h.command();
    c.arg("hook");
    if let Some(seat) = seat {
        c.env("CLAUDE_CONFIG_DIR", seat.folder())
            .args(["--caller", &seat.id]);
    }
    c.args(args);
    let out = fed(c, &payload.to_string());
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn configure(h: &Home, tables: &str) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n{tables}\n")).unwrap();
}

/// The first id a reply fences.
fn id_in(reply: &str) -> String {
    let at = reply.find("<note id=\"").expect("a fenced note") + "<note id=\"".len();
    reply[at..at + 36].to_string()
}

/// `reply` with the id it was asked about made alike.
fn alike(reply: &str, id: &str) -> String {
    reply.replace(id, "ID")
}

#[test]
fn an_id_under_a_floor_answers_a_consumer_as_an_id_that_is_no_note() {
    let h = firm();
    let (low, high) = seats(&h);
    let (mut low_m, mut high_m) = (low.served(&h), high.served(&h));
    let floored = id_in(&search(&mut high_m, RETAINER));
    let random = uuid::Uuid::new_v4().to_string();
    let asks = |id: &str| -> Vec<(&'static str, Value)> {
        vec![
            (
                "correct",
                json!({"target": id, "correction": "the fee moved"}),
            ),
            ("confirm", json!({"target": id})),
            (
                "report_miss",
                json!({"kind": "missing", "query": "the fee", "expected": "the fee",
                       "truth": "monthly", "source": id}),
            ),
        ]
    };
    for ((tool, hidden), (_, missing)) in asks(&floored).into_iter().zip(asks(&random)) {
        let a = low_m.text(tool, hidden);
        let b = low_m.text(tool, missing);
        assert_eq!(alike(&a.0, &floored), alike(&b.0, &random), "{tool}");
        assert_eq!(a.1, b.1, "{tool}");
    }
    let a = said(&piped(&h, Some(&low), &["show", &floored]));
    let b = said(&piped(&h, Some(&low), &["show", &random]));
    assert_eq!(alike(&a, &floored), alike(&b, &random));
    // The controls: the seat that meets the floor, and the person, are answered from the note.
    assert!(person(&h, &["show", &floored]).contains(RETAINER));
    let (text, err) = high_m.text(
        "correct",
        json!({"target": floored, "correction": "the fee moved"}),
    );
    assert!(!err && text.contains("Saved the correction"), "{text}");
}

/// `brain confirm` and MCP `confirm`, and a note named by its title or by its path without `.md`:
/// a caller below the floor is answered as for a name no note has, is listed no floored note as
/// near or as sharing the name, and confirms nothing.
#[test]
fn a_floored_note_named_any_way_is_no_note_to_a_caller_below_it() {
    let h = firm();
    let (low, high) = seats(&h);
    let (mut low_m, mut high_m) = (low.served(&h), high.served(&h));
    let floored = id_in(&search(&mut high_m, RETAINER));
    let fees = h.vault.path().join("retainers/fees.md");
    let before = fs::read_to_string(&fees).unwrap();
    let random = uuid::Uuid::new_v4().to_string();
    let names = [
        (floored.as_str(), random.as_str()),
        ("retainers/fees.md", "retainers/dues.md"),
        ("retainers/fees", "retainers/dues"),
        ("Fees", "Dues"),
    ];
    for (hidden, missing) in names {
        for cmd in ["confirm", "show"] {
            let a = said(&piped(&h, Some(&low), &[cmd, hidden]));
            let b = said(&piped(&h, Some(&low), &[cmd, missing]));
            assert_eq!(
                a.replace(hidden, "NAME"),
                b.replace(missing, "NAME"),
                "{cmd}"
            );
            assert!(!a.contains("fees.md") || hidden.contains("fees.md"), "{a}");
        }
        // MCP `confirm` resolves a name as the command does: a floored note by its title or bare
        // path is a name no note has, and is not confirmed.
        let a = low_m.text("confirm", json!({"target": hidden}));
        let b = low_m.text("confirm", json!({"target": missing}));
        assert_eq!(a.0.replace(hidden, "NAME"), b.0.replace(missing, "NAME"));
        assert_eq!(a.1, b.1);
        let a = low_m.text("correct", json!({"target": hidden, "correction": "moved"}));
        let b = low_m.text("correct", json!({"target": missing, "correction": "moved"}));
        assert_eq!(a.0.replace(hidden, "NAME"), b.0.replace(missing, "NAME"));
        assert_eq!(a.1, b.1);
    }
    assert_eq!(fs::read_to_string(&fees).unwrap(), before);
    // The controls: the seat that meets the floor confirms it by its title.
    let out = piped(&h, Some(&high), &["confirm", "Fees"]);
    assert!(
        said(&out).contains("Confirmed: retainers/fees.md"),
        "{}",
        said(&out)
    );
    assert_ne!(fs::read_to_string(&fees).unwrap(), before);
}

#[test]
fn share_of_a_floored_folder_is_refused_and_a_caller_below_hears_of_a_missing_one() {
    let h = firm();
    let (low, high) = seats(&h);
    let (mut low_m, mut high_m) = (low.served(&h), high.served(&h));
    // The first call carries the brief, so it is spent before replies are compared.
    for m in [&mut low_m, &mut high_m] {
        m.text("room_list", json!({}));
    }
    // A caller that meets the floor is told it is never shared; an open folder is not told so.
    let (text, err) = high_m.text("share", json!({"folder": "retainers"}));
    assert!(err && text.contains("never shared"), "{text}");
    let (text, _) = high_m.text("share", json!({"folder": "suppliers"}));
    assert!(!text.contains("never shared"), "{text}");
    // A caller below it hears what a folder that is not there would get.
    let a = low_m.text("share", json!({"folder": "retainers"}));
    let b = low_m.text("share", json!({"folder": "clients"}));
    assert!(a.1 && b.1, "{a:?} {b:?}");
    assert_eq!(a.0.replace("retainers", "X"), b.0.replace("clients", "X"));
    // So does a tool's shell with no caller, and a seat's.
    for seat in [None, Some(&low)] {
        let ask = |folder: &str| said(&piped(&h, seat, &["share", folder]));
        assert_eq!(
            ask("retainers").replace("retainers", "X"),
            ask("clients").replace("clients", "X")
        );
    }
    // The person is told why.
    let mut c = h.command();
    c.args(["share", "retainers"]);
    let out = typed(c, "");
    assert!(said(&out).contains("never shared"), "{}", said(&out));
}

/// The firm with a due date on each folder's note, a floored note told of and deleted, and an
/// open one too.
fn dated() -> Home {
    let h = firm();
    h.put(
        "retainers/renewal.md",
        "---\nowner: riley\nreview: 2020-01-01\n---\nx\n",
    );
    h.put(
        "suppliers/invoice.md",
        "---\nowner: riley\nreview: 2020-01-01\n---\ny\n",
    );
    let told = "---\nowner: riley\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nz\n";
    h.put("retainers/gate.md", told);
    h.put("suppliers/gate-code.md", told);
    h.run(&["index"]);
    fs::remove_file(h.vault.path().join("retainers/gate.md")).unwrap();
    fs::remove_file(h.vault.path().join("suppliers/gate-code.md")).unwrap();
    h.run(&["index"]);
    h.run(&["index"]);
    h
}

#[test]
fn due_and_lost_name_a_floored_note_only_to_a_caller_that_meets_its_floor() {
    let h = dated();
    let (low, high) = seats(&h);
    let reads = |seat: &Seat| -> Vec<String> {
        let mut m = seat.served(&h);
        m.text("room_list", json!({}));
        let (due, err) = m.text("due", json!({}));
        assert!(!err, "{due}");
        let cli = said(&piped(&h, Some(seat), &["due"]));
        let status = said(&piped(&h, Some(seat), &["status"]));
        vec![due, cli, status]
    };
    for (at, text) in reads(&low).into_iter().enumerate() {
        assert!(text.contains("suppliers/gate-code.md"), "{at}: {text}");
        assert!(!text.contains("retainers"), "{at}: {text}");
    }
    for (at, text) in reads(&high).into_iter().enumerate() {
        assert!(text.contains("retainers/gate.md"), "{at}: {text}");
    }
    let all = person(&h, &["due"]);
    assert!(
        all.contains("retainers/renewal.md") && all.contains("retainers/gate.md"),
        "{all}"
    );
}

#[test]
fn status_counts_only_the_notes_the_asker_may_read() {
    let h = firm();
    let (low, high) = seats(&h);
    let notes = |out: &str| serde_json::from_str::<Value>(out).unwrap()["notes"].clone();
    let count = |seat: &Seat| {
        notes(&String::from_utf8_lossy(
            &piped(&h, Some(seat), &["status", "--json"]).stdout,
        ))
    };
    assert_eq!(count(&low), 1);
    assert_eq!(count(&high), 2);
    assert_eq!(notes(&person(&h, &["status", "--json"])), 2);
}

#[test]
fn a_session_starts_with_the_due_notes_of_who_starts_it() {
    let h = dated();
    let (low, high) = seats(&h);
    let meets = started(&h, &high);
    assert!(meets.contains("retainers/renewal.md"), "{meets}");
    let below = started(&h, &low);
    assert!(below.contains("suppliers/invoice.md"), "{below}");
    assert!(!below.contains("retainers"), "{below}");
    let payload = json!({ "session_id": "s-1", "cwd": h.vault.path() });
    let nobody = hooked(&h, None, &["session-start"], &payload);
    assert!(nobody.contains("suppliers/invoice.md"), "{nobody}");
    assert!(!nobody.contains("retainers"), "{nobody}");
}

#[test]
fn a_first_call_brief_lists_the_due_notes_of_who_calls() {
    let h = dated();
    let (low, high) = seats(&h);
    let first = |seat: &Seat| seat.served(&h).text("room_list", json!({})).0;
    let meets = first(&high);
    assert!(meets.contains("retainers/renewal.md"), "{meets}");
    let below = first(&low);
    assert!(below.contains("suppliers/invoice.md"), "{below}");
    assert!(!below.contains("retainers"), "{below}");
}

/// The firm with the memory folders `folders` shown at each session start.
fn indexing(folders: &[&Path]) -> Home {
    let h = firm();
    let list: Vec<String> = folders.iter().map(|p| json!(p).to_string()).collect();
    configure(&h, &format!("[session]\nindexes = [{}]", list.join(", ")));
    h
}

/// `brain floor <args>` as the person, who types `yes` and `label`.
fn floored(h: &Home, args: &[&str], label: &str) -> Output {
    let mut c = h.command();
    c.arg("floor").args(args);
    typed(c, &format!("yes {label}\n"))
}

/// What a session of `seat` starts with.
fn started(h: &Home, seat: &Seat) -> String {
    let payload = json!({ "session_id": "s-1", "cwd": h.vault.path() });
    hooked(h, Some(seat), &["session-start"], &payload)
}

#[test]
fn a_memory_index_goes_only_to_a_caller_that_meets_its_floor() {
    let claude = Claude::new();
    let secret = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let open = claude.memory("-open", "- [hours](hours.md): nine to five\n");
    let h = indexing(&[&secret, &open]);
    let (low, high) = seats(&h);
    let path = secret.to_str().unwrap();
    let out = floored(&h, &["set", path, "--min-tier", "commercial"], path);
    assert!(out.status.success(), "{}", said(&out));
    assert!(started(&h, &high).contains("wombat"));
    let below = started(&h, &low);
    assert!(below.contains("nine to five"), "{below}");
    assert!(!below.contains("wombat"), "{below}");
    let first = |seat: &Seat| seat.served(&h).text("room_list", json!({})).0;
    assert!(first(&high).contains("wombat"));
    assert!(!first(&low).contains("wombat"));
}

#[test]
fn a_memory_floor_deleted_or_loosened_opens_nothing_until_the_person_accepts_it() {
    let claude = Claude::new();
    let secret = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&secret]);
    let (low, high) = seats(&h);
    let path = secret.to_str().unwrap();
    let out = floored(&h, &["set", path, "--min-tier", "commercial"], path);
    assert!(out.status.success(), "{}", said(&out));
    let file = secret.join(".brain-floor.toml");
    let was = fs::read_to_string(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert!(!started(&h, &low).contains("wombat"), "deleted");
    assert!(
        started(&h, &high).contains("wombat"),
        "deleted, the record holds"
    );
    fs::write(&file, was.replace("commercial", "consumer")).unwrap();
    assert!(!started(&h, &low).contains("wombat"), "loosened");
    // Changed and not accepted, the file reads as the person's alone, and no hook is the person.
    assert!(!started(&h, &high).contains("wombat"), "unaccepted");
    let out = floored(&h, &["accept", path], path);
    assert!(out.status.success(), "{}", said(&out));
    assert!(started(&h, &low).contains("wombat"), "accepted");
}

#[test]
fn a_memory_floor_file_brain_never_accepted_closes_its_index_to_every_caller() {
    let claude = Claude::new();
    let synced = claude.memory("-synced", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&synced]);
    let (low, high) = seats(&h);
    assert!(started(&h, &low).contains("wombat"));
    fs::write(
        synced.join(".brain-floor.toml"),
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    )
    .unwrap();
    for seat in [&low, &high] {
        assert!(!started(&h, seat).contains("wombat"));
    }
}

#[test]
fn with_no_record_to_read_it_by_no_memory_index_goes_to_a_caller() {
    let claude = Claude::new();
    let deleted = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&deleted]);
    let (low, _) = seats(&h);
    let path = deleted.to_str().unwrap();
    let out = floored(&h, &["set", path, "--min-tier", "commercial"], path);
    assert!(out.status.success(), "{}", said(&out));
    fs::remove_file(deleted.join(".brain-floor.toml")).unwrap();
    fs::remove_file(h.store_db()).unwrap();
    let below = started(&h, &low);
    assert!(!below.contains("wombat"), "{below}");
}

#[test]
fn a_memory_floor_set_again_changes_it_and_names_no_copy() {
    let claude = Claude::new();
    let secret = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&secret]);
    let (low, _) = seats(&h);
    let path = secret.to_str().unwrap();
    let set = |tier: &str| {
        let out = floored(&h, &["set", path, "--min-tier", tier], path);
        assert!(out.status.success(), "{}", said(&out));
        said(&out)
    };
    set("commercial");
    let again = set("consumer");
    assert!(!again.contains("copies of its floor file"), "{again}");
    assert!(started(&h, &low).contains("wombat"));
}

#[test]
fn a_memory_folder_holding_another_folders_floor_id_changes_no_floor_but_its_own() {
    let claude = Claude::new();
    let first = claude.memory("-first", "- [wombat](wombat.md): the merger\n");
    let second = claude.memory("-second", "- [numbat](numbat.md): the sale\n");
    let h = indexing(&[&first, &second]);
    let (low, _) = seats(&h);
    let (a, b) = (first.to_str().unwrap(), second.to_str().unwrap());
    let out = floored(&h, &["set", a, "--min-tier", "commercial"], a);
    assert!(out.status.success(), "{}", said(&out));
    let file = fs::read_to_string(first.join(".brain-floor.toml")).unwrap();
    fs::write(
        second.join(".brain-floor.toml"),
        file.replace("commercial", "consumer"),
    )
    .unwrap();
    // Refused before the person is asked.
    let out = floored(&h, &["accept", b], b);
    assert!(!out.status.success());
    assert!(said(&out).contains("holds the id of"), "{}", said(&out));
    assert!(!said(&out).contains("Type `yes"), "{}", said(&out));
    let out = floored(&h, &["set", b, "--min-tier", "consumer"], b);
    assert!(out.status.success(), "{}", said(&out));
    let below = started(&h, &low);
    assert!(below.contains("numbat"), "{below}");
    assert!(!below.contains("wombat"), "{below}");
}

#[test]
fn a_floor_is_set_on_no_folder_outside_the_vault_that_holds_no_memory_index() {
    let claude = Claude::new();
    let listed = claude.memory("-listed", "- a\n");
    let other = claude.memory("-other", "- b\n");
    let gone = listed.with_file_name("gone");
    let h = indexing(&[&listed, &gone]);
    for folder in [&other, &gone] {
        let path = folder.to_str().unwrap();
        let out = floored(&h, &["set", path, "--min-tier", "commercial"], path);
        assert!(!out.status.success(), "{path}");
        assert!(said(&out).contains("inside your notes"), "{}", said(&out));
    }
}

#[test]
fn a_memory_index_inside_the_vault_is_held_to_the_floor_of_its_folder() {
    let h = firm();
    let memory = h.vault.path().join("retainers/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(
        memory.join("MEMORY.md"),
        "- [wombat](wombat.md): the merger\n",
    )
    .unwrap();
    let list = json!([memory]).to_string();
    configure(&h, &format!("[session]\nindexes = {list}"));
    let (low, high) = seats(&h);
    assert!(started(&h, &high).contains("wombat"));
    let below = started(&h, &low);
    assert!(!below.contains("wombat"), "{below}");
    // With no record of what is floored, it goes to no one.
    fs::remove_file(
        h.home
            .path()
            .join("data")
            .join(brain_index::files::BRAIN_MADE),
    )
    .unwrap();
    let unread = started(&h, &high);
    assert!(!unread.contains("wombat"), "{unread}");
}

/// The person lists the index through a link to the vault: it is the vault's folder all the
/// same, set by the vault's name for it and held to the vault's floors.
#[test]
fn a_memory_index_listed_through_a_link_into_the_vault_is_held_to_the_floor_of_its_folder() {
    let h = firm();
    let memory = h.vault.path().join("suppliers/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(
        memory.join("MEMORY.md"),
        "- [wombat](wombat.md): the merger\n",
    )
    .unwrap();
    let alias = tempfile::tempdir().unwrap();
    let notes = alias.path().join("notes");
    std::os::unix::fs::symlink(h.vault.path(), &notes).unwrap();
    let listed = notes.join("suppliers/memory");
    configure(&h, &format!("[session]\nindexes = {}", json!([listed])));
    let (low, high) = seats(&h);
    let path = listed.to_str().unwrap();
    let args = ["set", path, "--min-tier", "commercial"];
    let out = floored(&h, &args, "suppliers/memory");
    assert!(out.status.success(), "{}", said(&out));
    assert!(started(&h, &high).contains("wombat"));
    let below = started(&h, &low);
    assert!(!below.contains("wombat"), "{below}");
}

/// What a Claude Code `post-write` says to `seat` of a note written at `rel`.
fn wrote(h: &Home, seat: &Seat, rel: &str) -> String {
    h.put(rel, &dirty());
    hooked(h, Some(seat), &["post-write"], &write_of(h, rel))
}

/// The payload of a `Write` that made the note at `rel`.
fn write_of(h: &Home, rel: &str) -> Value {
    json!({
        "tool_name": "Write",
        "tool_input": { "file_path": h.vault.path().join(rel) },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    })
}

/// A note the dash guard has something to say of.
fn dirty() -> String {
    format!("---\nowner: riley\n---\nThe {RETAINER} \u{2014} is paid monthly.\n")
}

fn guarded() -> Home {
    let h = firm();
    configure(&h, "[guards]\ndashes = true");
    h
}

#[test]
fn a_write_is_quoted_only_to_a_caller_that_meets_the_floor_of_its_path() {
    let h = guarded();
    let (low, high) = seats(&h);
    let meets = wrote(&h, &high, "retainers/memo.md");
    assert!(meets.contains("retainers/memo.md"), "{meets}");
    assert_eq!(wrote(&h, &low, "retainers/memo.md"), "");
    // Nor to a hook that names no caller: a hook is never the person.
    let nobody = hooked(
        &h,
        None,
        &["post-write"],
        &write_of(&h, "retainers/memo.md"),
    );
    assert_eq!(nobody, "");
    let open = wrote(&h, &low, "suppliers/memo.md");
    assert!(open.contains("suppliers/memo.md"), "{open}");
}

/// Antigravity's `post-write` for `seat` of a note written at `rel`.
fn staged_by(h: &Home, seat: &Seat, rel: &str) {
    h.put(rel, &dirty());
    let args = json!({"Path": h.vault.path().join(rel), "Content": dirty(), "Append": false});
    let payload = json!({
        "conversationId": "conv-a",
        "hookEventName": "PostToolUse",
        "error": "",
        "toolCall": {"name": "write_file", "args": args},
    });
    let args = ["--door", "antigravity", "post-write"];
    assert_eq!(hooked(h, Some(seat), &args, &payload), "{}\n");
}

/// What the next Antigravity step of `seat` says.
fn next(h: &Home, seat: &Seat) -> String {
    let step: Value = serde_json::from_str(&step("conv-a", 1)).unwrap();
    hooked(h, Some(seat), &["--door", "antigravity", "prompt"], &step)
}

fn waiting(h: &Home) -> usize {
    fs::read_dir(h.home.path().join("data/push")).map_or(0, |d| {
        d.flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".post-write."))
            .count()
    })
}

#[test]
fn an_antigravity_write_under_a_floor_is_neither_staged_nor_said_to_a_caller_below_it() {
    let h = guarded();
    plugin_on(&h);
    let (low, high) = seats(&h);
    staged_by(&h, &low, "retainers/memo.md");
    assert_eq!(waiting(&h), 0);
    staged_by(&h, &high, "retainers/memo.md");
    assert_eq!(waiting(&h), 1);
    // Staged by one who meets the floor, it is still not said to a step of one who does not.
    let below = next(&h, &low);
    assert!(!below.contains("memo"), "{below}");
    staged_by(&h, &high, "retainers/memo.md");
    let meets = next(&h, &high);
    assert!(meets.contains("retainers/memo.md"), "{meets}");
}

#[test]
fn a_write_is_not_quoted_while_brain_cannot_say_what_is_floored() {
    let h = guarded();
    let (low, _) = seats(&h);
    assert!(wrote(&h, &low, "suppliers/memo.md").contains("memo"));
    // A restored or synced vault: no pass has read its floors into this record.
    fs::remove_file(
        h.home
            .path()
            .join("data")
            .join(brain_index::files::BRAIN_MADE),
    )
    .unwrap();
    assert_eq!(wrote(&h, &low, "suppliers/memo.md"), "");
}

#[test]
fn a_write_into_a_vault_the_index_does_not_hold_is_not_quoted() {
    let h = guarded();
    let (low, _) = seats(&h);
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    // Canonical, as `brain init` wrote it.
    let was = h.vault.path().canonicalize().unwrap();
    let config = config.replace(was.to_str().unwrap(), other.to_str().unwrap());
    assert!(config.contains(other.to_str().unwrap()), "{config}");
    fs::write(&path, config).unwrap();
    let memory = other.join("memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(
        memory.join("MEMORY.md"),
        "- [wombat](wombat.md): the merger\n",
    )
    .unwrap();
    let list = json!([memory]).to_string();
    configure(&h, &format!("[session]\nindexes = {list}"));
    let start = started(&h, &low);
    assert!(!start.contains("wombat"), "{start}");
    let shared = said(&piped(&h, Some(&low), &["share", "memory"]));
    assert!(
        shared.contains("another vault") || shared.contains("holds"),
        "{shared}"
    );
    let note = other.join("memo.md");
    fs::write(&note, dirty()).unwrap();
    let payload = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": note },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    });
    assert_eq!(hooked(&h, Some(&low), &["post-write"], &payload), "");
}

/// The lists a command reads out, as a seat below a floor and one that meets it get them: each
/// counts and shows what was asked at its own tier or below.
#[test]
fn a_seat_counts_and_shows_what_its_floors_let_it_read() {
    let h = firm();
    h.put("0-inbox/clients/draft.md", "quokkadraft\n");
    h.run(&["index"]);
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        "0-inbox/clients",
        "--min-tier",
        "commercial",
    ]);
    let out = typed(set, "yes 0-inbox/clients\n");
    assert!(out.status.success(), "{}", said(&out));
    h.share(Some("retainers"));
    let (low, high) = seats(&h);
    let (mut low_m, mut high_m) = (low.served(&h), high.served(&h));
    search(&mut low_m, "zebrafinch");
    search(&mut high_m, "alpacawidget");
    let (reply, err) = high_m.text(
        "report_miss",
        json!({"kind": "missing", "query": "the fee", "expected": "the fee",
               "truth": "monthly", "source": "retainers/fees.md"}),
    );
    assert!(!err, "{reply}");
    let read = |seat: &Seat, args: &[&str]| said(&piped(&h, Some(seat), args));
    let counted =
        |seat: &Seat, args: &[&str]| -> Value { serde_json::from_str(&read(seat, args)).unwrap() };
    // The newest calls it may read, however many newer ones it may not.
    assert_eq!(
        counted(&low, &["calls", "--last", "1", "--json"]),
        json!({"calls": {"search_my_brain": 1}})
    );
    assert_eq!(counted(&low, &["gaps", "--json"])["open"], 1);
    assert_eq!(counted(&high, &["gaps", "--json"])["open"], 2);
    assert_eq!(read(&low, &["misses"]), "0 misses reported\n");
    assert_eq!(read(&high, &["misses"]), "1 miss reported\n");
    h.put(
        "suppliers/words.md",
        "The zebrafinch and the alpacawidget.\n",
    );
    h.run(&["index"]);
    assert_eq!(counted(&low, &["gaps", "--json"])["filled_last_30_days"], 1);
    assert_eq!(
        counted(&high, &["gaps", "--json"])["filled_last_30_days"],
        2
    );
    for (seat, meets) in [(&low, false), (&high, true)] {
        let shown = read(seat, &["show", "retainers/fees.md"]);
        assert_eq!(shown.contains(RETAINER), meets, "{shown}");
        let inbox = read(seat, &["inbox"]);
        assert_eq!(inbox.contains("draft.md"), meets, "{inbox}");
        let status = read(seat, &["status"]);
        assert_eq!(status.contains("retainers"), meets, "{status}");
    }
}

#[test]
fn a_seat_that_meets_the_floor_of_the_client_list_or_the_hours_reads_it() {
    let h = firm();
    configure(
        &h,
        "[floors.clients]\nmin_tier = \"commercial\"\n\n[floors.hours]\nmin_tier = \"commercial\"",
    );
    let (low, high) = seats(&h);
    for (tool, action) in [("clients", "list"), ("hours", "week")] {
        for (seat, meets) in [(&low, false), (&high, true)] {
            let (reply, err) = seat.served(&h).text(tool, json!({"action": action}));
            assert_eq!(!err, meets, "{reply}");
            let out = piped(&h, Some(seat), &[tool]);
            assert_eq!(out.status.success(), meets, "{}", said(&out));
        }
    }
}

/// What reaches all of the notes at once is for a caller that meets every floor on them.
#[test]
fn a_seat_that_meets_every_floor_imports_and_one_below_does_not() {
    let h = firm();
    let (low, high) = seats(&h);
    let args = [
        "import",
        "clear-review-dates",
        "--imported-on",
        "2026-04-02",
    ];
    let out = piped(&h, Some(&low), &args);
    assert!(!out.status.success(), "{}", said(&out));
    let out = piped(&h, Some(&high), &args);
    assert!(out.status.success(), "{}", said(&out));
}

/// The vault walk passes over dot and underscore folders, so no pass sees a floor file in one: a
/// memory index there has a floor of its own, as one outside the vault has.
#[test]
fn a_memory_index_in_a_folder_the_vault_walk_passes_over_has_a_floor_of_its_own() {
    for rel in [".claude/memory", "_memory", "suppliers/_desk/memory"] {
        let h = firm();
        h.put(
            &format!("{rel}/MEMORY.md"),
            "- [wombat](wombat.md): the merger\n",
        );
        let memory = h.vault.path().canonicalize().unwrap().join(rel);
        let path = memory.to_str().unwrap();
        configure(&h, &format!("[session]\nindexes = {}", json!([memory])));
        let (low, high) = seats(&h);
        let floors = || person(&h, &["status"]);
        assert!(started(&h, &low).contains("wombat"), "{rel}");
        // A file no one accepted closes it to every caller, and status names it.
        let file = memory.join(".brain-floor.toml");
        let text = "id = \"f9\"\nmin_tier = \"commercial\"\n";
        fs::write(&file, text).unwrap();
        for seat in [&low, &high] {
            assert!(!started(&h, seat).contains("wombat"), "{rel}: unaccepted");
        }
        assert!(floors().contains("is not one you accepted"), "{rel}");
        let out = floored(&h, &["accept", path], path);
        assert!(out.status.success(), "{rel}: {}", said(&out));
        assert!(!floors().contains("floor of"), "{rel}: {}", floors());
        assert!(!started(&h, &low).contains("wombat"), "{rel}: accepted");
        assert!(started(&h, &high).contains("wombat"), "{rel}: accepted");
        // A later edit opens nothing.
        fs::write(&file, text.replace("commercial", "consumer")).unwrap();
        assert!(!started(&h, &low).contains("wombat"), "{rel}: loosened");
        assert!(floors().contains("differs from the one"), "{rel}");
        // Set by the name it has in the vault, it is the same folder.
        let out = floored(&h, &["set", rel, "--min-tier", "consumer"], path);
        assert!(out.status.success(), "{rel}: {}", said(&out));
        assert!(started(&h, &low).contains("wombat"), "{rel}: set");
        assert!(!floors().contains("floor of"), "{rel}: {}", floors());
    }
}

#[test]
fn a_memory_index_the_walk_passes_over_is_still_held_to_the_vaults_own_floor() {
    let h = firm();
    h.put("_memory/MEMORY.md", "- [wombat](wombat.md): the merger\n");
    let memory = h.vault.path().canonicalize().unwrap().join("_memory");
    configure(&h, &format!("[session]\nindexes = {}", json!([memory])));
    let (low, high) = seats(&h);
    let out = floored(&h, &["set", ".", "--min-tier", "commercial"], ".");
    assert!(out.status.success(), "{}", said(&out));
    assert!(!started(&h, &low).contains("wombat"));
    assert!(started(&h, &high).contains("wombat"));
}

#[test]
fn a_memory_index_is_named_through_a_link_or_in_another_case() {
    let claude = Claude::new();
    let listed = claude.memory("-Matters", "- [wombat](wombat.md): the merger\n");
    let h = indexing(&[&listed]);
    let path = listed.to_str().unwrap();
    let alias = tempfile::tempdir().unwrap();
    let link = alias.path().join("matters");
    std::os::unix::fs::symlink(&listed, &link).unwrap();
    let cased = path.replace("-Matters", "-MATTERS");
    for typed in [link.to_str().unwrap(), &cased] {
        let out = floored(&h, &["set", typed, "--min-tier", "commercial"], path);
        assert!(out.status.success(), "{}", said(&out));
        fs::remove_file(listed.join(".brain-floor.toml")).unwrap();
    }
}

/// The list holds what was asked of brain by every tool, under any floor: a tool is told how many
/// calls it may read of each, and no word of one.
#[test]
fn the_words_of_the_calls_list_are_told_to_the_person_alone() {
    let h = firm();
    let (low, high) = seats(&h);
    let mut m = high.served(&h);
    m.text("search_my_brain", json!({"query": "retainer wombat"}));
    // A record is written after its reply.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !person(&h, &["calls", "--json"]).contains("wombat") {
        assert!(std::time::Instant::now() < until, "no call was written");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for seat in [None, Some(&low), Some(&high)] {
        for args in [&["calls"][..], &["calls", "--json"]] {
            let out = piped(&h, seat, args);
            assert!(out.status.success(), "{}", said(&out));
            assert!(!said(&out).contains("wombat"), "{}", said(&out));
            let meets = seat.is_some_and(|seat| seat.id == high.id);
            assert_eq!(
                said(&out).contains("search_my_brain"),
                meets,
                "{}",
                said(&out)
            );
        }
    }
}
