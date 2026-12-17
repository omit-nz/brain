//! The doors a model reads through, held to the floor of the one asking. The vault is a law
//! firm's: `retainers/` is floored at `commercial`, `suppliers/` is open. A caller below the floor
//! gets what a vault without the folder would give it, down to the bytes of a refusal.

use std::fs;
use std::io::Write;
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use super::Home;
use super::callers::{
    RETAINER, SUPPLIER, config_folder, firm, folder_of, said, search, seat, server_of, typed,
};
use brain_platform::fs::Lock;

use super::mcp::Mcp;
use super::slips::{slips_in, slips_room, tick, two_asks, two_asks_not_copied};

/// The id of the first note a reply fences.
fn id_in(reply: &str) -> String {
    let at = reply.find("<note id=\"").expect("a fenced note") + "<note id=\"".len();
    reply[at..at + 36].to_string()
}

/// `reply` with the id it was asked about and the numbers brain counts by made alike, so two
/// replies can be compared byte for byte.
fn alike(reply: &str, id: &str) -> String {
    let miss = regex::Regex::new(r"miss \d+").unwrap();
    miss.replace_all(&reply.replace(id, "ID"), "miss N")
        .into_owned()
}

/// What `brain args` prints for the person at a terminal, who reads everything.
fn person(h: &Home, args: &[&str]) -> String {
    let mut c = h.command();
    c.args(args);
    let out = typed(c, "");
    assert!(out.status.success(), "{args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// What `brain args` does with no terminal and no caller: a tool's shell.
fn piped(h: &Home, args: &[&str]) -> Output {
    h.brain().args(args).write_stdin("").output().unwrap()
}

/// `brain args` as the tool `id` runs it, with no terminal.
fn piped_as(h: &Home, id: &str, args: &[&str]) -> Output {
    let mut all = vec!["--caller", id];
    all.extend_from_slice(args);
    h.brain()
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(all)
        .write_stdin("")
        .output()
        .unwrap()
}

fn commercial(h: &Home) -> (String, Mcp) {
    let id = seat(h, "commercial", config_folder("doors-com").path());
    let m = server_of(h, &id);
    (id, m)
}

fn consumer(h: &Home) -> (String, Mcp) {
    let id = seat(h, "consumer", config_folder("doors-con").path());
    let m = server_of(h, &id);
    (id, m)
}

/// Floors `folder` at `commercial`, as the person does.
fn floor(h: &Home, folder: &str) {
    let mut set = h.command();
    set.args(["floor", "set", folder, "--min-tier", "commercial"]);
    let out = typed(set, &format!("yes {folder}\n"));
    assert!(out.status.success(), "{}", said(&out));
}

#[test]
fn a_floored_id_answers_like_a_random_uuid_for_show_correct_confirm_and_report_miss() {
    let h = firm();
    let (_, mut com) = commercial(&h);
    let floored = id_in(&search(&mut com, RETAINER));
    let random = uuid::Uuid::new_v4().to_string();
    let (low_id, mut low) = consumer(&h);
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
            (
                "report_miss",
                json!({"kind": "stale", "query": "the fee", "expected": "the fee",
                       "truth": "monthly", "source": "notes/none.md", "shown": id}),
            ),
        ]
    };
    for ((tool, hidden), (_, missing)) in asks(&floored).into_iter().zip(asks(&random)) {
        let a = low.text(tool, hidden);
        let b = low.text(tool, missing);
        assert_eq!(alike(&a.0, &floored), alike(&b.0, &random), "{tool}");
        assert_eq!(a.1, b.1, "{tool}");
        assert!(
            !a.0.contains(&floored) || a.0.contains("no note is"),
            "{tool}: {}",
            a.0
        );
    }
    // The positive control: a caller that meets the floor is answered from the note. What its
    // correction writes is held back by Task 8, which stamps it; this test does not claim that.
    let (text, err) = com.text(
        "correct",
        json!({"target": floored, "correction": "the fee moved"}),
    );
    assert!(!err && text.contains("Saved the correction"), "{text}");
    let (text, err) = com.text(
        "report_miss",
        json!({"kind": "missing", "query": "the fee", "expected": "the fee",
               "truth": "monthly", "source": floored}),
    );
    assert!(!err && !text.contains("offer capture"), "{text}");
    // The CLI, with no terminal, reads as no one.
    for id in [&floored, &random] {
        let out = h
            .brain()
            .env("CLAUDE_CONFIG_DIR", folder_of(&h, &low_id))
            .args(["--caller", &low_id, "show", id])
            .output()
            .unwrap();
        assert!(!out.status.success());
    }
    let a = said(&h.brain().args(["show", &floored]).output().unwrap());
    let b = said(&h.brain().args(["show", &random]).output().unwrap());
    assert_eq!(alike(&a, &floored), alike(&b, &random));
    assert!(!person(&h, &["show", &floored]).is_empty());
}

