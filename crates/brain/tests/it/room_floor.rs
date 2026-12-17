//! Rooms under a floor. A room is a folder of the vault, so the floor of `rooms/<name>` is the
//! floor of any other folder: a caller below it is given a shadow of the room that behaves as a
//! room nobody has posted in, and the real room is never written, read, counted or listed to it.
//! The vault is a law firm's: `matter-x` is a room floored at `commercial`, `lane-ana` and
//! `lane-bo` are open.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::json;

use super::Home;
use super::callers::{config_folder, firm, said, seat, typed};
use super::mcp::Mcp;

/// A word that is only in the floored room.
const MATTER: &str = "quokkamatter";
/// The room that is floored, and one nobody has made.
const FLOORED: &str = "matter-x";
const NEW: &str = "matter-new";

/// The firm, with `matter-x` holding the person's own post and floored at `commercial`.
fn matter() -> Home {
    let h = firm();
    h.run(&[
        "room",
        "post",
        &format!("The {MATTER} opened."),
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    floor_room(&h, FLOORED);
    h
}

/// Floors `rooms/<room>` at `commercial`, as the person does at a terminal.
fn floor_room(h: &Home, room: &str) {
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        &format!("rooms/{room}"),
        "--min-tier",
        "commercial",
    ]);
    let out = typed(set, &format!("yes rooms/{room}\n"));
    assert!(out.status.success(), "{}", said(&out));
}

fn consumer(h: &Home) -> (String, Mcp) {
    let id = seat(h, "consumer", config_folder("room-con").path());
    let m = Mcp::spawn(h, &[], &["--caller", &id]);
    (id, m)
}

fn commercial(h: &Home) -> (String, Mcp) {
    let id = seat(h, "commercial", config_folder("room-com").path());
    let m = Mcp::spawn(h, &[], &["--caller", &id]);
    (id, m)
}

/// `brain args` as the tool `id` runs it, with no terminal.
fn as_tool(h: &Home, id: &str, args: &[&str]) -> Output {
    let mut all = vec!["--caller", id];
    all.extend_from_slice(args);
    h.brain().args(&all).write_stdin("").output().unwrap()
}

/// Every file under `dir`, as paths relative to it.
fn files(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, &mut found);
    let mut out: Vec<String> = found
        .iter()
        .map(|p| {
            p.strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    out.sort();
    out
}

/// `text` with what differs between two runs made alike: ids, times, post file names, and the
/// name of the room.
fn alike(text: &str, room: &str) -> String {
    let id =
        regex::Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap();
    let id8 = regex::Regex::new(r#"id="[0-9a-f]{8}""#).unwrap();
    let stamp = regex::Regex::new(r"\d{8}T\d{6}Z").unwrap();
    let time = regex::Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ").unwrap();
    let text = id.replace_all(text, "ID");
    let text = id8.replace_all(&text, r#"id="ID""#);
    let text = stamp.replace_all(&text, "STAMP");
    let text = time.replace_all(&text, "TIME");
    text.replace(room, "ROOM")
}

fn rooms_dir(h: &Home) -> PathBuf {
    h.vault.path().join("rooms")
}

#[test]
fn a_consumer_post_to_a_floored_room_lands_in_the_shadow_and_never_in_the_real_room() {
    let h = matter();
    let real = files(&rooms_dir(&h).join(FLOORED));
    // The floor file and the person's one post.
    assert_eq!(real.len(), 2, "{real:?}");
    let (_, mut low) = consumer(&h);
    let (said_by_low, failed) = low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "A consumer line."}),
    );
    assert!(!failed, "{said_by_low}");
    // The real room is as it was: the post is in the shadow, which is nobody's room but the
    // caller's own.
    assert_eq!(files(&rooms_dir(&h).join(FLOORED)), real);
    let held = files(&rooms_dir(&h).join(".held"));
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].ends_with(&format!(
        "/{FLOORED}/{}",
        held[0].rsplit('/').next().unwrap()
    )));
    // The caller reads its own post back under the logical name, and nothing of the person's.
    let (back, _) = low.text("room_read", json!({"room": FLOORED}));
    assert!(back.contains("A consumer line."), "{back}");
    assert!(!back.contains(MATTER), "{back}");
    assert!(!back.contains(".held"), "{back}");
    assert!(!said_by_low.contains(".held"), "{said_by_low}");
    // A caller that meets the floor reads the real room: no consumer line in it.
    let (_, mut com) = commercial(&h);
    let (read, _) = com.text("room_read", json!({"room": FLOORED}));
    assert!(
        read.contains(MATTER) && !read.contains("A consumer line."),
        "{read}"
    );
}

