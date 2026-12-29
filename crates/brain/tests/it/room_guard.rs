//! The room guard: `rooms-guard.toml` names the rooms no post naming a listed client may reach.
//! Every name here is made up.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::Home;
use super::mcp::Mcp;

const T: &str = "2026-12-06T04:00:00Z";
const NAMED: &str = "the Zorblat-Widgets job is in";

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// The folder the lists of this home sit under.
fn clients(h: &Home) -> PathBuf {
    h.home.path().join("clients")
}

/// A client folder with its names list.
fn client(h: &Home, folder: &str, names: &str) -> PathBuf {
    let dir = clients(h).join(folder);
    fs::create_dir_all(&dir).unwrap();
    let list = dir.join("names.txt");
    fs::write(&list, names).unwrap();
    list
}

fn guard_file(h: &Home, text: &str) {
    fs::write(h.home.path().join("config/rooms-guard.toml"), text).unwrap();
}

/// Guards `rooms` with the lists `lists` names; literal strings, so a Windows path is as written.
fn guard(h: &Home, rooms: &[&str], lists: &[&Path]) {
    let rooms: Vec<String> = rooms.iter().map(|r| format!("'{r}'")).collect();
    let lists: Vec<String> = lists.iter().map(|l| format!("'{}'", l.display())).collect();
    guard_file(
        h,
        &format!(
            "guarded = [{}]\nnames_lists = [{}]\n",
            rooms.join(", "),
            lists.join(", ")
        ),
    );
}

/// A home whose `bot-inbox` and `lane-bot*` rooms must not see Zorblat Widgets.
fn guarded() -> (Home, PathBuf) {
    let h = home();
    let list = client(&h, "one", "Zorblat Widgets\n");
    let all = clients(&h).join("*").join("names.txt");
    guard(&h, &["bot-inbox", "lane-bot*"], &[&all]);
    (h, list)
}