#[test]
fn share_of_a_floored_folder_is_refused() {
    let h = firm();
    let (_, mut com) = commercial(&h);
    // A caller that meets the floor is told it is never shared; an open folder is not refused so.
    let (text, err) = com.text("share", json!({"folder": "retainers"}));
    assert!(err && text.contains("never shared"), "{text}");
    let (text, _) = com.text("share", json!({"folder": "suppliers"}));
    assert!(!text.contains("never shared"), "{text}");
    // So is the person's own command.
    let out = piped(&h, &["share", "retainers"]);
    assert!(!out.status.success());
    assert!(
        said(&out).contains("is not a folder in your notes"),
        "{}",
        said(&out)
    );
    let mut c = h.command();
    c.args(["share", "retainers"]);
    let out = typed(c, "");
    assert!(said(&out).contains("never shared"), "{}", said(&out));
}

#[test]
fn share_of_a_floored_folder_equals_share_of_a_missing_one() {
    let h = firm();
    let (low_id, mut low) = consumer(&h);
    let a = low.text("share", json!({"folder": "retainers"}));
    let b = low.text("share", json!({"folder": "clients"}));
    assert!(a.1 && b.1);
    assert_eq!(a.0.replace("retainers", "X"), b.0.replace("clients", "X"));
    let ask = |folder: &str| {
        said(
            &h.brain()
                .env("CLAUDE_CONFIG_DIR", folder_of(&h, &low_id))
                .args(["--caller", &low_id, "share", folder])
                .output()
                .unwrap(),
        )
    };
    assert_eq!(
        ask("retainers").replace("retainers", "X"),
        ask("clients").replace("clients", "X")
    );
}

#[test]
fn a_floored_note_is_never_shared_even_with_visibility_shared() {
    let h = firm();
    h.put(
        "retainers/terms.md",
        "---\nowner: riley\nvisibility: shared\n---\n# Terms\n\nThe quokkaterms are shared.\n",
    );
    h.put(
        "suppliers/vases.md",
        "---\nowner: riley\nvisibility: shared\n---\n# Vases\n\nThe quokkavases are shared.\n",
    );
    h.run(&["index"]);
    h.share_all();
    let (_, mut com) = commercial(&h);
    // Meeting the floor is no help: a floored note is not the company's.
    let (text, err) = com.text("search_company", json!({"query": "quokkaterms"}));
    assert!(!err && !text.contains("retainers/terms.md"), "{text}");
    let (text, err) = com.text("search_company", json!({"query": "quokkavases"}));
    assert!(!err && text.contains("suppliers/vases.md"), "{text}");
    // And the same note is found through the caller's own search.
    assert!(search(&mut com, "quokkaterms").contains("retainers/terms.md"));
}

#[test]
fn clients_and_hours_follow_their_floors() {
    let h = firm();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{config}\n[floors.clients]\nmin_tier = \"commercial\"\n\n[floors.hours]\nmin_tier = \"owner\"\n"
        ),
    )
    .unwrap();
    let (_, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    let list = json!({"action": "list"});
    let week = json!({"action": "week"});
    let (text, err) = low.text("clients", list.clone());
    assert!(err && text.contains("not open to this tool"), "{text}");
    let (text, err) = com.text("clients", list);
    assert!(!err, "{text}");
    // A floor of `owner` is the person's alone, a commercial seat too is refused.
    for m in [&mut low, &mut com] {
        let (text, err) = m.text("hours", week.clone());
        assert!(err && text.contains("not open to this tool"), "{text}");
    }
    // The CLI with no terminal is no one; the person at one is let in.
    for args in [&["clients"][..], &["hours"]] {
        let out = piped(&h, args);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            said(&out).contains("not open to this tool"),
            "{}",
            said(&out)
        );
        let mut c = h.command();
        c.args(args);
        let out = typed(c, "");
        assert!(
            !said(&out).contains("not open to this tool"),
            "{}",
            said(&out)
        );
    }
    // A table that is no floor reads as the person's alone.
    fs::write(
        &path,
        format!("{config}\n[floors.clients]\nmin_tier = \"gold\"\n"),
    )
    .unwrap();
    let (text, err) = com.text("clients", json!({"action": "list"}));
    assert!(err && text.contains("not open to this tool"), "{text}");
}