#[test]
fn room_list_watch_and_the_reply_equal_those_of_a_new_room_byte_for_byte() {
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let post = |m: &mut Mcp, room: &str| {
        m.text(
            "room_post",
            json!({"room": room, "as": "pat", "text": "Same words, any room."}),
        )
    };
    let (floored, _) = post(&mut low, FLOORED);
    let (fresh, _) = post(&mut low, NEW);
    assert_eq!(alike(&floored, FLOORED), alike(&fresh, NEW));
    // The list shows the floored room as it shows the new one: one post, no more.
    let (list, _) = low.text("room_list", json!({}));
    let line = |room: &str| {
        list.lines()
            .find(|l| l.starts_with(&format!("{room}:")))
            .unwrap_or_else(|| panic!("no {room} in {list}"))
            .to_string()
    };
    assert_eq!(alike(&line(FLOORED), FLOORED), alike(&line(NEW), NEW));
    assert!(!list.contains(".held"), "{list}");
    // The CLI list is the same.
    let cli = |room: &str| {
        let out = as_tool(&h, &low_id, &["room", "list"]);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        alike(text.lines().find(|l| l.starts_with(room)).unwrap(), room)
    };
    assert_eq!(cli(FLOORED), cli(NEW));
    // A watch reads the caller's own shadow, and nothing of the real room.
    let watch = |room: &str| {
        let out = as_tool(
            &h,
            &low_id,
            &["room", "watch", "--room", room, "--as", "ana", "--once"],
        );
        assert!(out.status.success(), "{}", said(&out));
        alike(&String::from_utf8_lossy(&out.stdout), room)
    };
    let (floored, fresh) = (watch(FLOORED), watch(NEW));
    assert_eq!(floored, fresh);
    assert!(floored.contains("Same words, any room."), "{floored}");
    assert!(!floored.contains(MATTER), "{floored}");
}

#[test]
fn a_post_copied_toward_an_open_addressee_is_not_copied_and_names_no_floored_room() {
    let h = matter();
    // bo reads its own open lane room.
    h.run(&["room", "post", "up", "--room", "lane-bo", "--as", "bo"]);
    h.run(&["room", "new", "--room", "lane-bo", "--as", "bo"]);
    let (_, mut com) = commercial(&h);
    let (reply, failed) = com.text(
        "room_post",
        json!({"room": FLOORED, "as": "ana", "text": "For bo: the files are ready."}),
    );
    assert!(!failed, "{reply}");
    // The positive control: the same ask in an open room is copied to where bo reads.
    let (open, _) = com.text(
        "room_post",
        json!({"room": "squads", "as": "ana", "text": "For bo: the files are ready."}),
    );
    assert!(open.contains("Copied to lane-bo"), "{open}");
    // Written in the floored room, and copied nowhere that is open.
    assert!(!reply.contains("lane-bo"), "{reply}");
    let lane = files(&rooms_dir(&h).join("lane-bo"));
    assert_eq!(lane.len(), 2, "{lane:?}");
    // A consumer asking the same of the same room names nothing of it either.
    let (_, mut low) = consumer(&h);
    let (shadowed, _) = low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "For bo: please read this."}),
    );
    assert!(!shadowed.contains("lane-bo"), "{shadowed}");
    assert_eq!(files(&rooms_dir(&h).join("lane-bo")).len(), 2);
    // What the open room holds names nothing floored.
    for file in &lane {
        let opened = fs::read_to_string(rooms_dir(&h).join("lane-bo").join(file)).unwrap();
        assert!(!opened.contains(FLOORED), "{opened}");
    }
}

/// The stamps readers left, as (room line, reader line).
fn stamps(h: &Home) -> Vec<(String, String)> {
    let dir = h.home.path().join("data/room-readers");
    let mut out: Vec<(String, String)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "read"))
        .map(|e| {
            let text = fs::read_to_string(e.path()).unwrap();
            let mut lines = text.lines().skip(1);
            (
                lines.next().unwrap().to_string(),
                lines.next().unwrap().to_string(),
            )
        })
        .collect();
    out.sort();
    out
}