/// `brain room post` of `args` into `room`: whether it went through, and what it printed.
fn post(h: &Home, room: &str, args: &[&str]) -> (bool, String) {
    let mut all = vec!["--now", T, "room", "post", "--room", room];
    all.extend_from_slice(args);
    let out = h.brain().args(&all).output().unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

/// How many posts `room` holds.
fn held(h: &Home, room: &str) -> usize {
    fs::read_dir(h.vault.path().join("rooms").join(room)).map_or(0, |d| d.count())
}

fn refused(h: &Home, room: &str, args: &[&str]) -> String {
    let (ok, said) = post(h, room, args);
    assert!(!ok, "{args:?} into {room} should be refused: {said}");
    assert!(said.contains("refused: "), "{said}");
    assert_eq!(held(h, room), 0, "{args:?} left a post in {room}");
    said
}

#[test]
fn a_guarded_room_refuses_a_listed_name_and_never_says_it() {
    let (h, _) = guarded();
    for args in [
        &[NAMED, "--as", "bo"][..],
        &["a job", "--title", "zorblat widgets", "--as", "bo"],
        &["a job", "--as", "zorblat widgets"],
    ] {
        let said = refused(&h, "bot-inbox", args);
        assert!(said.contains("names a client in "), "{said}");
        assert!(said.contains("names.txt"), "{said}");
        assert!(!said.to_lowercase().contains("zorblat"), "{said}");
    }
    let (ok, said) = post(&h, "squads", &[NAMED]);
    assert!(ok, "an open room takes it: {said}");
    let (ok, said) = post(&h, "bot-inbox", &["a job"]);
    assert!(ok, "a post naming nobody goes in: {said}");
}

#[test]
fn a_name_inside_a_longer_word_posts() {
    let (h, _) = guarded();
    let (ok, said) = post(&h, "bot-inbox", &["the megazorblat widgetsco job"]);
    assert!(ok, "a room matches whole words: {said}");
}

#[test]
fn a_name_written_as_an_escape_is_refused() {
    let (h, _) = guarded();
    let said = refused(&h, "bot-inbox", &[r"the Z\u006frblat Widgets job"]);
    assert!(said.contains("names a client in "), "{said}");
}

#[test]
fn a_guarded_room_named_for_a_client_takes_no_post() {
    let (h, _) = guarded();
    refused(&h, "lane-bot-zorblat-widgets", &["a job"]);
}

#[test]
fn a_guarded_room_with_no_readable_list_refuses_every_post() {
    let h = home();
    let good = client(&h, "one", "Zorblat Widgets\n");
    let missing = clients(&h).join("gone.txt");
    let empty = h.home.path().join("empty.txt");
    fs::write(&empty, "\n  \n").unwrap();
    let folder = h.home.path().join("folder.txt");
    fs::create_dir(&folder).unwrap();
    let none = h.home.path().join("none").join("*").join("names.txt");
    for list in [
        Path::new("clients/one/names.txt"),
        &missing,
        &empty,
        &folder,
        &none,
    ] {
        guard(&h, &["bot-inbox"], &[&good, list]);
        refused(&h, "bot-inbox", &["a job"]);
    }
    // A client folder added with no list yet.
    fs::create_dir(clients(&h).join("two")).unwrap();
    guard(
        &h,
        &["bot-inbox"],
        &[&clients(&h).join("*").join("names.txt")],
    );
    let said = refused(&h, "bot-inbox", &["a job"]);
    assert!(said.contains("is missing, empty or unreadable"), "{said}");
}

#[test]
fn a_guard_file_that_cannot_be_used_refuses_every_post() {
    let h = home();
    for text in [
        "guarded = [",
        "",
        "guarded = []\nnames_lists = ['x']\n",
        "guarded = ['bot-inbox']\nnames_lists = []\n",
        "guarded = ['bot-inbox']\nname_lists = ['x']\n",
        "guarded = ['Bot Inbox']\nnames_lists = ['x']\n",
    ] {
        guard_file(&h, text);
        let said = refused(&h, "squads", &["a job"]);
        assert!(said.contains("rooms-guard.toml cannot be used"), "{said}");
        let status = h.run(&["status"]);
        assert!(status.contains("brain posts in no room"), "{status}");
    }
}

#[test]
fn a_guarded_pattern_covers_each_room_it_starts() {
    let (h, _) = guarded();
    refused(&h, "lane-bot-2", &[NAMED]);
    let (ok, said) = post(&h, "lane-ana", &[NAMED]);
    assert!(ok, "{said}");
}

#[test]
fn a_name_only_in_the_file_name_is_refused() {
    let (h, _) = guarded();
    refused(&h, "bot-inbox", &["zorblat, widgets renewal"]);
}

#[test]
fn an_open_room_takes_a_post_while_a_list_is_broken() {
    let (h, list) = guarded();
    fs::write(list, "").unwrap();
    let (ok, said) = post(&h, "squads", &["a job"]);
    assert!(ok, "{said}");
}

fn names_toml(h: &Home, list: &Path) {
    let text = format!("[[source]]\nfiles = '{}'\n", list.display());
    fs::write(h.home.path().join("config/names.toml"), text).unwrap();
}

/// A home guarded by a `names_lists` list and, through `names.toml`, by another.
fn both(listed: &str) -> (Home, PathBuf) {
    let h = home();
    let old = client(&h, "one", listed);
    guard(&h, &["bot-inbox"], &[&old]);
    let new = h.home.path().join("new.txt");
    fs::write(&new, "Quillon\n").unwrap();
    names_toml(&h, &new);
    (h, new)
}

#[test]
fn rooms_check_names_toml_beside_names_lists() {
    let (h, _) = both("Zorblat Widgets\n");
    for (said, by) in [("the quillon job", "files = "), (NAMED, "names.txt")] {
        let refusal = refused(&h, "bot-inbox", &[said]);
        assert!(refusal.contains("names a client in "), "{refusal}");
        assert!(refusal.contains(by), "{refusal}");
        let (ok, told) = post(&h, "squads", &[said]);
        assert!(ok, "{told}");
    }
    let (ok, said) = post(&h, "bot-inbox", &["the megaquillonco job"]);
    assert!(ok, "a room matches whole words: {said}");
}

#[test]
fn a_post_0_13_0_refused_is_still_refused_through_the_command() {
    let (h, _) = both("#Zorb\nA+\n");
    for said in ["see #zorb", "a job"] {
        refused(&h, "bot-inbox", &[said]);
    }
}

#[test]
fn names_lists_may_be_left_out_beside_names_toml() {
    let (h, _) = both("Zorblat Widgets\n");
    guard_file(&h, "guarded = ['bot-inbox']\n");
    refused(&h, "bot-inbox", &["the quillon job"]);
    let (ok, said) = post(&h, "bot-inbox", &[NAMED]);
    assert!(ok, "that list is no longer named: {said}");
    fs::remove_file(h.home.path().join("config/names.toml")).unwrap();
    let (ok, said) = post(&h, "squads", &["a job"]);
    assert!(!ok && said.contains("cannot be used"), "{said}");
    let status = h.run(&["status"]);
    assert!(status.contains("brain posts in no room"), "{status}");
}

#[test]
fn a_names_toml_that_cannot_be_used_holds_guarded_rooms_only() {
    let (h, list) = both("Zorblat Widgets\n");
    let config = h.home.path().join("config/names.toml");
    for broken in ["source", "toml"] {
        if broken == "source" {
            fs::write(&list, "").unwrap();
        } else {
            fs::write(&config, "[[source]\nfiles = 'Quillon").unwrap();
        }
        let said = refused(&h, "bot-inbox", &["a job"]);
        let (ok, told) = post(&h, "squads", &["a job"]);
        assert!(ok, "{told}");
        let status = h.run(&["status"]);
        assert!(status.contains("no post goes into them: "), "{status}");
        for text in [said, status] {
            assert!(!text.to_lowercase().contains("quillon"), "{text}");
        }
    }
}

#[test]
fn a_gone_name_refuses_guarded_rooms_only() {
    let (h, list) = both("Zorblat Widgets\n");
    let (ok, said) = post(&h, "bot-inbox", &["a job"]);
    assert!(ok, "{said}");
    fs::write(list, "Ysolde\n").unwrap();
    let said = refused_again(&h, "bot-inbox");
    assert!(said.contains("is gone"), "{said}");
    assert!(!said.contains("names-seen"), "{said}");
    assert!(h.home.path().join("data/requests/names").is_file());
    let (ok, told) = post(&h, "squads", &["a job"]);
    assert!(ok, "{told}");
    let status = h.run(&["status"]);
    assert!(
        status.contains("no post goes into them: 1 name"),
        "{status}"
    );
    assert_eq!(
        status.matches("waits for your answer").count(),
        1,
        "{status}"
    );
    fs::write(h.home.path().join("data/names-seen"), "other").unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("no post goes into them: what brain remembers"),
        "{status}"
    );
}