fn post_id(h: &Home, room: &str) -> String {
    let dir = h.vault.path().join("rooms").join(room);
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    let text = fs::read_to_string(&files[0]).unwrap();
    text.lines()
        .find_map(|l| l.strip_prefix("id: "))
        .unwrap()
        .trim()
        .to_string()
}

/// A floored room, `lane-bo`, holding one ask for ana.
fn asked(h: &Home) {
    h.put("rooms/lane-bo/readme.txt", "x\n");
    h.run(&["index"]);
    floor(h, "rooms/lane-bo");
    h.run(&[
        "--now",
        "2026-12-06T05:13:42Z",
        "room",
        "post",
        "--room",
        "lane-bo",
        "--as",
        "bo [c4e2a9]",
        "For ana, from bo: the export is in.",
    ]);
}

#[test]
fn report_slip_on_a_floored_id_equals_a_random_id() {
    let h = firm();
    asked(&h);
    let floored = post_id(&h, "lane-bo");
    let random = uuid::Uuid::new_v4().to_string();
    let (_, mut low) = consumer(&h);
    let say = |m: &mut Mcp, id: &str| {
        m.text(
            "report_slip",
            json!({"room": "lane-bo", "post": id, "owes": "ana"}),
        )
    };
    let (a, b) = (say(&mut low, &floored), say(&mut low, &random));
    assert!(a.1 && b.1, "{a:?} {b:?}");
    assert_eq!(alike(&a.0, &floored), alike(&b.0, &random));
    // A caller that meets the floor has its report kept.
    let (_, mut com) = commercial(&h);
    let (text, err) = say(&mut com, &floored);
    assert!(!err && text.contains("Recorded as unread ask"), "{text}");
}

#[test]
fn a_slip_about_a_floored_post_writes_nothing_into_an_open_room() {
    let h = firm();
    slips_room(&h, "slips-inbox");
    h.put("rooms/lane-bo/readme.txt", "x\n");
    h.run(&["index"]);
    floor(&h, "rooms/lane-bo");
    two_asks_not_copied(&h);
    // Two hours on neither ask was shown to ana: two slips are due, and the open room gets none.
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
    // Held back, not lost: the person lists them, and so does a caller that meets the floor.
    assert!(person(&h, &["unread-asks"]).contains("lane-bo"));
    let (id, _) = commercial(&h);
    let read = |id: &str| said(&piped_as(&h, id, &["unread-asks"]));
    assert!(read(&id).contains("lane-bo"), "{}", read(&id));
    // A caller below it reads no row about the post, nor its room's name.
    let low = seat(&h, "consumer", config_folder("doors-low").path());
    assert!(!read(&low).contains("lane-bo"), "{}", read(&low));
    assert!(!said(&piped(&h, &["unread-asks"])).contains("lane-bo"));
    // The positive control: a room floored the same is a room the slips may be written in.
    h.put("rooms/slips-inbox/readme.txt", "x\n");
    floor(&h, "rooms/slips-inbox");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
}