/// The name brain's reader files for `key` and `reader` have, worked out as the spec says: a hash
/// of the two, so a real room keeps the name it had before rooms were held.
fn reader_name(key: &str, reader: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("{key}\0{reader}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn a_floored_room_is_not_listed_or_read_by_a_caller_below_it_until_it_posts_there() {
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    // The caller below the floor sees what a vault without the room shows it.
    let (list, _) = low.text("room_list", json!({}));
    assert!(!list.contains(FLOORED), "{list}");
    let (list, _) = com.text("room_list", json!({}));
    assert!(list.contains(&format!("{FLOORED}: 1 post")), "{list}");
    for tool in ["room_read", "room_new"] {
        let (floored, _) = low.text(tool, json!({"room": FLOORED}));
        let (fresh, _) = low.text(tool, json!({"room": NEW}));
        assert_eq!(floored.replace(FLOORED, "ROOM"), fresh.replace(NEW, "ROOM"));
        assert!(!floored.contains(MATTER), "{floored}");
    }
    // The CLI answers the same.
    let cli = |args: &[&str]| {
        let out = as_tool(&h, &low_id, args);
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert!(!cli(&["room", "list"]).contains(FLOORED));
    assert_eq!(
        cli(&["room", "read", "--room", FLOORED]).replace(FLOORED, "ROOM"),
        cli(&["room", "read", "--room", NEW]).replace(NEW, "ROOM")
    );
    assert!(!cli(&["room", "read", "--room", FLOORED]).contains(MATTER));
    // The person lists it, and the shadow is theirs to read or move: it is not a room.
    let person = h.run(&["room", "list"]);
    assert!(
        person.contains(FLOORED) && !person.contains(".held"),
        "{person}"
    );
}

#[test]
fn a_report_slip_on_a_floored_room_equals_one_on_a_room_that_is_not_there() {
    let h = matter();
    let (_, mut low) = consumer(&h);
    let id = fs::read_dir(rooms_dir(&h).join(FLOORED))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "md"))
        .map(|p| {
            fs::read_to_string(p)
                .unwrap()
                .lines()
                .find_map(|l| l.strip_prefix("id: ").map(str::to_string))
                .unwrap()
        })
        .unwrap();
    let report = |m: &mut Mcp, room: &str| {
        m.text(
            "report_slip",
            json!({"room": room, "post": id, "owes": "ana"}),
        )
    };
    let (floored, _) = report(&mut low, FLOORED);
    let (fresh, _) = report(&mut low, NEW);
    assert_eq!(floored.replace(FLOORED, "ROOM"), fresh.replace(NEW, "ROOM"));
    assert!(!floored.contains("Recorded"), "{floored}");
    let (_, mut com) = commercial(&h);
    let (seen, _) = report(&mut com, FLOORED);
    assert!(seen.contains("Recorded as unread ask"), "{seen}");
}

#[test]
fn an_error_for_an_addressee_names_only_rooms_the_caller_meets() {
    let h = matter();
    // bo last read in the floored room, three hours before the post.
    h.run(&[
        "--now",
        "2026-12-17T08:00:00Z",
        "room",
        "new",
        "--room",
        FLOORED,
        "--as",
        "bo",
    ]);
    let post_as = |id: &str| {
        let out = as_tool(
            &h,
            id,
            &[
                "--now",
                "2026-12-17T11:30:00Z",
                "room",
                "post",
                "For bo: the files are ready.",
                "--room",
                "squads",
                "--as",
                "ana",
            ],
        );
        said(&out)
    };
    // The positive control: a caller that meets the floor is told where bo reads.
    let com = seat(&h, "commercial", config_folder("room-com-err").path());
    let told = post_as(&com);
    assert!(
        told.contains("bo has read nothing since") && told.contains(FLOORED),
        "{told}"
    );
    // The caller below it is told nothing of the room, and the post goes in.
    let low = seat(&h, "consumer", config_folder("room-con-err").path());
    let told = post_as(&low);
    assert!(
        !told.contains(FLOORED) && !told.contains("read nothing"),
        "{told}"
    );
    assert!(told.contains("rooms/squads/"), "{told}");
}