#[test]
fn a_memory_with_no_names_toml_refuses() {
    let (h, _) = both("Zorblat Widgets\n");
    let (ok, said) = post(&h, "bot-inbox", &["a job"]);
    assert!(ok, "{said}");
    fs::remove_file(h.home.path().join("config/names.toml")).unwrap();
    let said = refused_again(&h, "bot-inbox");
    assert!(said.contains("names.toml is missing"), "{said}");
    assert!(!said.contains("names-seen"), "{said}");
    let (ok, told) = post(&h, "squads", &["a job"]);
    assert!(ok, "{told}");
    let status = h.run(&["status"]);
    assert!(status.contains("names.toml is missing"), "{status}");
}

/// A refusal in a room that holds a post already.
fn refused_again(h: &Home, room: &str) -> String {
    let had = held(h, room);
    let (ok, said) = post(h, room, &["a job"]);
    assert!(!ok && said.contains("refused: "), "{said}");
    assert_eq!(held(h, room), had);
    said
}

#[cfg(unix)]
#[test]
fn a_dangling_names_toml_is_a_file_that_cannot_be_used() {
    let (h, _) = both("Zorblat Widgets\n");
    let config = h.home.path().join("config/names.toml");
    fs::remove_file(&config).unwrap();
    std::os::unix::fs::symlink(h.home.path().join("gone.toml"), &config).unwrap();
    refused(&h, "bot-inbox", &["a job"]);
}