#[test]
fn show_by_path_inbox_and_tutorial_return_nothing_of_a_floored_note() {
    let h = firm();
    h.put(
        "0-inbox/clients/draft.md",
        "---\nowner: riley\n---\nThe quokkadraft is a retainer.\n",
    );
    h.put(
        "0-inbox/idea.md",
        "---\nowner: riley\n---\nThe peonyidea is open.\n",
    );
    h.run(&["index"]);
    floor(&h, "0-inbox/clients");
    h.run(&["index"]);
    // `show` by a path: a floored file is a file that is not there, whatever the path.
    let a = said(&piped(&h, &["show", "retainers/fees.md"]));
    let b = said(&piped(&h, &["show", "retainers/none.md"]));
    assert_eq!(a.replace("fees", "X"), b.replace("none", "X"));
    assert!(!a.contains(RETAINER));
    assert!(person(&h, &["show", "retainers/fees.md"]).contains(RETAINER));
    let open = piped(&h, &["show", "suppliers/roses.md"]);
    assert!(String::from_utf8_lossy(&open.stdout).contains(SUPPLIER));
    // `inbox` lists what the asker may read.
    let listed = String::from_utf8_lossy(&piped(&h, &["inbox"]).stdout).into_owned();
    assert!(
        listed.contains("idea.md") && !listed.contains("draft.md"),
        "{listed}"
    );
    assert!(person(&h, &["inbox"]).contains("draft.md"));
    // `inbox keep` of a floored note is a note that is not there.
    let out = piped(
        &h,
        &[
            "inbox",
            "keep",
            "0-inbox/clients/draft.md",
            "--to",
            "fleeting",
        ],
    );
    assert!(
        said(&out).contains("no note in the inbox is"),
        "{}",
        said(&out)
    );
    // The tutorial counts and names what the asker may read.
    let (_, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    let (a, _) = low.text("tutorial", json!({"step": 4}));
    let (b, _) = com.text("tutorial", json!({"step": 4}));
    assert!(a.contains("In the inbox: 1"), "{a}");
    assert!(b.contains("In the inbox: 2"), "{b}");
    assert!(
        a.contains("Notes: 2.") && b.contains("Notes: 4."),
        "{a} {b}"
    );
    let (one, _) = low.text("tutorial", json!({"step": 1}));
    assert!(
        !one.contains("retainers") && !one.contains("draft.md"),
        "{one}"
    );
}

#[test]
fn calls_gaps_misses_and_status_print_no_floored_name_to_a_consumer() {
    let h = firm();
    let told = "---\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nthe retainer gate\n";
    h.put("retainers/old.md", told);
    h.run(&["index"]);
    fs::remove_file(h.vault.path().join("retainers/old.md")).unwrap();
    h.run(&["index"]);
    h.run(&["index"]);
    let (_, mut com) = commercial(&h);
    // A commercial caller asks what no note answers, and reports a miss against a floored note.
    let query = "quokkaclientquery";
    search(&mut com, query);
    let (text, err) = com.text(
        "report_miss",
        json!({"kind": "missing", "query": query, "expected": "the fee",
               "truth": "monthly", "source": "retainers/fees.md"}),
    );
    assert!(!err, "{text}");
    // A consumer's own question and miss are rows it may read, and still only counted to it.
    let low_id = seat(&h, "consumer", config_folder("doors-sc").path());
    let mut low = server_of(&h, &low_id);
    let own = "zebrafinchquery";
    search(&mut low, own);
    let (text, err) = low.text(
        "report_miss",
        json!({"kind": "missing", "query": own, "expected": "x", "truth": "y",
               "source": "notes/none.md"}),
    );
    assert!(!err, "{text}");
    // The person at a terminal reads all of it.
    assert!(person(&h, &["gaps"]).contains(query));
    assert!(person(&h, &["misses"]).contains(own));
    assert!(person(&h, &["calls"]).contains(own));
    assert!(person(&h, &["misses"]).contains(query));
    assert!(person(&h, &["calls"]).contains(query));
    assert!(person(&h, &["status"]).contains("retainers/old.md"));
    // The tool's shell, and a seat below the floor, read counts and no floored name or query.
    let low = low_id;
    for args in [
        &["gaps"][..],
        &["gaps", "--json"],
        &["misses"],
        &["misses", "--json"],
        &["misses", "cases"],
        &["calls"],
        &["calls", "--json"],
        &["status"],
        &["status", "--json"],
        &["unread-asks"],
    ] {
        let mut shown = vec![args];
        let with = ["--caller", &low]
            .into_iter()
            .chain(args.iter().copied())
            .collect::<Vec<_>>();
        shown.push(&with);
        for run in shown {
            // The seat's folder says nothing for a run that names no caller.
            let out = h
                .brain()
                .env("CLAUDE_CONFIG_DIR", folder_of(&h, &low))
                .args(run)
                .write_stdin("")
                .output()
                .unwrap();
            let all = said(&out);
            for word in [query, own, "retainers", "fees", "old.md", RETAINER] {
                assert!(!all.contains(word), "{run:?} printed {word}: {all}");
            }
        }
    }
    // Counts are still counts, of what the asker may read: a commercial caller's calls are not
    // a consumer's to count.
    assert!(said(&piped(&h, &["gaps"])).contains("open"));
    assert!(said(&piped_as(&h, &low, &["calls"])).contains("search_my_brain: 1"));
    let counted: Value =
        serde_json::from_str(&said(&piped_as(&h, &low, &["calls", "--json"]))).unwrap();
    assert_eq!(counted["calls"]["search_my_brain"], 1, "{counted}");
    assert_eq!(counted["calls"]["report_miss"], 1, "{counted}");
}

#[test]
fn a_gap_recorded_for_a_consumer_is_not_filled_from_floored_notes() {
    let h = firm();
    let low = seat(&h, "consumer", config_folder("doors-gl").path());
    let high = seat(&h, "commercial", config_folder("doors-gh").path());
    for (id, word) in [(&low, "alpacawidget"), (&high, "llamawidget")] {
        let mut c = h.command();
        c.env("CLAUDE_CONFIG_DIR", folder_of(&h, id));
        c.args(["--caller", id, "search", word]);
        let out = typed(c, "");
        assert!(out.status.success(), "{}", said(&out));
    }
    // The answer arrives under the floor, and the daemon's recheck runs as each asker.
    h.put(
        "retainers/new.md",
        "The alpacawidget and the llamawidget are in the retainer.\n",
    );
    h.run(&["index"]);
    let open = person(&h, &["gaps", "--json"]);
    let open: Value = serde_json::from_str(&open).unwrap();
    let queries: Vec<&str> = open["open"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["query"].as_str().unwrap())
        .collect();
    assert_eq!(queries, ["alpacawidget"], "{open}");
    assert_eq!(open["filled_last_30_days"], 1);
    // A caller is told how many gaps it asked were filled, not how many the others' were.
    let told = |id: &str| -> Value {
        serde_json::from_str(&said(&piped_as(&h, id, &["gaps", "--json"]))).unwrap()
    };
    assert_eq!(told(&low)["filled_last_30_days"], 0);
    assert_eq!(told(&high)["filled_last_30_days"], 1);
}

#[test]
fn a_pass_run_for_a_consumer_counts_nothing_of_the_notes_it_may_not_read() {
    let h = firm();
    h.put("retainers/later.md", "A new retainer.\n");
    let out = piped(&h, &["index"]);
    assert!(out.status.success(), "{}", said(&out));
    let all = said(&out);
    assert!(!all.contains("added") && !all.contains("changed"), "{all}");
    h.put("retainers/again.md", "Another retainer.\n");
    assert!(person(&h, &["index"]).contains("1 added"));
}

#[test]
fn post_write_quotes_only_what_its_caller_meets() {
    let h = firm();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n[guards]\ndashes = true\n")).unwrap();
    let (low, high) = (
        seat(&h, "consumer", config_folder("doors-pl").path()),
        seat(&h, "commercial", config_folder("doors-ph").path()),
    );
    let hook = |id: &str, rel: &str| -> Output {
        let text = format!("---\nowner: riley\n---\nThe {RETAINER} \u{2014} is paid monthly.\n");
        h.put(rel, &text);
        let payload = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": h.vault.path().join(rel) },
            "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
        })
        .to_string();
        let mut child = h
            .command()
            .env("CLAUDE_CONFIG_DIR", folder_of(&h, id))
            .args(["hook", "--caller", id, "post-write"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let out = hook(&high, "retainers/memo.md");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("retainers/memo.md"),
        "{}",
        said(&out)
    );
    // The same write by a seat below the floor is said nothing of.
    let out = hook(&low, "retainers/memo.md");
    assert!(out.stdout.is_empty(), "{}", said(&out));
    // An open note is still answered, so the silence is the floor's.
    let out = hook(&low, "suppliers/memo.md");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("suppliers/memo.md"),
        "{}",
        said(&out)
    );
}