#[test]
fn a_seen_cursor_written_before_the_upgrade_still_holds() {
    let h = matter();
    // A second post, and a cursor as an earlier brain wrote it: the file named by the hash of
    // the room and the reader, holding the post already shown.
    h.run(&[
        "room",
        "post",
        "A second line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let shown: Vec<String> = fs::read_dir(rooms_dir(&h).join(FLOORED))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".md"))
        .collect();
    let first = shown
        .iter()
        .find(|n| {
            fs::read_to_string(rooms_dir(&h).join(FLOORED).join(n))
                .unwrap()
                .contains(MATTER)
        })
        .unwrap();
    let cursor = h
        .home
        .path()
        .join("data/rooms")
        .join(reader_name(FLOORED, "ana"));
    fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    fs::write(&cursor, format!("{first}\n")).unwrap();
    let (_, mut com) = commercial(&h);
    let (new, _) = com.text("room_new", json!({"room": FLOORED, "as": "ana"}));
    assert!(
        new.contains("A second line.") && !new.contains(MATTER),
        "{new}"
    );
}

#[test]
fn shadow_and_real_read_stamps_do_not_collide() {
    let h = matter();
    let (_, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    low.text("room_new", json!({"room": FLOORED, "as": "ana"}));
    com.text("room_new", json!({"room": FLOORED, "as": "ana"}));
    let stamps = stamps(&h);
    assert_eq!(stamps.len(), 2, "{stamps:?}");
    // The real room's stamp is keyed as it always was, the shadow's by where it is kept.
    assert!(stamps.iter().any(|(room, _)| room == FLOORED), "{stamps:?}");
    assert!(
        stamps
            .iter()
            .any(|(room, _)| room.starts_with(".held/") && room.ends_with(&format!("/{FLOORED}"))),
        "{stamps:?}"
    );
    // Two files of each kind: neither caller's reading overwrote the other's.
    let dir = h.home.path().join("data/room-readers");
    let locks = |ext: &str| {
        fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == ext))
            .count()
    };
    assert_eq!((locks("lock"), locks("read")), (2, 2));
    assert!(
        dir.join(format!("{}.read", reader_name(FLOORED, "ana")))
            .is_file()
    );
}

#[test]
fn a_search_finds_a_floored_rooms_post_only_for_a_caller_that_meets_the_floor() {
    let h = matter();
    h.run(&["index"]);
    let (_, mut low) = consumer(&h);
    let (_, mut com) = commercial(&h);
    let find = |m: &mut Mcp| {
        let (text, err) = m.text(
            "search_my_brain",
            json!({"query": MATTER, "include_rooms": true}),
        );
        assert!(!err, "{text}");
        text
    };
    assert!(find(&mut com).contains(MATTER), "{}", find(&mut com));
    assert!(!find(&mut low).contains(MATTER), "{}", find(&mut low));
}

#[test]
fn a_grep_finds_no_room_path_built_outside_the_resolver() {
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = Vec::new();
    sources(&src, &mut all);
    let mut found = Vec::new();
    for file in all {
        let name = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if name == "room.rs" || name == "doors.rs" {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        // What the file does, not what its tests do.
        let code = text.split("#[cfg(test)]").next().unwrap();
        for (n, line) in code.lines().enumerate() {
            let line = line.trim();
            if line.starts_with("//") {
                continue;
            }
            let builds = line.contains("room::folder")
                || line.contains("room::HELD")
                || line.contains("\".held")
                || line.contains("join(\"rooms\")")
                || line.contains("Path::new(\"rooms\")");
            // The watch of the whole rooms folder and the key a watch event names are the two
            // places that look at where rooms are without choosing a room's path.
            let allowed = name == "room_watch.rs" && line.contains("room::HELD");
            if builds && !allowed {
                found.push(format!("{name}:{}: {line}", n + 1));
            }
        }
        if name != "room_watch.rs" && name != "capture.rs" && !name.starts_with("import/") {
            for (n, line) in code.lines().enumerate() {
                if line.contains("room::ROOMS") {
                    found.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "room paths built outside the resolver:\n{}",
        found.join("\n")
    );
    // And the resolver's own `folder` is gone: a room's path comes from a place.
    let room = fs::read_to_string(src.join("room.rs")).unwrap();
    assert!(!room.contains("fn folder("), "room.rs still has folder()");
}

/// The key a reader's files for `room` are named by for the caller whose shadow of it exists:
/// the shadow's path under `rooms/`.
fn shadow_key(h: &Home, room: &str) -> String {
    let held = rooms_dir(h).join(".held");
    let digest = fs::read_dir(&held)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .next()
        .unwrap();
    format!(".held/{digest}/{room}")
}

/// Makes `holder` the one hearing `room` as `reader` in the room keyed `key`, as a join does.
fn hold(h: &Home, key: &str, reader: &str, holder: &str) {
    let at = h
        .home
        .path()
        .join("data/room-readers")
        .join(format!("{}.watch", reader_name(key, reader)));
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, format!("session:{holder}")).unwrap();
}

/// What `session` follows, as its MCP server writes it for `caller`.
fn follow(h: &Home, session: &str, reader: &str, caller: &str) {
    let dir = h.home.path().join("data/push");
    fs::create_dir_all(&dir).unwrap();
    let all =
        json!([{"kind": "room", "room": FLOORED, "as": reader, "named": false, "caller": caller}]);
    fs::write(dir.join(format!("{session}.json")), all.to_string()).unwrap();
}

#[test]
fn a_listener_hears_a_floored_room_only_as_the_caller_that_joined() {
    use super::listen::Listener;
    use std::time::Duration;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-listen").path());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "First shadow line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    follow(&h, "s-low", "ana-low", &low_id);
    follow(&h, "s-com", "ana-com", &com_id);
    for (reader, session) in [("ana-low", "s-low"), ("ana-com", "s-com")] {
        // Each join marked both rooms it could reach; the listener reads the one it is let into.
        hold(&h, FLOORED, reader, session);
        hold(&h, &shadow, reader, session);
    }
    let heard_low = Listener::start_as(&h, "s-low", &low_id);
    let heard_com = Listener::start_as(&h, "s-com", &com_id);
    h.run(&[
        "room",
        "post",
        "Fresh words for the matter.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    // The commercial listener hears the room as the person left it, and what is posted now.
    let mut heard = Vec::new();
    while !heard.iter().any(|l: &String| l.contains("Fresh words")) {
        heard.push(
            heard_com
                .next(Duration::from_secs(20))
                .expect("the commercial listener hears it"),
        );
    }
    assert!(heard.iter().any(|l| l.contains(MATTER)), "{heard:?}");
    assert!(
        heard.iter().all(|l| !l.contains("shadow line")),
        "{heard:?}"
    );
    // What the caller below the floor hears is its own shadow: the person's post is not in it.
    let line = heard_low
        .next(Duration::from_secs(20))
        .expect("the shadow's first line");
    assert!(
        line.contains("First shadow line.") && !line.contains("Fresh words"),
        "{line}"
    );
    assert!(heard_low.next(Duration::from_secs(2)).is_none());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Second shadow line."}),
    );
    let line = heard_low
        .next(Duration::from_secs(20))
        .expect("its own shadow, as it is posted");
    assert!(line.contains("Second shadow line."), "{line}");
    assert!(heard_com.next(Duration::from_secs(2)).is_none());
}

#[test]
fn an_antigravity_hook_reads_a_followed_floored_room_only_as_the_caller_that_joined() {
    use super::hook::step;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-hook").path());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "First shadow line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    follow(&h, "conv-low", "ana", &low_id);
    follow(&h, "conv-com", "ana2", &com_id);
    for (reader, conv) in [("ana", "conv-low"), ("ana2", "conv-com")] {
        hold(&h, FLOORED, reader, conv);
        hold(&h, &shadow, reader, conv);
    }
    h.run(&[
        "room",
        "post",
        "Fresh words for the matter.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let hook = |caller: &str, conversation: &str| -> String {
        let out = h
            .brain()
            .args([
                "hook",
                "--door",
                "antigravity",
                "--caller",
                caller,
                "prompt",
            ])
            .write_stdin(step(conversation, 1))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let com = hook(&com_id, "conv-com");
    assert!(com.contains("Fresh words for the matter."), "{com}");
    // The caller below the floor is given its own room, as it would a new one.
    let low = hook(&low_id, "conv-low");
    assert!(
        low.contains("First shadow line.") && !low.contains("Fresh words"),
        "{low}"
    );
    // A follow another caller joined is not this hook's to say, even in a conversation it shares.
    assert!(!hook(&low_id, "conv-com").contains("Fresh words"));
    assert!(!hook(&com_id, "conv-low").contains("First shadow line."));
}

#[test]
fn a_reader_in_another_callers_shadow_is_not_one_a_post_is_held_to() {
    use super::callers::seat_of;
    let h = matter();
    let a = seat(&h, "consumer", config_folder("room-a").path());
    let b = seat_of(&h, "google", config_folder("room-b").path());
    // bo reads the shadow of the floored room that b has, three hours and a half before the post.
    let out = as_tool(
        &h,
        &b,
        &[
            "--now",
            "2026-12-17T08:00:00Z",
            "room",
            "new",
            "--room",
            FLOORED,
            "--as",
            "bo",
        ],
    );
    assert!(out.status.success(), "{}", said(&out));
    let post = |id: &str| {
        let out = as_tool(
            &h,
            id,
            &[
                "--now",
                "2026-12-17T11:30:00Z",
                "room",
                "post",
                "For bo: the files are ready.",
                "--room",
                "squads",
                "--as",
                "ana",
            ],
        );
        said(&out)
    };
    // The positive control: b is told bo has read nothing since, in the room as b knows it.
    let told = post(&b);
    assert!(told.contains("bo has read nothing since"), "{told}");
    assert!(told.contains(FLOORED) && !told.contains(".held"), "{told}");
    // a is told nothing: bo reads no room a reaches.
    let told = post(&a);
    assert!(
        !told.contains("read nothing") && told.contains("rooms/squads/"),
        "{told}"
    );
}

#[test]
fn an_answer_goes_to_an_askers_floored_room_only_when_the_caller_meets_the_floor() {
    let h = matter();
    // bo reads its own lane room, which is floored, and asks ana in ana's.
    h.run(&["room", "post", "Hello.", "--room", "lane-bo", "--as", "bo"]);
    floor_room(&h, "lane-bo");
    h.run(&[
        "room",
        "post",
        "For ana: the matter is open.",
        "--room",
        "lane-ana",
        "--as",
        "bo",
    ]);
    let reply = |m: &mut Mcp| {
        m.text(
            "room_post",
            json!({"room": "lane-ana", "as": "ana", "text": "Yes, I will take it."}),
        )
        .0
    };
    let (_, mut com) = commercial(&h);
    let told = reply(&mut com);
    assert!(told.contains("Copied to lane-bo"), "{told}");
    let (_, mut low) = consumer(&h);
    let told = reply(&mut low);
    assert!(
        !told.contains("lane-bo") && !told.contains("Copied"),
        "{told}"
    );
    // The floored lane room holds the person's hello and the one answer, which the caller that
    // meets the floor made.
    let lane = files(&rooms_dir(&h).join("lane-bo"));
    assert_eq!(
        lane.iter().filter(|f| f.ends_with(".md")).count(),
        2,
        "{lane:?}"
    );
}

#[cfg(unix)]
#[test]
fn an_answer_is_not_copied_into_an_askers_room_that_is_a_link() {
    let h = matter();
    h.run(&["room", "post", "Hello.", "--room", "lane-bo", "--as", "bo"]);
    h.run(&[
        "room",
        "post",
        "For ana: the matter is open.",
        "--room",
        "lane-ana",
        "--as",
        "bo",
    ]);
    let away = h.vault.path().join("elsewhere");
    fs::rename(rooms_dir(&h).join("lane-bo"), &away).unwrap();
    std::os::unix::fs::symlink(&away, rooms_dir(&h).join("lane-bo")).unwrap();
    let (_, mut com) = commercial(&h);
    let (told, _) = com.text(
        "room_post",
        json!({"room": "lane-ana", "as": "ana", "text": "Yes, I will take it."}),
    );
    assert!(!told.contains("Copied"), "{told}");
    assert_eq!(
        files(&away).iter().filter(|f| f.ends_with(".md")).count(),
        1,
        "{:?}",
        files(&away)
    );
}

#[cfg(unix)]
#[test]
fn a_shadow_reached_through_a_link_is_refused_as_a_room_is() {
    let h = matter();
    let (_, mut low) = consumer(&h);
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "A line."}),
    );
    let held = rooms_dir(&h).join(".held");
    let away = h.vault.path().join("elsewhere");
    fs::rename(&held, &away).unwrap();
    std::os::unix::fs::symlink(&away, &held).unwrap();
    let (said, failed) = low.text("room_read", json!({"room": FLOORED}));
    assert!(failed && said.contains("is a link"), "{said}");
    assert!(!said.contains(".held"), "{said}");
}

#[test]
fn a_slip_report_on_a_post_in_the_callers_own_shadow_is_recorded_as_in_a_new_room() {
    let h = matter();
    let (_, mut low) = consumer(&h);
    let id_of = |text: &str| {
        text.split("id=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    };
    let mut said = Vec::new();
    for room in [FLOORED, NEW] {
        let (posted, _) = low.text(
            "room_post",
            json!({"room": room, "as": "pat", "text": "For ana: take it."}),
        );
        let (reported, _) = low.text(
            "report_slip",
            json!({"room": room, "post": id_of(&posted), "owes": "ana"}),
        );
        said.push(reported);
    }
    assert!(said[1].contains("Recorded as unread ask"), "{said:?}");
    let number = regex::Regex::new(r"unread ask \d+").unwrap();
    assert_eq!(
        number.replace(&said[0], "unread ask N"),
        number.replace(&said[1], "unread ask N")
    );
}

#[test]
fn a_running_watch_hears_a_post_in_its_shadow_by_the_event_and_not_by_the_reread() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    // A re-read a minute apart, so only the event can have woken it in time.
    let mut watch = h
        .command()
        .args([
            "--caller", &low_id, "room", "watch", "--room", FLOORED, "--as", "ana",
        ])
        .env("BRAIN_TEST_REREAD_MS", "60000")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(watch.stderr.take().unwrap());
    let mut ready = String::new();
    while !ready.starts_with("watching") {
        ready.clear();
        assert!(
            err.read_line(&mut ready).unwrap() > 0,
            "it never said it was watching"
        );
    }
    std::thread::spawn(move || for _ in err.lines() {});
    let (tx, lines) = std::sync::mpsc::channel();
    let out = BufReader::new(watch.stdout.take().unwrap());
    std::thread::spawn(move || {
        for l in out.lines() {
            if tx.send(l.unwrap()).is_err() {
                break;
            }
        }
    });
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Heard by event."}),
    );
    let line = lines.recv_timeout(Duration::from_secs(15));
    let _ = watch.kill();
    let _ = watch.wait();
    let line = line.expect("the shadow post woke the watch");
    assert!(
        line.contains("Heard by event.") && !line.contains(MATTER),
        "{line}"
    );
}

#[test]
fn a_follow_one_caller_joined_is_not_heard_by_a_listener_or_hook_of_another() {
    use super::hook::step;
    use super::listen::Listener;
    use std::time::Duration;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-cross").path());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "First shadow line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    // Each session carries a follow that the other caller joined, and no read cursor.
    follow(&h, "s-com", "zed", &com_id);
    follow(&h, "s-low", "zoe", &low_id);
    for (reader, session) in [("zed", "s-com"), ("zoe", "s-low")] {
        hold(&h, FLOORED, reader, session);
        hold(&h, &shadow, reader, session);
    }
    let hook = |caller: &str, conversation: &str| -> String {
        let out = h
            .brain()
            .args([
                "hook",
                "--door",
                "antigravity",
                "--caller",
                caller,
                "prompt",
            ])
            .write_stdin(step(conversation, 1))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let below = hook(&low_id, "s-com");
    assert!(!below.contains("shadow line"), "{below}");
    let above = hook(&com_id, "s-low");
    assert!(!above.contains(MATTER), "{above}");
    let low_ear = Listener::start_as(&h, "s-com", &low_id);
    let com_ear = Listener::start_as(&h, "s-low", &com_id);
    assert!(low_ear.next(Duration::from_secs(3)).is_none());
    assert!(com_ear.next(Duration::from_secs(3)).is_none());
}

#[test]
fn a_damaged_post_in_a_shadow_is_named_by_the_room_and_never_by_the_shadow() {
    let h = matter();
    let (_id, mut low) = consumer(&h);
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "A line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    fs::write(
        rooms_dir(&h)
            .join(&shadow)
            .join("20261217T000000Z-broken.md"),
        b"\xff\xfe",
    )
    .unwrap();
    let (read, _) = low.text("room_read", json!({"room": FLOORED}));
    assert!(read.contains("unreadable"), "{read}");
    assert!(
        read.contains("rooms/matter-x/20261217T000000Z-broken.md"),
        "{read}"
    );
    assert!(!read.contains(".held"), "{read}");
}