/// `reader` reads `room`, so an ask for it posted elsewhere is copied there.
fn reads(h: &Home, room: &str, reader: &str) {
    let (ok, said) = post(h, room, &["up", "--as", reader]);
    assert!(ok, "{said}");
    h.run(&["--now", T, "room", "new", "--room", room, "--as", reader]);
}

#[test]
fn a_copy_into_a_guarded_room_is_not_made_and_is_named() {
    let (h, _) = guarded();
    reads(&h, "lane-bot-ana", "ana");
    let (ok, said) = post(&h, "lane-bo", &[&format!("For ana: {NAMED}"), "--as", "bo"]);
    assert!(ok, "{said}");
    assert!(
        said.contains("not copied to lane-bot-ana: refused: names a client"),
        "{said}"
    );
    assert_eq!(held(&h, "lane-bo"), 1);
    assert_eq!(held(&h, "lane-bot-ana"), 1, "only its own post");
}

#[test]
fn a_copy_whose_original_room_names_a_client_is_not_made() {
    let (h, _) = guarded();
    reads(&h, "lane-bot-ana", "ana");
    let (ok, said) = post(&h, "zorblat-widgets", &["For ana: a job", "--as", "bo"]);
    assert!(ok, "{said}");
    assert!(
        said.contains("not copied to lane-bot-ana: refused"),
        "{said}"
    );
    assert_eq!(held(&h, "lane-bot-ana"), 1, "only its own post");
}

#[test]
fn room_post_refuses_a_listed_name_in_a_guarded_room() {
    let (h, _) = guarded();
    let mut bo = Mcp::start_as(&h, "bo");
    let (text, err) = bo.text("room_post", json!({"text": NAMED, "room": "bot-inbox"}));
    assert!(err, "{text}");
    assert!(text.contains("refused: names a client"), "{text}");
    assert_eq!(held(&h, "bot-inbox"), 0);
}

#[test]
fn an_unread_ask_that_names_a_client_stays_out_of_a_guarded_room() {
    let (h, _) = guarded();
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!("{text}\n[rooms]\nunread_asks = \"bot-inbox\"\n"),
    )
    .unwrap();
    let at = |now: &str, args: &[&str]| {
        let mut all = vec!["--now", now];
        all.extend_from_slice(args);
        h.run(&all)
    };
    at(T, &["unread-asks", "tick"]);
    reads(&h, "lane-ana", "ana");
    for (now, ask) in [
        ("2026-12-06T04:01:00Z", format!("For ana: {NAMED}")),
        (
            "2026-12-06T04:02:00Z",
            "For ana: the spring job".to_string(),
        ),
    ] {
        at(
            now,
            &["room", "post", "--room", "lane-bo", "--as", "bo", &ask],
        );
    }
    let ticked = at("2026-12-06T07:00:00Z", &["unread-asks", "tick"]);
    assert_eq!(ticked.trim(), "1 unread ask posted", "{ticked}");
    assert_eq!(held(&h, "bot-inbox"), 1);
}

