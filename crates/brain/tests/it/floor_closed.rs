//! What a closed floor says and does at the doors that need no connected tool, so these run on
//! every platform: a caller brain cannot place is below every floor. The vault is a law firm's,
//! `retainers/` floored at `commercial`, beside a florist's open `suppliers/`.

use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::{Value, json};

use super::Home;
use super::brief::Claude;
use super::hook::{plugin_on, step, stop};
use super::mcp::Mcp;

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