#[cfg(unix)]
#[test]
fn a_commercial_server_survives_a_live_upgrade_and_its_watch_command_carries_no_id() {
    use std::os::unix::fs::PermissionsExt;
    let h = firm();
    let id = seat(&h, "commercial", config_folder("doors-up").path());
    let bin = h.home.path().join("data/bin");
    let current = bin.join("brain-current");
    fs::create_dir_all(&current).unwrap();
    let exe = current.join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    let mut m = Mcp::from_exe(
        &exe,
        &h,
        "other",
        &[("CLAUDE_CONFIG_DIR", &folder_of(&h, &id))],
        &["--caller", &id, "--as", "lane-a"],
    );
    assert!(search(&mut m, RETAINER).contains("retainers/fees.md"));
    // What a session is told to run to hear a room carries no id.
    let (joined, err) = m.text("room_join", json!({"room": "squads"}));
    assert!(!err, "{joined}");
    assert!(
        !joined.contains(&id) && !joined.contains("--caller"),
        "{joined}"
    );
    // A newer brain is installed: this one runs the real thing behind a wrapper that keeps what it
    // was started with.
    let log = h.home.path().join("child.args");
    let new = current.join("brain.new");
    fs::write(
        &new,
        format!(
            "#!/bin/sh\nprintf '%s ' \"$@\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            crate::built().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(&new, &exe).unwrap();
    // The first call after it is still a commercial one: it finds what is floored.
    assert!(search(&mut m, RETAINER).contains("retainers/fees.md"));
    let started = fs::read_to_string(&log).unwrap();
    assert!(started.contains(&format!("--caller {id}")), "{started}");
    let (joined, _) = m.text("room_join", json!({"room": "squads"}));
    assert!(!joined.contains(&id), "{joined}");
}

#[test]
fn a_consumer_is_not_told_brain_is_still_reading_notes_it_may_not_see() {
    let h = firm();
    fs::remove_file(h.vault.path().join("suppliers/roses.md")).unwrap();
    h.run(&["index"]);
    let (_, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    // A daemon is writing, and the only note in the vault is under the floor.
    let _writing = Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    let (said, _) = low.text("tutorial", json!({"step": 1}));
    assert!(said.contains("holds no notes yet"), "{said}");
    let (said, _) = com.text("tutorial", json!({"step": 1}));
    assert!(!said.contains("holds no notes yet"), "{said}");
}

#[test]
fn a_gap_from_before_callers_were_recorded_is_rechecked_as_the_person() {
    let h = firm();
    h.run(&["search", "alpacawidget"]);
    // The row as an older brain left it: no asker.
    rusqlite::Connection::open(h.home.path().join("data/brain.db"))
        .unwrap()
        .execute(
            "UPDATE gaps SET by_tier = NULL, by_provider = NULL, by_person = NULL",
            [],
        )
        .unwrap();
    h.put("retainers/new.md", "The alpacawidget is in the retainer.\n");
    h.run(&["index"]);
    let gaps: Value = serde_json::from_str(&person(&h, &["gaps", "--json"])).unwrap();
    assert_eq!(gaps["filled_last_30_days"], 1, "{gaps}");
}

#[test]
fn a_slip_a_commercial_caller_reported_is_not_read_by_a_consumer() {
    let h = firm();
    two_asks(&h);
    let post = post_id(&h, "lane-bo");
    let (high, mut com) = commercial(&h);
    let (text, err) = com.text(
        "report_slip",
        json!({"room": "lane-bo", "post": post, "owes": "ana"}),
    );
    assert!(!err, "{text}");
    let low = seat(&h, "consumer", config_folder("doors-sl").path());
    let read = |id: &str| said(&piped_as(&h, id, &["unread-asks"]));
    // The post is open, so it is the row's own asker that sets who reads it.
    assert!(read(&high).contains("reported"), "{}", read(&high));
    assert!(!read(&low).contains("reported"), "{}", read(&low));
    assert!(person(&h, &["unread-asks"]).contains("reported"));
}

#[test]
fn before_the_first_pass_a_floored_note_is_read_by_no_one_but_the_person() {
    let h = firm();
    h.put(
        "0-inbox/clients/draft.md",
        "---\nowner: riley\n---\nThe quokkadraft is a retainer.\n",
    );
    h.put(
        "0-inbox/clients/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    // A restored or synced vault: the floors it holds are not recorded here yet.
    fs::remove_file(
        h.home
            .path()
            .join("data")
            .join(brain_index::files::BRAIN_MADE),
    )
    .unwrap();
    let a = said(&piped(&h, &["show", "retainers/fees.md"]));
    let b = said(&piped(&h, &["show", "retainers/none.md"]));
    assert_eq!(a.replace("fees", "X"), b.replace("none", "X"));
    assert!(!a.contains(RETAINER), "{a}");
    let listed = said(&piped(&h, &["inbox"]));
    assert!(!listed.contains("draft.md"), "{listed}");
    assert!(person(&h, &["show", "retainers/fees.md"]).contains(RETAINER));
}

#[test]
fn status_names_no_shared_folder_a_consumer_may_not_read() {
    let h = firm();
    // Shared, then floored: the grant stands in the record and the folder is no longer open.
    h.share(Some("retainers"));
    let low = seat(&h, "consumer", config_folder("doors-ss").path());
    let high = seat(&h, "commercial", config_folder("doors-sh").path());
    for args in [&["status"][..], &["status", "--json"]] {
        let below = said(&piped_as(&h, &low, args));
        assert!(!below.contains("retainers"), "{args:?}: {below}");
        let meets = said(&piped_as(&h, &high, args));
        assert!(meets.contains("retainers"), "{args:?}: {meets}");
    }
    assert!(person(&h, &["status"]).contains("shared folder: retainers"));
}
