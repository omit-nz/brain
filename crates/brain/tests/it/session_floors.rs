//! Past sessions under a floor. A floor reaches a session by the folder of sessions its file was
//! read under (the seat's own, or a default one) and by the folder it was held in. The vault is
//! a law firm's: a Team seat keeps its sessions in a root of its own, floored at `commercial`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::json;

use super::Home;
use super::callers::{
    config_folder, connect_claude, digest, firm, folder_of, registered, said, seat, server_of,
    typed,
};
use super::daemon::{Daemon, until};
use super::mcp::Mcp;
use super::sessions::{ago, projects, turn};

const TEAM_WORD: &str = "tenmoku";
const OPEN_WORD: &str = "celadon";

fn asked(word: &str) -> String {
    format!("where is the {word} glaze kept")
}

fn answered(word: &str) -> String {
    format!("The {word} glaze is kept on the top shelf of the kiln shed.")
}

/// A session file of one exchange about `word`, held in `cwd`, under `root`, last changed an hour
/// ago.
fn kept(root: &Path, name: &str, cwd: &str, word: &str) {
    let file = root.join("-work").join(format!("{name}.jsonl"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        turn(name, name, cwd, ago(3_600), &asked(word), &answered(word)),
    )
    .unwrap();
    let hour: std::time::SystemTime = ago(3_600).into();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(hour)
        .unwrap();
}

/// `floor set` at a terminal, the person typing the folder back.
fn floor_code(h: &Home, folder: &Path, tier: &str) -> std::process::Output {
    let mut set = h.command();
    set.args(["floor", "set", "--code", "--min-tier", tier])
        .arg(folder);
    typed(set, &format!("yes {}\n", folder.display()))
}

/// The Team seat's own root, with a floor of `commercial` on it, and its seat.
struct Team {
    h: Home,
    root: PathBuf,
    commercial: String,
    consumer: String,
    _config: tempfile::TempDir,
    _other: tempfile::TempDir,
}

fn team() -> Team {
    let h = firm();
    let config = config_folder("team");
    let root = config.path().join("projects");
    fs::create_dir_all(&root).unwrap();
    let out = floor_code(&h, &root, "commercial");
    assert!(out.status.success(), "{}", said(&out));
    let (out, stub) = connect_claude(
        &h,
        config.path(),
        &["--tier", "commercial", "--sessions", root.to_str().unwrap()],
        "yes anthropic/commercial\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    let commercial = registered(&stub.path().join("calls"));
    let other = config_folder("own");
    let consumer = seat(&h, "consumer", other.path());
    Team {
        h,
        root,
        commercial,
        consumer,
        _config: config,
        _other: other,
    }
}

fn reading(h: &Home) {
    h.run(&["transcripts", "on"]);
    h.run(&["transcripts", "run"]);
}

fn serving(h: &Home, id: &str) -> Mcp {
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let folder = folder_of(h, id);
    let env = [
        ("ORT_DYLIB_PATH", ort.as_str()),
        ("CLAUDE_CONFIG_DIR", &folder),
    ];
    Mcp::spawn(h, &env, &["--caller", id])
}

fn search(m: &mut Mcp, query: &str) -> String {
    let (text, err) = m.text("search_my_brain", json!({"query": query}));
    assert!(!err, "{text}");
    text
}

/// `brain args` as the tool behind `id` runs it: no terminal.
fn as_caller(h: &Home, id: &str, args: &[&str]) -> String {
    let out = h
        .command()
        .env("BRAIN_CALLER", id)
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn an_exchange_under_a_floored_root_is_not_returned_or_counted_for_a_consumer_and_is_for_a_commercial_caller()
 {
    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    kept(&projects(&t.h), "s-own", "/work/own", OPEN_WORD);
    reading(&t.h);
    let mut consumer = serving(&t.h, &t.consumer);
    let mut commercial = serving(&t.h, &t.commercial);
    // The positive controls: the open session, and the floored one for the Team seat.
    assert!(search(&mut consumer, &asked(OPEN_WORD)).contains("<session id=\"s-own\""));
    let found = search(&mut commercial, &asked(TEAM_WORD));
    assert!(found.contains("<session id=\"s-team\""), "{found}");
    assert!(found.contains(TEAM_WORD), "{found}");
    // The consumer's reply names no byte of it.
    let found = search(&mut consumer, &asked(TEAM_WORD));
    assert!(
        !found.contains("s-team") && !found.contains(TEAM_WORD),
        "{found}"
    );
    // Nor is it counted.
    let counts = |id: &str| as_caller(&t.h, id, &["transcripts", "status"]);
    assert!(
        counts(&t.consumer).contains("1 exchange from 1 session"),
        "{}",
        counts(&t.consumer)
    );
    assert!(
        counts(&t.commercial).contains("2 exchanges from 2 sessions"),
        "{}",
        counts(&t.commercial)
    );
    assert!(
        t.h.run(&["transcripts", "status"])
            .contains("2 exchanges from 2 sessions")
    );
}

#[test]
fn a_floored_cwd_is_held_back_the_same_way() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    let out = floor_code(&h, &code, "commercial");
    assert!(out.status.success(), "{}", said(&out));
    let cwd = code.join("src");
    kept(&projects(&h), "s-code", cwd.to_str().unwrap(), TEAM_WORD);
    kept(&projects(&h), "s-own", "/work/own", OPEN_WORD);
    reading(&h);
    let commercial = seat(&h, "commercial", config_folder("cwd-com").path());
    let consumer = seat(&h, "consumer", config_folder("cwd-con").path());
    let mut consumer = serving(&h, &consumer);
    let mut commercial = serving(&h, &commercial);
    assert!(search(&mut commercial, &asked(TEAM_WORD)).contains("<session id=\"s-code\""));
    assert!(search(&mut consumer, &asked(OPEN_WORD)).contains("<session id=\"s-own\""));
    let found = search(&mut consumer, &asked(TEAM_WORD));
    assert!(
        !found.contains("s-code") && !found.contains(TEAM_WORD),
        "{found}"
    );
}

#[test]
fn a_session_held_in_a_floored_vault_folder_is_held_back() {
    let h = firm();
    let held = h.vault.path().join("retainers");
    kept(&projects(&h), "s-held", held.to_str().unwrap(), TEAM_WORD);
    kept(&projects(&h), "s-own", "/work/own", OPEN_WORD);
    reading(&h);
    let low = seat(&h, "consumer", config_folder("vf-con").path());
    let high = seat(&h, "commercial", config_folder("vf-com").path());
    // The positive controls, then the consumer: no hit and no count.
    assert!(as_caller(&h, &high, &["transcripts", "search", &asked(TEAM_WORD)]).contains("s-held"));
    assert!(as_caller(&h, &low, &["transcripts", "search", &asked(OPEN_WORD)]).contains("s-own"));
    let found = as_caller(&h, &low, &["transcripts", "search", &asked(TEAM_WORD)]);
    assert!(
        !found.contains("s-held") && !found.contains(TEAM_WORD),
        "{found}"
    );
    let counted = as_caller(&h, &low, &["transcripts", "status"]);
    assert!(counted.contains("1 exchange from 1 session"), "{counted}");
}

#[test]
fn a_profile_root_with_no_floor_stated_is_refused() {
    let h = firm();
    let config = config_folder("team-bare");
    let root = config.path().join("projects");
    fs::create_dir_all(&root).unwrap();
    let connect = |typed_in: &str| {
        connect_claude(
            &h,
            config.path(),
            &["--tier", "commercial", "--sessions", root.to_str().unwrap()],
            typed_in,
        )
    };
    // No floor on the root.
    let (out, stub) = connect("yes anthropic/commercial\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("floor"), "{}", said(&out));
    assert!(
        !stub.path().join("calls").exists(),
        "nothing was registered"
    );
    // A floor below the seat's own tier is not one that keeps a consumer out.
    let out = floor_code(&h, &root, "consumer");
    assert!(out.status.success(), "{}", said(&out));
    let (out, stub) = connect("yes anthropic/commercial\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!stub.path().join("calls").exists());
    // Nor is one on a folder the root is not in.
    let elsewhere = h.user.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let out = floor_code(&h, &elsewhere, "commercial");
    assert!(out.status.success(), "{}", said(&out));
    let (out, _) = connect("yes anthropic/commercial\n");
    assert!(!out.status.success(), "{}", said(&out));
    // At the seat's tier it is accepted, on the root or on the folder it is in.
    let out = floor_code(&h, config.path(), "commercial");
    assert!(out.status.success(), "{}", said(&out));
    let (out, stub) = connect("yes anthropic/commercial\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(stub.path().join("calls").exists());
}

#[test]
fn a_seats_root_is_read_only_while_the_seat_lives() {
    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    reading(&t.h);
    let found = |word: &str| t.h.run(&["transcripts", "search", &asked(word)]);
    assert!(found(TEAM_WORD).contains("s-team"));
    // A seat that is revoked is no seat: what it kept after is not read, and what was read stays
    // floored.
    t.h.run(&["callers", "revoke", &digest(&t.commercial)]);
    kept(&t.root, "s-later", "/work/team", "kintsugi");
    t.h.run(&["transcripts", "run"]);
    assert!(!found("kintsugi").contains("s-later"));
    let mut consumer = serving(&t.h, &t.consumer);
    assert!(!search(&mut consumer, &asked(TEAM_WORD)).contains("s-team"));
}

#[test]
fn transcripts_for_a_caller_name_and_count_only_what_it_may_read() {
    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    kept(&projects(&t.h), "s-own", "/work/own", OPEN_WORD);
    reading(&t.h);
    let root = t.root.display().to_string();
    let day = ago(3_600)
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
        .to_string();
    let args = |apply: bool| {
        let mut args = vec!["transcripts", "delete", "--from", &day, "--to", &day];
        if apply {
            args.push("--apply");
        }
        args.into_iter().map(str::to_string).collect::<Vec<_>>()
    };
    let run = |id: &str, args: &[String]| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        as_caller(&t.h, id, &args)
    };
    // The search of a consumer finds the open session and not the Team's.
    let search_of =
        |id: &str, word: &str| run(id, &["transcripts".into(), "search".into(), asked(word)]);
    assert!(search_of(&t.consumer, OPEN_WORD).contains("s-own"));
    assert!(!search_of(&t.consumer, TEAM_WORD).contains("s-team"));
    assert!(search_of(&t.commercial, TEAM_WORD).contains("s-team"));
    // What a delete would take is what the caller may read, and it names no folder it may not.
    let seen = run(&t.consumer, &args(false));
    assert!(seen.contains("1 exchange from 1 session"), "{seen}");
    assert!(!seen.contains("s-team") && !seen.contains(&root), "{seen}");
    let list =
        fs::read_to_string(t.h.home.path().join("data/transcripts-delete-preview.txt")).unwrap();
    assert!(!list.contains("s-team") && !list.contains(&root), "{list}");
    assert!(run(&t.commercial, &args(false)).contains("2 exchanges from 2 sessions"));
    // Deleting is the person's: a caller is refused, and nothing is taken.
    let out =
        t.h.command()
            .env("BRAIN_CALLER", &t.commercial)
            .env("CLAUDE_CONFIG_DIR", folder_of(&t.h, &t.commercial))
            .args(args(true))
            .stdin(Stdio::null())
            .output()
            .unwrap();
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("terminal"), "{}", said(&out));
    assert!(
        t.h.run(&["transcripts", "search", &asked(TEAM_WORD)])
            .contains("s-team")
    );
    // The status of a caller names no folder, and the person's does.
    let left = t.h.user.path().join("left-out-quokka");
    fs::create_dir_all(&left).unwrap();
    t.h.run(&["transcripts", "skip", left.to_str().unwrap()]);
    let status = run(&t.consumer, &["transcripts".into(), "status".into()]);
    assert!(
        !status.contains(&root) && !status.contains("left-out-quokka"),
        "{status}"
    );
    let status = t.h.run(&["transcripts", "status"]);
    assert!(
        status.contains(&root) && status.contains("left-out-quokka"),
        "{status}"
    );
}

/// `brain args` as the tool behind `id` runs it, whatever it answers.
fn as_caller_raw(h: &Home, id: &str, args: &[&str]) -> std::process::Output {
    h.command()
        .env("BRAIN_CALLER", id)
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_delete_preview_for_a_caller_names_no_unreadable_path_and_tells_a_floored_id_from_a_missing_one_by_nothing()
 {
    use std::os::unix::fs::PermissionsExt;

    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    kept(&projects(&t.h), "s-own", "/work/own", OPEN_WORD);
    reading(&t.h);
    // A folder under the floored root that cannot be read.
    let locked = t.root.join("-quokka-private");
    fs::create_dir_all(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let preview = |id: Option<&str>, session: &str| -> String {
        let args = ["transcripts", "delete", "--session", session];
        match id {
            Some(id) => as_caller(&t.h, id, &args),
            None => t.h.run(&args),
        }
    };
    let (consumer, commercial) = (Some(t.consumer.as_str()), Some(t.commercial.as_str()));
    let floored = preview(consumer, "s-team");
    let missing = preview(consumer, "s-nothing");
    let commercial_told = preview(commercial, "s-nothing");
    let own = preview(consumer, "s-own");
    let person_told = preview(None, "s-team");
    let person_missing = preview(None, "s-nothing");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    // The positive control: the person is told the path it could not read, and that a session
    // that is there differs from one that is not.
    assert!(person_told.contains("-quokka-private"), "{person_told}");
    assert_ne!(person_told, person_missing);
    // A caller is told neither: no path, and the reply to an id only a floored file holds is the
    // reply to an id nothing holds.
    for told in [&floored, &missing, &commercial_told] {
        assert!(
            !told.contains("-quokka-private") && !told.contains(&t.root.display().to_string()),
            "{told}"
        );
    }
    assert_eq!(floored, missing);
    assert!(missing.contains("nothing stored has that id"), "{missing}");
    // What it may read it is told of, and nothing of the files it does not look in.
    assert!(own.contains("1 exchange from 1 session"), "{own}");
    assert!(!own.contains("file is gone"), "{own}");
}

#[test]
fn a_caller_below_a_floor_changes_nothing_of_what_brain_reads_of_sessions_and_is_told_nothing_of_it()
 {
    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    reading(&t.h);
    let root = t.root.display().to_string();
    let status = || t.h.run(&["transcripts", "status"]);
    let before = status();
    assert!(before.contains("1 exchange from 1 session"), "{before}");
    let skipped = t.h.user.path().join("skipped-quokka");
    let skipped = skipped.to_str().unwrap();
    let changes: [&[&str]; 11] = [
        &["transcripts", "skip", "/work/team"],
        &["transcripts", "unskip", skipped],
        &["transcripts", "agents", "off"],
        &["transcripts", "agents", "on"],
        &["transcripts", "on"],
        &["transcripts", "off"],
        &["transcripts", "pause"],
        &["transcripts", "resume"],
        &["transcripts", "keep", "30"],
        &["transcripts", "run"],
        &["transcripts", "reset"],
    ];
    // A caller below the floor is refused, tells no count and no root, and changes nothing.
    for (id, name) in [(&t.consumer, "consumer"), (&t.commercial, "commercial")] {
        for args in changes {
            let out = as_caller_raw(&t.h, id, args);
            let told = said(&out);
            assert!(
                !out.status.success() && told.contains("terminal"),
                "{name} {args:?}: {told}"
            );
            assert!(
                !told.contains(&root) && !told.contains("dropped"),
                "{name} {args:?}: {told}"
            );
        }
    }
    assert_eq!(status(), before);
    assert!(
        t.h.run(&["transcripts", "search", &asked(TEAM_WORD)])
            .contains("s-team")
    );
    // The person's own run of the same still works, and drops what it names.
    let dropped = t.h.run(&["transcripts", "skip", "/work/team"]);
    assert!(dropped.contains("1 exchange dropped"), "{dropped}");
}

fn memory_of(projects: &Path, project: &str, word: &str) {
    let file = projects.join(project).join("memory").join("fees.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        format!("---\nname: fees\ndescription: the {word} fees are monthly\ntype: project\n---\n"),
    )
    .unwrap();
}

#[test]
fn a_floored_projects_memory_import_lands_under_the_same_floor() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    let out = floor_code(&h, &code, "commercial");
    assert!(out.status.success(), "{}", said(&out));
    let project = brain_index::sessions::project_name(&code);
    let projects = projects(&h);
    memory_of(&projects, &project, "quokkamemory");
    memory_of(&projects, "-work-open", "peonymemory");
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    h.run(&["memory", "run"]);
    h.run(&["index"]);
    // The copy is in a folder of its own that carries the floor, which the person's record holds.
    let folder = h.vault.path().join("working-memory").join(&project);
    let floor = fs::read_to_string(folder.join(".brain-floor.toml")).unwrap();
    assert!(floor.contains("min_tier = \"commercial\""), "{floor}");
    assert!(folder.join("fees.md").is_file());
    // The open project's is not floored, and nothing of the floored one is in the open.
    let open = h.vault.path().join("working-memory/-work-open");
    assert!(open.join("fees.md").is_file());
    assert!(!open.join(".brain-floor.toml").exists());
    let consumer = seat(&h, "consumer", config_folder("mem-con").path());
    let commercial = seat(&h, "commercial", config_folder("mem-com").path());
    let mut consumer = server_of(&h, &consumer);
    let mut commercial = server_of(&h, &commercial);
    assert!(search(&mut consumer, "peonymemory").contains("peonymemory"));
    assert!(!search(&mut consumer, "quokkamemory").contains("quokkamemory"));
    assert!(search(&mut commercial, "quokkamemory").contains("quokkamemory"));
    assert!(h.run(&["search", "quokkamemory"]).contains("quokkamemory"));
}

#[test]
fn a_floor_is_set_only_on_a_folder_that_is_there() {
    let h = firm();
    let missing = h.user.path().join("not-there");
    let out = floor_code(&h, &missing, "commercial");
    assert!(!out.status.success(), "{}", said(&out));
    let file = h.user.path().join("a-file");
    fs::write(&file, "x").unwrap();
    assert!(!floor_code(&h, &file, "commercial").status.success());
    // Nor is it set without the person typing the folder back.
    let folder = h.user.path().join("clients");
    fs::create_dir_all(&folder).unwrap();
    let mut set = h.command();
    set.args(["floor", "set", "--code", "--min-tier", "commercial"])
        .arg(&folder);
    assert!(!typed(set, "yes\n").status.success());
    let mut bare = h.command();
    bare.args(["floor", "set", "--code", "--min-tier", "commercial"])
        .arg(&folder);
    let out = bare.stdin(Stdio::null()).output().unwrap();
    assert!(
        !out.status.success() && said(&out).contains("terminal"),
        "{}",
        said(&out)
    );
}

/// A session file with a turn that looks like a key, which a pass leaves out, built here.
fn keyed(root: &Path) {
    let key = "q7".repeat(6);
    let file = root.join("-work").join("keyed.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        turn(
            "s-key",
            "s-key",
            "/work/team",
            ago(3_600),
            &format!("the login is password={key}"),
            "noted",
        ),
    )
    .unwrap();
}

#[test]
fn a_caller_is_told_neither_what_was_left_out_for_a_key_nor_the_files_still_to_read() {
    let t = team();
    keyed(&t.root);
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    reading(&t.h);
    // A file brain has not read yet.
    kept(&t.root, "s-late", "/work/team", "kintsugi");
    let person = t.h.run(&["status"]);
    assert!(person.contains("1 turn left out"), "{person}");
    assert!(person.contains("1 session file still to read"), "{person}");
    let told = as_caller(&t.h, &t.consumer, &["status"]);
    assert!(told.contains("0 turns left out"), "{told}");
    assert!(!told.contains("still to read"), "{told}");
}

#[test]
fn two_seats_on_one_root_and_a_seat_with_none_add_no_folder_twice() {
    let t = team();
    let other = config_folder("team-two");
    let (out, _) = connect_claude(
        &t.h,
        other.path(),
        &[
            "--tier",
            "commercial",
            "--sessions",
            t.root.to_str().unwrap(),
        ],
        "yes anthropic/commercial\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    let status = t.h.run(&["transcripts", "status"]);
    let from = status.lines().next().unwrap();
    assert_eq!(from.matches(t.root.to_str().unwrap()).count(), 1, "{from}");
    // The consumer seat keeps no sessions of its own, and says so with `none`.
    assert!(!from.contains(", none"), "{from}");
}

#[test]
fn a_cwd_no_normal_form_can_be_made_of_is_held_back_from_a_caller() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    assert!(floor_code(&h, &code, "commercial").status.success());
    kept(&projects(&h), "s-odd", "/work/../anywhere", OPEN_WORD);
    reading(&h);
    let consumer = seat(&h, "consumer", config_folder("odd-con").path());
    let told = as_caller(&h, &consumer, &["transcripts", "search", &asked(OPEN_WORD)]);
    assert!(!told.contains("s-odd"), "{told}");
    assert!(
        h.run(&["transcripts", "search", &asked(OPEN_WORD)])
            .contains("s-odd")
    );
}

#[test]
fn a_floored_projects_memory_is_not_copied_into_a_folder_holding_a_lower_floor() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    assert!(floor_code(&h, &code, "commercial").status.success());
    let project = brain_index::sessions::project_name(&code);
    let projects = projects(&h);
    memory_of(&projects, &project, "quokkamemory");
    // The person already gave the copy's folder a lower floor of their own.
    let rel = format!("working-memory/{project}");
    fs::create_dir_all(h.vault.path().join(&rel)).unwrap();
    let mut set = h.command();
    set.args(["floor", "set", &rel, "--min-tier", "consumer"]);
    assert!(typed(set, &format!("yes {rel}\n")).status.success());
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    let told = h.run(&["memory", "run"]);
    assert!(told.contains("under a floor"), "{told}");
    assert!(!h.vault.path().join(&rel).join("fees.md").exists());
}

#[test]
fn a_floored_projects_memory_through_learning_loop_import_lands_under_the_same_floor() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    assert!(floor_code(&h, &code, "commercial").status.success());
    let project = brain_index::sessions::project_name(&code);
    let projects = projects(&h);
    memory_of(&projects, &project, "quokkamemory");
    let from = tempfile::tempdir().unwrap();
    let import = |extra: &[&str]| {
        h.brain()
            .args(["import", "learning-loop", "--from"])
            .arg(from.path())
            .arg("--memory")
            .arg(&projects)
            .args(extra)
            .output()
            .unwrap()
    };
    // A dry run writes nothing, a floor file included.
    assert!(import(&["--dry-run"]).status.success());
    let folder = h.vault.path().join("working-memory").join(&project);
    assert!(!folder.exists());
    let out = import(&[]);
    assert!(out.status.success(), "{}", said(&out));
    let floor = fs::read_to_string(folder.join(".brain-floor.toml")).unwrap();
    assert!(floor.contains("min_tier = \"commercial\""), "{floor}");
    assert!(folder.join("fees.md").is_file());
}

#[test]
fn a_floor_file_nobody_accepted_in_the_copys_folder_is_not_accepted_by_the_import() {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    assert!(floor_code(&h, &code, "commercial").status.success());
    let project = brain_index::sessions::project_name(&code);
    let projects = projects(&h);
    memory_of(&projects, &project, "quokkamemory");
    // A file a tool could have written there, looser than the code folder's.
    let folder = h.vault.path().join("working-memory").join(&project);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(".brain-floor.toml"),
        "id = \"loose\"\nmin_tier = \"consumer\"\n",
    )
    .unwrap();
    // A pass notices the file, which no record names.
    h.run(&["index"]);
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    h.run(&["memory", "run"]);
    h.run(&["index"]);
    // Nobody accepted it, so it reads as the person's alone: no seat finds the copy.
    let commercial = seat(&h, "commercial", config_folder("loose-com").path());
    let mut commercial = server_of(&h, &commercial);
    assert!(!search(&mut commercial, "quokkamemory").contains("quokkamemory"));
    assert!(h.run(&["search", "quokkamemory"]).contains("quokkamemory"));
}