#[test]
fn a_refusal_names_the_list_as_written_never_a_client_folder() {
    let h = home();
    client(&h, "zorblat-widgets", "Quillon\n");
    let all = clients(&h).join("*").join("names.txt");
    guard(&h, &["bot-inbox"], &[&all]);
    let matched = refused(&h, "bot-inbox", &["quillon called"]);
    // A folder with no list yet: the post names nobody, so the refusal must not either.
    fs::create_dir(clients(&h).join("vantablue")).unwrap();
    let unlisted = refused(&h, "bot-inbox", &["all quiet"]);
    for said in [matched, unlisted] {
        assert!(said.contains(&all.display().to_string()), "{said}");
        assert!(!said.contains("zorblat"), "{said}");
        assert!(!said.contains("vantablue"), "{said}");
    }
    // Two folders with no list are one line, which names neither.
    fs::create_dir(clients(&h).join("ultramarine")).unwrap();
    let status = h.run(&["status"]);
    let line = format!(
        "no post goes into them: {} is missing, empty or unreadable",
        all.display()
    );
    assert_eq!(status.matches(&line).count(), 1, "{status}");
    for folder in ["zorblat", "vantablue", "ultramarine"] {
        assert!(!status.contains(folder), "{status}");
    }
}

#[test]
fn a_folder_of_lists_holding_no_folder_refuses() {
    let h = home();
    fs::create_dir(clients(&h)).unwrap();
    fs::write(clients(&h).join("notes.md"), "x").unwrap();
    guard(
        &h,
        &["bot-inbox"],
        &[&clients(&h).join("*").join("names.txt")],
    );
    let said = refused(&h, "bot-inbox", &["a job"]);
    assert!(said.contains("matches no folder"), "{said}");
}

#[test]
fn status_says_which_rooms_are_guarded() {
    let (h, _) = guarded();
    let status = h.run(&["status"]);
    assert!(
        status.contains("brain refuses listed names in: bot-inbox, lane-bot*"),
        "{status}"
    );
}

#[test]
fn a_guard_file_that_is_not_toml_is_named_by_its_line() {
    let h = home();
    // A Windows path in double quotes is an escape TOML does not know.
    guard_file(
        &h,
        "guarded = ['bot-inbox']\nnames_lists = [\"C:\\Users\\x\"]\n",
    );
    let said = refused(&h, "squads", &["a job"]);
    assert!(said.contains("line 2"), "{said}");
    assert!(said.contains("single quotes"), "{said}");
    assert!(!said.contains(r"C:\Users\x"), "{said}");
}

#[test]
fn status_says_a_pattern_that_matches_no_folder() {
    let h = home();
    fs::create_dir(clients(&h)).unwrap();
    guard(
        &h,
        &["bot-inbox"],
        &[&clients(&h).join("*").join("names.txt")],
    );
    let status = h.run(&["status"]);
    assert!(status.contains("matches no folder"), "{status}");
}

#[test]
fn a_guard_file_missing_a_key_is_not_blamed_on_a_line() {
    let h = home();
    guard_file(&h, "names_lists = ['x']\n");
    let said = refused(&h, "squads", &["a job"]);
    assert!(said.contains("guarded and names_lists"), "{said}");
    assert!(!said.contains("line "), "{said}");
}

#[test]
fn a_status_line_of_the_guard_holds_no_control_character() {
    let h = home();
    let odd = h.home.path().join("zor\tblat").join("*").join("names.txt");
    guard(&h, &["bot-inbox"], &[&odd]);
    let status = h.run(&["status"]);
    assert!(status.contains("zor blat"), "{status}");
}

#[test]
fn a_record_name_refuses_a_guarded_post() {
    let h = home();
    guard(&h, &["bot-inbox"], &[]);
    let text = "[[source]]\nrecords = true\n";
    fs::write(h.home.path().join("config/names.toml"), text).unwrap();
    brain_hours::Hours::open(&h.home.path().join("data"))
        .unwrap()
        .client_add(&brain_hours::Client {
            id: "zorblat".into(),
            name: "Zorblat Widgets".into(),
            active: false,
        })
        .unwrap();
    let said = refused(&h, "bot-inbox", &[NAMED]);
    assert!(said.contains("records = true"), "{said}");
    assert!(!said.to_lowercase().contains("zorblat"), "{said}");
}