#[test]
fn the_daemon_reads_a_seats_own_root() {
    let t = team();
    kept(&t.root, "s-team", "/work/team", TEAM_WORD);
    t.h.run(&["transcripts", "on"]);
    let d = Daemon::start_with(&t.h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "60000")]);
    until(
        "the seat's root read",
        || t.h.json(&["status", "--json"])["sessions"]["exchanges"] == 1,
        || d.stderr(),
    );
}

#[test]
fn transcripts_on_names_a_seats_root_among_the_folders_it_reads() {
    let t = team();
    let told = t.h.run(&["transcripts", "on"]);
    assert!(told.contains(&t.root.display().to_string()), "{told}");
}

#[test]
fn a_floor_is_not_set_on_a_link_or_for_a_name_that_is_no_word() {
    let h = firm();
    let folder = h.user.path().join("clients");
    fs::create_dir_all(&folder).unwrap();
    let link = h.user.path().join("link-to-clients");
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    let out = floor_code(&h, &link, "commercial");
    assert!(
        !out.status.success() && said(&out).contains("not a folder"),
        "{}",
        said(&out)
    );
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        "--code",
        "--min-tier",
        "commercial",
        "--providers",
        "a/b",
    ])
    .arg(&folder);
    let out = typed(set, &format!("yes {}\n", folder.display()));
    assert!(
        !out.status.success() && said(&out).contains("not a word"),
        "{}",
        said(&out)
    );
}

#[test]
fn a_floored_projects_memory_through_learning_loop_import_is_refused_into_a_folder_holding_a_lower_floor()
 {
    let h = firm();
    let code = h.user.path().join("clients").join("quokka");
    fs::create_dir_all(&code).unwrap();
    assert!(floor_code(&h, &code, "commercial").status.success());
    let project = brain_index::sessions::project_name(&code);
    let projects = projects(&h);
    memory_of(&projects, &project, "quokkamemory");
    let rel = format!("working-memory/{project}");
    fs::create_dir_all(h.vault.path().join(&rel)).unwrap();
    let mut set = h.command();
    set.args(["floor", "set", &rel, "--min-tier", "consumer"]);
    assert!(typed(set, &format!("yes {rel}\n")).status.success());
    let from = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .args(["import", "learning-loop", "--from"])
        .arg(from.path())
        .arg("--memory")
        .arg(&projects)
        .output()
        .unwrap();
    assert!(
        !out.status.success() && said(&out).contains("nothing was copied"),
        "{}",
        said(&out)
    );
    assert!(!h.vault.path().join(&rel).join("fees.md").exists());
}
