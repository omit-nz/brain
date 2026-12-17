//! Rooms under a floor. A room is a folder of the vault, so the floor of `rooms/<name>` is the
//! floor of any other folder: a caller below it is given a shadow of the room that behaves as a
//! room nobody has posted in, and the real room is never written, read, counted or listed to it.
//! The vault is a law firm's: `matter-x` is a room floored at `commercial`, `lane-ana` and
//! `lane-bo` are open.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::json;
use sha2::{Digest, Sha256};

use super::Home;
use super::callers::{config_folder, firm, folder_of, said, seat, server_of, typed};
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
    floor_room_at(h, room, "commercial");
}

fn floor_room_at(h: &Home, room: &str, tier: &str) {
    let mut set = h.command();
    set.args(["floor", "set", &format!("rooms/{room}"), "--min-tier", tier]);
    let out = typed(set, &format!("yes rooms/{room}\n"));
    assert!(out.status.success(), "{}", said(&out));
}

fn consumer(h: &Home) -> (String, Mcp) {
    let id = seat(h, "consumer", config_folder("room-con").path());
    let m = server_of(h, &id);
    (id, m)
}

fn commercial(h: &Home) -> (String, Mcp) {
    let id = seat(h, "commercial", config_folder("room-com").path());
    let m = server_of(h, &id);
    (id, m)
}

/// `brain args` as the tool `id` runs it, with no terminal.
fn as_tool(h: &Home, id: &str, args: &[&str]) -> Output {
    let mut all = vec!["--caller", id];
    all.extend_from_slice(args);
    h.brain()
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(&all)
        .write_stdin("")
        .output()
        .unwrap()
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
    // The positive control: the same ask in an open room by a caller whose posts carry no stamp is
    // copied to where bo reads.
    let (_, mut low) = consumer(&h);
    let (open, _) = low.text(
        "room_post",
        json!({"room": "squads", "as": "pat", "text": "For bo: the files are ready."}),
    );
    assert!(open.contains("Copied to lane-bo"), "{open}");
    // A commercial caller's post is read as at least its tier, so no open room gets a copy of it.
    let (stamped, _) = com.text(
        "room_post",
        json!({"room": "squads", "as": "ana", "text": "For bo: the files are ready."}),
    );
    assert!(!stamped.contains("lane-bo"), "{stamped}");
    // Written in the floored room, and copied nowhere that is open.
    assert!(!reply.contains("lane-bo"), "{reply}");
    let lane = files(&rooms_dir(&h).join("lane-bo"));
    assert_eq!(lane.len(), 2, "{lane:?}");
    // A consumer asking the same of the same room names nothing of it either.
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
fn a_room_holding_only_posts_above_the_caller_is_not_listed() {
    let h = matter();
    let (_, mut com) = commercial(&h);
    let (reply, failed) = com.text(
        "room_post",
        json!({"room": NEW, "as": "ana", "text": "A commercial line."}),
    );
    assert!(!failed, "{reply}");
    let (low_id, mut low) = consumer(&h);
    // A room nobody has posted in keeps nothing from anyone, and is listed as it was.
    h.put("rooms/matter-bare/readme.txt", "x\n");
    let (list, _) = low.text("room_list", json!({}));
    assert!(!list.contains(NEW), "{list}");
    assert!(list.contains("matter-bare: 0 posts"), "{list}");
    let cli = as_tool(&h, &low_id, &["room", "list"]);
    assert!(!said(&cli).contains(NEW), "{}", said(&cli));
    // The positive control: the caller that meets the stamp is told of it.
    let (list, _) = com.text("room_list", json!({}));
    assert!(list.contains(&format!("{NEW}: 1 post")), "{list}");
    // A post the consumer may read brings the room back, counted without the other.
    h.run(&[
        "room",
        "post",
        "An open line.",
        "--room",
        NEW,
        "--as",
        "riley-lane",
    ]);
    let (list, _) = low.text("room_list", json!({}));
    assert!(list.contains(&format!("{NEW}: 1 post")), "{list}");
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
                || line.contains("Path::new(\"rooms\")")
                || line.contains("Place::real(");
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
pub(super) fn hold(h: &Home, key: &str, reader: &str, holder: &str) {
    let at = h
        .home
        .path()
        .join("data/room-readers")
        .join(format!("{}.watch", reader_name(key, reader)));
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, format!("session:{holder}")).unwrap();
}

/// What `session` follows, each as a caller, a room and the name it is read under: as its MCP
/// server writes it for the caller, or as the release before a follow named a caller wrote it,
/// for none.
fn follows_by(h: &Home, session: &str, all: &[(Option<&str>, &str, &str)]) {
    let dir = h.home.path().join("data/push");
    fs::create_dir_all(&dir).unwrap();
    let all: Vec<_> = all
        .iter()
        .map(|(caller, room, reader)| {
            let mut f = json!({"kind": "room", "room": room, "as": reader, "named": false});
            if let Some(caller) = caller {
                f["caller"] = json!(caller);
            }
            f
        })
        .collect();
    fs::write(dir.join(format!("{session}.json")), json!(all).to_string()).unwrap();
}

/// What `session` follows for one caller: each a room and the name it is read under.
pub(super) fn follows(h: &Home, session: &str, caller: Option<&str>, rooms: &[(&str, &str)]) {
    let all: Vec<_> = rooms.iter().map(|(r, n)| (caller, *r, *n)).collect();
    follows_by(h, session, &all);
}

/// `session` follows the floored room under `reader`, as its MCP server writes it for `caller`.
fn follow(h: &Home, session: &str, reader: &str, caller: &str) {
    follows(h, session, Some(caller), &[(FLOORED, reader)]);
}

/// What an Antigravity `prompt` hook did for `conversation`, as the tool `caller` runs it.
fn agy_prompt_run(h: &Home, caller: &str, conversation: &str) -> Output {
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", folder_of(h, caller))
        .args([
            "hook",
            "--door",
            "antigravity",
            "--caller",
            caller,
            "prompt",
        ])
        .write_stdin(super::hook::step(conversation, 1))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    out
}

/// The lines an Antigravity `prompt` hook says for `conversation`.
pub(super) fn agy_prompt(h: &Home, caller: &str, conversation: &str) -> String {
    String::from_utf8_lossy(&agy_prompt_run(h, caller, conversation).stdout).into_owned()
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
    // The next line the shadow's listener hears is its own caller's, never the person's.
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Second shadow line."}),
    );
    let line = heard_low
        .next(Duration::from_secs(20))
        .expect("its own shadow, as it is posted");
    assert!(line.contains("Second shadow line."), "{line}");
    // The commercial listener is still reading: it hears the person again, and no shadow line
    // before it.
    h.run(&[
        "room",
        "post",
        "Closing words.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let lines = listener_until(&heard_com, "Closing words.", 20)
        .expect("the commercial listener went on reading");
    assert!(
        lines.iter().all(|l| !l.contains("shadow line")),
        "{lines:?}"
    );
}

#[test]
fn an_antigravity_hook_reads_a_followed_floored_room_only_as_the_caller_that_joined() {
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
    let hook = |caller: &str, conversation: &str| agy_prompt(&h, caller, conversation);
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
    // Not an open asker, so nothing is copied and no failed copy is reported.
    assert!(!told.contains("lane-bo"), "{told}");
    assert_eq!(
        files(&away).iter().filter(|f| f.ends_with(".md")).count(),
        1,
        "{:?}",
        files(&away)
    );
}

#[cfg(unix)]
#[test]
fn a_room_that_fails_recovers_and_fails_again_is_said_each_time_it_fails() {
    let h = matter();
    h.run(&[
        "room",
        "post",
        "Opening line.",
        "--room",
        NEW,
        "--as",
        "riley-lane",
    ]);
    let watch = Watching::start(&h, &watch_args(NEW, "ana", &["--peek"]));
    let (room, away) = (rooms_dir(&h).join(NEW), h.vault.path().join("elsewhere"));
    let said_times = |w: &Watching| w.said().matches("not hearing matter-new").count();
    let until = |w: &Watching, n: usize| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while said_times(w) < n {
            assert!(
                std::time::Instant::now() < end,
                "said {} of {n}: {}",
                said_times(w),
                w.said()
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    // The room becomes a link, and is said not to be heard.
    fs::rename(&room, &away).unwrap();
    std::os::unix::fs::symlink(&away, &room).unwrap();
    fs::write(away.join("kick-1"), "").unwrap();
    until(&watch, 1);
    // It is a room again, and heard.
    fs::remove_file(&room).unwrap();
    fs::rename(&away, &room).unwrap();
    h.run(&[
        "room",
        "post",
        "Back again.",
        "--room",
        NEW,
        "--as",
        "riley-lane",
    ]);
    assert!(
        watch.heard_until("Back again.", 20).is_some(),
        "{}",
        watch.said()
    );
    // And fails again: said again.
    fs::rename(&room, &away).unwrap();
    std::os::unix::fs::symlink(&away, &room).unwrap();
    fs::write(away.join("kick-2"), "").unwrap();
    until(&watch, 2);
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
        .env("CLAUDE_CONFIG_DIR", folder_of(&h, &low_id))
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
fn a_follow_written_before_the_upgrade_is_read_through_the_asker_of_the_listener_and_hook_that_hears_it()
 {
    use super::listen::Listener;
    use std::time::Duration;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-old").path());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "First shadow line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    // The release before wrote a follow with no caller: both sessions' follows are of that kind.
    for (reader, session) in [("ana-low", "s-low"), ("ana-com", "s-com")] {
        follows(&h, session, None, &[(FLOORED, reader)]);
        hold(&h, FLOORED, reader, session);
        hold(&h, &shadow, reader, session);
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
    // A hook hears it through its own asker: the room as the person left it for a seat that
    // meets the floor, the seat's shadow for one that does not.
    for (reader, conv) in [("hook-com", "conv-com"), ("hook-low", "conv-low")] {
        follows(&h, conv, None, &[(FLOORED, reader)]);
        hold(&h, FLOORED, reader, conv);
        hold(&h, &shadow, reader, conv);
    }
    let com = agy_prompt(&h, &com_id, "conv-com");
    assert!(com.contains("Fresh words for the matter."), "{com}");
    let low_said = agy_prompt(&h, &low_id, "conv-low");
    assert!(
        low_said.contains("First shadow line.") && !low_said.contains("Fresh words"),
        "{low_said}"
    );
    let com_ear = Listener::start_as(&h, "s-com", &com_id);
    let low_ear = Listener::start_as(&h, "s-low", &low_id);
    let mut heard = Vec::new();
    while !heard.iter().any(|l: &String| l.contains("Fresh words")) {
        heard.push(
            com_ear
                .next(Duration::from_secs(20))
                .expect("the commercial listener hears its pre-upgrade follow"),
        );
    }
    let line = low_ear
        .next(Duration::from_secs(20))
        .expect("the shadow's first line");
    assert!(
        line.contains("First shadow line.") && !line.contains("Fresh words"),
        "{line}"
    );
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Second shadow line."}),
    );
    let line = low_ear
        .next(Duration::from_secs(20))
        .expect("its own shadow, as it is posted");
    assert!(
        line.contains("Second shadow line.") && !line.contains(MATTER),
        "{line}"
    );
}

#[test]
fn a_follow_whose_floor_tightened_between_the_join_and_the_start_hears_the_shadow_and_says_so() {
    use super::listen::Listener;
    let h = matter();
    let (com_id, mut com) = commercial(&h);
    // The join marked the room as it was then, and the floor has risen since.
    follows(&h, "s-com", Some(&com_id), &[(FLOORED, "ana")]);
    follows(&h, "conv-com", Some(&com_id), &[(FLOORED, "hook")]);
    hold(&h, FLOORED, "ana", "s-com");
    hold(&h, FLOORED, "hook", "conv-com");
    floor_room_at(&h, FLOORED, "owner");
    com.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Own shadow line."}),
    );
    let out = agy_prompt_run(&h, &com_id, "conv-com");
    let (said, err) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        said.contains("Own shadow line.") && !said.contains(MATTER),
        "{said}"
    );
    assert!(err.contains("is not open to this reader any more"), "{err}");
    let ear = Listener::start_as(&h, "s-com", &com_id);
    assert!(
        ear.said().contains("is not open to this reader any more"),
        "{}",
        ear.said()
    );
    assert!(!ear.said().contains("took over"), "{}", ear.said());
    let lines = listener_until(&ear, "Own shadow line.", 20).expect("the shadow, heard");
    assert!(lines.iter().all(|l| !l.contains(MATTER)), "{lines:?}");
}

#[test]
fn a_hook_takes_no_mark_in_an_open_room_a_follow_never_joined() {
    let h = matter();
    let (com_id, _) = commercial(&h);
    // `matter-new` was never joined, so nothing marked it for this conversation; `open-lane` was.
    follows(
        &h,
        "conv-com",
        Some(&com_id),
        &[(NEW, "ana"), ("open-lane", "ana")],
    );
    hold(&h, "open-lane", "ana", "conv-com");
    for room in [NEW, "open-lane"] {
        h.run(&[
            "room",
            "post",
            &format!("A line in {room}."),
            "--room",
            room,
            "--as",
            "riley-lane",
        ]);
    }
    let said = agy_prompt(&h, &com_id, "conv-com");
    assert!(said.contains("A line in open-lane."), "{said}");
    assert!(!said.contains("A line in matter-new."), "{said}");
    let mark = h
        .home
        .path()
        .join("data/room-readers")
        .join(format!("{}.watch", reader_name(NEW, "ana")));
    assert!(
        !mark.exists(),
        "the hook took a mark in a room it never joined"
    );
}

#[test]
fn a_follow_one_caller_joined_is_not_heard_by_a_listener_or_hook_of_another() {
    use super::listen::Listener;
    let h = matter();
    let (low_id, mut low) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-cross").path());
    low.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "First shadow line."}),
    );
    let shadow = shadow_key(&h, FLOORED);
    // Each session carries a follow that the other caller joined, and no read cursor.
    // Each also follows, as the caller that runs its listener or hook, an open room that shows
    // the listener or hook read what it was given.
    follows_by(
        &h,
        "s-com",
        &[
            (Some(&com_id), FLOORED, "zed"),
            (Some(&low_id), NEW, "zed-open"),
        ],
    );
    follows_by(
        &h,
        "s-low",
        &[
            (Some(&low_id), FLOORED, "zoe"),
            (Some(&com_id), NEW, "zoe-open"),
        ],
    );
    for (reader, session) in [("zed", "s-com"), ("zoe", "s-low")] {
        hold(&h, FLOORED, reader, session);
        hold(&h, &shadow, reader, session);
    }
    hold(&h, NEW, "zed-open", "s-com");
    hold(&h, NEW, "zoe-open", "s-low");
    h.run(&[
        "room",
        "post",
        "An open line.",
        "--room",
        NEW,
        "--as",
        "riley-lane",
    ]);
    let hook = |caller: &str, conversation: &str| agy_prompt(&h, caller, conversation);
    // Each hook says what its own caller joined, the open line, and nothing of the other's room.
    let below = hook(&low_id, "s-com");
    assert!(
        below.contains("An open line.") && !below.contains("shadow line"),
        "{below}"
    );
    let above = hook(&com_id, "s-low");
    assert!(
        above.contains("An open line.") && !above.contains(MATTER),
        "{above}"
    );
    let low_ear = Listener::start_as(&h, "s-com", &low_id);
    let com_ear = Listener::start_as(&h, "s-low", &com_id);
    h.run(&[
        "room",
        "post",
        "A second open line.",
        "--room",
        NEW,
        "--as",
        "riley-lane",
    ]);
    for ear in [&low_ear, &com_ear] {
        let lines = listener_until(ear, "A second open line.", 20).expect("the listener reads");
        assert!(
            lines
                .iter()
                .all(|l| !l.contains("shadow line") && !l.contains(MATTER)),
            "{lines:?}"
        );
    }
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

/// The token a `room_join` reply's command carries.
fn token_in(reply: &str) -> String {
    reply
        .split("--follow=")
        .nth(1)
        .unwrap_or_else(|| panic!("no --follow in {reply}"))
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

/// `brain room watch` as a Monitor runs it, with `extra` after the room and the reader.
fn watch_args<'a>(room: &'a str, reader: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["room", "watch", "--room", room, "--as", reader];
    args.extend_from_slice(extra);
    args
}

/// The config folder of whoever a watch is let in as: the caller its `--caller` names, or the one
/// its `--follow` token was printed for. Empty, as unset, for neither.
fn folder_behind(h: &Home, args: &[&str]) -> String {
    if let Some(at) = args.iter().position(|a| *a == "--caller") {
        return folder_of(h, args[at + 1]);
    }
    let Some(token) = args.iter().find_map(|a| a.strip_prefix("--follow=")) else {
        return String::new();
    };
    let hash: String = Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let caller: Option<String> = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT caller FROM watch_tokens WHERE hash = ?1",
            [hash],
            |r| r.get(0),
        )
        .unwrap_or_default();
    caller.map_or_else(String::new, |id| folder_of(h, &id))
}

/// A watch left running: what it prints, line by line, and what it says on stderr.
struct Watching {
    child: std::process::Child,
    lines: std::sync::mpsc::Receiver<String>,
    said: std::sync::Arc<std::sync::Mutex<String>>,
}

impl Watching {
    fn start(h: &Home, args: &[&str]) -> Watching {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let mut child = h
            .command()
            .env("CLAUDE_CONFIG_DIR", folder_behind(h, args))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        let out = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for l in out.lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let said = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let (err, sink) = (BufReader::new(child.stderr.take().unwrap()), said.clone());
        std::thread::spawn(move || {
            for l in err.lines().map_while(Result::ok) {
                let mut s = sink.lock().unwrap();
                s.push_str(&l);
                s.push('\n');
            }
        });
        let w = Watching { child, lines, said };
        w.until_said("watching");
        w
    }

    fn until_said(&self, what: &str) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !self.said().contains(what) {
            assert!(
                std::time::Instant::now() < end,
                "never said {what}: {}",
                self.said()
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn said(&self) -> String {
        self.said.lock().unwrap().clone()
    }

    /// Whether a line holding `text` is printed within `secs`.
    fn hears(&self, text: &str, secs: u64) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            match self.lines.recv_timeout(left) {
                Ok(l) if l.contains(text) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// Every line printed up to and including the first that holds `text`, once it comes within
    /// `secs`; none if it does not.
    fn heard_until(&self, text: &str, secs: u64) -> Option<Vec<String>> {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        let mut heard = Vec::new();
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            let line = self.lines.recv_timeout(left).ok()?;
            let found = line.contains(text);
            heard.push(line);
            if found {
                return Some(heard);
            }
        }
        None
    }

    /// Whether it ended within `secs`.
    fn ended(&mut self, secs: u64) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < end {
            if self.child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What a watch run to its end printed and said, and whether it succeeded.
fn watch_out(h: &Home, args: &[&str]) -> (bool, String, String) {
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", folder_behind(h, args))
        .args(args)
        .write_stdin("")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_commercial_caller_on_the_unhooked_path_watches_its_real_room_through_the_token() {
    let h = matter();
    let (_id, mut com) = commercial(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    assert!(joined.contains(MATTER), "{joined}");
    let token = token_in(&joined);
    // The token is never printed apart from the command it is in.
    assert!(!joined.contains("--caller"), "{joined}");
    h.run(&[
        "room",
        "post",
        "Second quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let follow = format!("--follow={token}");
    let (ok, said, err) = watch_out(
        &h,
        &watch_args(FLOORED, "ana", &[&follow, "--once", "--peek"]),
    );
    assert!(
        ok && said.contains("Second quokkamatter line."),
        "{said} {err}"
    );
    // Without it the same watch is no one in particular, and `--as` picks no one: it is given the
    // shadow, which holds nothing, and never the real room.
    let bare = Watching::start(&h, &watch_args(FLOORED, "ana", &["--peek"]));
    // It is reading: a post in the shadow of a caller brain cannot place is heard, and nothing of
    // the real room is among the lines it comes after.
    let mut nobody = Mcp::spawn(&h, &[], &[]);
    nobody.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "A line in no one's shadow."}),
    );
    let heard = bare
        .heard_until("A line in no one's shadow.", 20)
        .unwrap_or_else(|| panic!("the bare watch heard nothing: {:?}", bare.said()));
    assert!(heard.iter().all(|l| !l.contains(MATTER)), "{heard:?}");
}

#[test]
fn a_follow_token_used_with_another_room_or_reader_is_refused() {
    let h = matter();
    let (_id, mut com) = commercial(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let follow = format!("--follow={}", token_in(&joined));
    for args in [
        watch_args("lane-ana", "ana", &[&follow, "--once", "--peek"]),
        watch_args(FLOORED, "bo", &[&follow, "--once", "--peek"]),
        watch_args(
            FLOORED,
            "ana",
            &[&follow, "--room", "lane-ana", "--once", "--peek"],
        ),
    ] {
        let (ok, said, err) = watch_out(&h, &args);
        assert!(!ok && said.is_empty(), "{args:?}: {said}");
        assert!(
            err.contains("not for that room and reader"),
            "{args:?}: {err}"
        );
        assert!(!err.contains(MATTER), "{err}");
    }
}

#[test]
fn an_unknown_expired_mismatched_or_revoked_follow_token_watches_nothing_and_says_so_on_stderr() {
    let h = matter();
    let (id, mut com) = commercial(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let token = token_in(&joined);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let lapsing = format!("--follow={}", token_in(&joined));
    h.run(&[
        "room",
        "post",
        "Another quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let follow = format!("--follow={token}");
    let unknown = "--follow=00112233445566778899aabbccddeeff";
    let attempts = [
        ("unknown", None, "ana", unknown, "unknown or has expired"),
        (
            "mismatched",
            None,
            "bo",
            follow.as_str(),
            "not for that room and reader",
        ),
        // A day and more after the join, with no read between.
        (
            "expired",
            Some("2027-01-20T00:00:00Z"),
            "ana",
            lapsing.as_str(),
            "unknown or has expired",
        ),
    ];
    for (what, now, reader, flag, says) in attempts {
        let mut args = Vec::new();
        if let Some(now) = now {
            args.extend(["--now", now]);
        }
        args.extend(watch_args(FLOORED, reader, &[flag, "--once", "--peek"]));
        let (ok, said, err) = watch_out(&h, &args);
        assert!(!ok && said.is_empty(), "{what}: {said}");
        assert!(err.contains(says), "{what}: {err}");
        assert!(!err.contains(MATTER), "{what}: {err}");
    }
    // Good, until its caller is revoked.
    let (ok, said, _) = watch_out(
        &h,
        &watch_args(FLOORED, "ana", &[&follow, "--once", "--peek"]),
    );
    assert!(ok && said.contains("Another quokkamatter line."), "{said}");
    let out = h
        .brain()
        .args(["callers", "revoke", &super::callers::digest(&id)])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said_of(&out));
    let (ok, said, err) = watch_out(
        &h,
        &watch_args(FLOORED, "ana", &[&follow, "--once", "--peek"]),
    );
    assert!(!ok && said.is_empty(), "{said}");
    assert!(err.contains("no longer connected"), "{err}");
}

fn said_of(out: &Output) -> String {
    said(out)
}

#[test]
fn room_leave_by_a_consumer_leaves_a_commercial_callers_token_and_answers_the_same_whether_or_not_it_existed()
 {
    let h = matter();
    let (_, mut com) = commercial(&h);
    let (_, mut low) = consumer(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let follow = format!("--follow={}", token_in(&joined));
    let leave = |m: &mut Mcp| {
        m.text("room_leave", json!({"room": FLOORED, "as": "ana"}))
            .0
    };
    let with_a_token = leave(&mut low);
    assert!(with_a_token.contains("not following"), "{with_a_token}");
    h.run(&[
        "room",
        "post",
        "Third quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let (ok, said, err) = watch_out(
        &h,
        &watch_args(FLOORED, "ana", &[&follow, "--once", "--peek"]),
    );
    assert!(
        ok && said.contains("Third quokkamatter line."),
        "{said} {err}"
    );
    // The caller that joined leaves, and the token goes with the follow.
    assert_eq!(leave(&mut com), format!("Left {FLOORED}."));
    let (ok, said, err) = watch_out(
        &h,
        &watch_args(FLOORED, "ana", &[&follow, "--once", "--peek"]),
    );
    assert!(
        !ok && said.is_empty() && err.contains("unknown or has expired"),
        "{said} {err}"
    );
    assert_eq!(leave(&mut low), with_a_token);
    assert!(leave(&mut com).contains("not following"));
}

#[test]
fn room_leave_by_a_session_id_removes_only_the_follow_the_caller_joined() {
    let h = matter();
    let (low_id, _) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-leave").path());
    follow(&h, "conv-a", "ana", &com_id);
    let as_agy = |id: &str| {
        let folder = folder_of(&h, id);
        let env = [("CLAUDE_CONFIG_DIR", folder.as_str())];
        Mcp::through(&h, "antigravity", &env, &["--caller", id])
    };
    let leave = |m: &mut Mcp| {
        m.text(
            "room_leave",
            json!({"room": FLOORED, "as": "ana", "session": "conv-a"}),
        )
        .0
    };
    let held = || fs::read_to_string(h.home.path().join("data/push/conv-a.json")).unwrap();
    let told = leave(&mut as_agy(&low_id));
    assert!(
        told.contains("not following") && held().contains(&com_id),
        "{told} {}",
        held()
    );
    // The same words, the follow there or not.
    assert_eq!(
        told,
        leave(&mut as_agy(&seat(
            &h,
            "consumer",
            config_folder("room-con2").path()
        )))
    );
    assert_eq!(leave(&mut as_agy(&com_id)), format!("Left {FLOORED}."));
    assert!(!held().contains(&com_id), "{}", held());
}

#[test]
fn a_token_idle_for_24_hours_expires_and_each_read_pass_slides_it() {
    let h = matter();
    let id = seat(&h, "commercial", config_folder("room-com-slide").path());
    let join = |reader: &str| {
        let mut m = Mcp::spawn(
            &h,
            &[("CLAUDE_CONFIG_DIR", &folder_of(&h, &id))],
            &["--now", "2026-12-17T08:00:00Z", "--caller", &id],
        );
        token_in(
            &m.text("room_join", json!({"room": FLOORED, "as": reader}))
                .0,
        )
    };
    let (read, idle) = (join("ana"), join("bo"));
    h.run(&[
        "room",
        "post",
        "Fourth quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let at = |now: &str, reader: &str, token: &str| {
        let follow = format!("--follow={token}");
        let mut args = vec!["--now", now];
        args.extend(watch_args(FLOORED, reader, &[&follow, "--once", "--peek"]));
        watch_out(&h, &args)
    };
    // Each read starts the day again: 23, 46 and 69 hours on from the join all hold.
    for now in [
        "2026-12-18T07:00:00Z",
        "2026-12-19T06:00:00Z",
        "2026-12-20T05:00:00Z",
    ] {
        let (ok, said, err) = at(now, "ana", &read);
        assert!(
            ok && said.contains("Fourth quokkamatter line."),
            "{now}: {said} {err}"
        );
    }
    // The one never read has idled a day and more.
    let (ok, said, err) = at("2026-12-18T09:00:00Z", "bo", &idle);
    assert!(
        !ok && said.is_empty() && err.contains("unknown or has expired"),
        "{said} {err}"
    );
}

#[test]
fn a_token_tried_for_another_reader_does_not_start_its_day_again() {
    let h = matter();
    let id = seat(&h, "commercial", config_folder("room-com-tried").path());
    let mut m = Mcp::spawn(
        &h,
        &[("CLAUDE_CONFIG_DIR", &folder_of(&h, &id))],
        &["--now", "2026-12-17T08:00:00Z", "--caller", &id],
    );
    let (joined, _) = m.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let follow = format!("--follow={}", token_in(&joined));
    h.run(&[
        "room",
        "post",
        "Sixth quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    let at = |now: &str, reader: &str| {
        let mut args = vec!["--now", now];
        args.extend(watch_args(FLOORED, reader, &[&follow, "--once", "--peek"]));
        watch_out(&h, &args)
    };
    // Tried for another reader 23 hours on, and refused.
    let (ok, _, err) = at("2026-12-18T07:00:00Z", "bo");
    assert!(!ok && err.contains("not for that room and reader"), "{err}");
    // The refusal used none of it: a day and more after the join it has lapsed.
    let (ok, said, err) = at("2026-12-18T09:00:00Z", "ana");
    assert!(
        !ok && said.is_empty() && err.contains("unknown or has expired"),
        "{said} {err}"
    );
}

#[test]
fn two_callers_joining_one_floored_room_keep_separate_reader_files() {
    use super::listen::Listener;
    let h = matter();
    let (low_id, mut poster) = consumer(&h);
    let com_id = seat(&h, "commercial", config_folder("room-com-two").path());
    poster.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Opening the shadow."}),
    );
    let _low_ear = Listener::start_as(&h, "s-low", &low_id);
    let _com_ear = Listener::start_as(&h, "s-com", &com_id);
    let join = |session: &str, id: &str| {
        let mut m = Mcp::spawn(
            &h,
            &[
                ("CLAUDE_CODE_SESSION_ID", session),
                ("CLAUDE_CONFIG_DIR", &folder_of(&h, id)),
            ],
            &["--caller", id, "--as", "lane"],
        );
        m.text("room_join", json!({"room": FLOORED})).0
    };
    let low = join("s-low", &low_id);
    let com = join("s-com", &com_id);
    for said in [&low, &com] {
        assert!(
            said.contains("Each new post now wakes this session"),
            "{said}"
        );
        assert!(!said.contains("no longer hears it"), "{said}");
    }
    let marks = |key: &str| {
        h.home
            .path()
            .join("data/room-readers")
            .join(format!("{}.watch", reader_name(key, "lane")))
    };
    let shadow = shadow_key(&h, FLOORED);
    assert_eq!(fs::read_to_string(marks(FLOORED)).unwrap(), "session:s-com");
    assert_eq!(fs::read_to_string(marks(&shadow)).unwrap(), "session:s-low");
}

/// Every line the listener gives up to and including the first that holds `text`, once it comes
/// within `secs`; none if it does not.
fn listener_until(l: &super::listen::Listener, text: &str, secs: u64) -> Option<Vec<String>> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut heard = Vec::new();
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        let line = l.next(left)?;
        let found = line.contains(text);
        heard.push(line);
        if found {
            return Some(heard);
        }
    }
    None
}

fn revoke(h: &Home, id: &str) {
    let out = h
        .brain()
        .args(["callers", "revoke", &super::callers::digest(id)])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
}

/// A post of the person's in `room`, as they write it at a terminal.
fn person_posts(h: &Home, room: &str, text: &str) {
    h.run(&["room", "post", text, "--room", room, "--as", "riley-lane"]);
}

/// Holds `ana`'s turn to read `room`, then posts in it: a watch wakes, is let in, and waits to
/// read until the turn is dropped.
fn hold_a_read(h: &Home, room: &str) -> brain_platform::fs::Lock {
    let turn = brain_platform::fs::Lock::acquire(
        &h.home
            .path()
            .join("data/room-readers")
            .join(format!("{}.lock", reader_name(room, "ana"))),
    )
    .unwrap();
    person_posts(h, room, "Said while the read waits.");
    // Nothing says a watch has reached the lock: long enough for it to wake and ask who it is.
    std::thread::sleep(std::time::Duration::from_secs(3));
    turn
}

/// A read let in before a revoke reads posts made after it.
#[test]
fn a_read_under_way_at_a_revoke_prints_nothing_posted_after_it() {
    let h = matter();
    let (id, mut com) = commercial(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let token = format!("--follow={}", token_in(&joined));
    let mut watch = Watching::start(&h, &watch_args(FLOORED, "ana", &[&token]));
    let turn = hold_a_read(&h, FLOORED);
    revoke(&h, &id);
    person_posts(&h, FLOORED, "Said after the revoke.");
    drop(turn);
    assert!(watch.ended(20), "the watch went on");
    assert!(!watch.hears("after the revoke", 1));
    assert!(
        watch.said().contains("no longer connected"),
        "{}",
        watch.said()
    );
}

/// The same when the floor is made tighter while the read is under way.
#[test]
fn a_read_under_way_as_a_floor_tightens_prints_nothing_posted_after_it() {
    let h = matter();
    let (id, mut com) = commercial(&h);
    let watch = Watching::start(
        &h,
        &[
            "--caller", &id, "room", "watch", "--room", FLOORED, "--as", "ana",
        ],
    );
    let turn = hold_a_read(&h, FLOORED);
    floor_room_at(&h, FLOORED, "owner");
    person_posts(&h, FLOORED, "Said under the new floor.");
    drop(turn);
    com.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Said in the shadow."}),
    );
    let heard = watch
        .heard_until("Said in the shadow.", 20)
        .unwrap_or_else(|| panic!("the watch heard nothing: {}", watch.said()));
    assert!(
        heard.iter().all(|l| !l.contains("under the new floor")),
        "{heard:?}"
    );
}

/// A revoked caller of a watch named by flag reads on as no one: the room it was in may be open
/// to no one, and a post in it stamped above them is not theirs to read.
#[test]
fn a_read_under_way_at_a_revoke_prints_no_later_stamped_post() {
    let h = matter();
    let (_, mut com) = commercial(&h);
    com.text(
        "room_post",
        json!({"room": "open-matters", "as": "pat", "text": "Opened on the paid seat."}),
    );
    let id = seat(&h, "commercial", config_folder("room-com-2").path());
    let watch = Watching::start(
        &h,
        &[
            "--caller",
            &id,
            "room",
            "watch",
            "--room",
            "open-matters",
            "--as",
            "ana",
        ],
    );
    let turn = hold_a_read(&h, "open-matters");
    revoke(&h, &id);
    com.text(
        "room_post",
        json!({"room": "open-matters", "as": "pat", "text": "Paid for, after the revoke."}),
    );
    drop(turn);
    person_posts(&h, "open-matters", "Said for everyone.");
    let heard = watch
        .heard_until("Said for everyone.", 20)
        .unwrap_or_else(|| panic!("the watch heard nothing: {}", watch.said()));
    assert!(
        heard.iter().all(|l| !l.contains("after the revoke")),
        "{heard:?}"
    );
}

#[test]
fn a_running_watch_and_listen_stop_at_the_next_wake_after_revocation_or_a_tighter_floor() {
    use super::listen::Listener;
    let person_says = |h: &Home, text: &str| {
        h.run(&[
            "room",
            "post",
            text,
            "--room",
            FLOORED,
            "--as",
            "riley-lane",
        ]);
    };
    // A watch that carries a token: a revoke ends it, and it prints nothing more.
    let h = matter();
    let (id, mut com) = commercial(&h);
    let (joined, _) = com.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    let token = format!("--follow={}", token_in(&joined));
    let mut watch = Watching::start(&h, &watch_args(FLOORED, "ana", &[&token, "--peek"]));
    person_says(&h, "Said while connected.");
    assert!(watch.hears("Said while connected.", 20));
    revoke(&h, &id);
    person_says(&h, "Said after the revoke.");
    assert!(watch.ended(20), "the watch went on");
    assert!(!watch.hears("after the revoke", 1));
    assert!(
        watch.said().contains("no longer connected"),
        "{}",
        watch.said()
    );

    // A watch of a caller named by flag is the shadow's once its floor is tighter, and says so.
    let h = matter();
    let (com_id, mut com_mcp) = commercial(&h);
    let flagged = [
        "--caller", &com_id, "room", "watch", "--room", FLOORED, "--as", "ana",
    ];
    let watch = Watching::start(&h, &flagged);
    person_says(&h, "Said under the old floor.");
    assert!(watch.hears("Said under the old floor.", 20));
    floor_room_at(&h, FLOORED, "owner");
    person_says(&h, "Said under the new floor.");
    // The watch is reading, and in the caller's shadow now: what the caller itself puts there is
    // heard, and the real room's new line is not among what it comes after.
    com_mcp.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Said in the shadow."}),
    );
    let heard = watch
        .heard_until("Said in the shadow.", 20)
        .unwrap_or_else(|| panic!("the watch heard nothing: {}", watch.said()));
    assert!(
        heard.iter().all(|l| !l.contains("under the new floor")),
        "{heard:?}"
    );
    assert!(
        watch.said().contains("is not open to this reader any more"),
        "{}",
        watch.said()
    );

    // A listener of a followed room: a revoke and a tighter floor each end what it hears. It
    // follows an open room too, whose lines show it is still reading.
    for tighter in [false, true] {
        let h = matter();
        let (id, _) = commercial(&h);
        follows(&h, "s-com", Some(&id), &[(FLOORED, "ana"), (NEW, "ana")]);
        hold(&h, FLOORED, "ana", "s-com");
        hold(&h, NEW, "ana", "s-com");
        let heard = Listener::start_as(&h, "s-com", &id);
        person_says(&h, "Said while it could hear.");
        assert!(listener_until(&heard, "Said while it could hear.", 20).is_some());
        if tighter {
            floor_room_at(&h, FLOORED, "owner");
        } else {
            revoke(&h, &id);
        }
        person_says(&h, "Said once it could not.");
        for line in ["First open line.", "Second open line."] {
            h.run(&["room", "post", line, "--room", NEW, "--as", "riley-lane"]);
            let lines = listener_until(&heard, line, 20)
                .unwrap_or_else(|| panic!("tighter {tighter}: it stopped reading"));
            assert!(
                lines.iter().all(|l| !l.contains("Said once it could not.")),
                "tighter {tighter}: {lines:?}"
            );
        }
    }
}

#[test]
fn a_caller_brain_could_not_place_watches_as_no_one_through_its_token() {
    let h = matter();
    let mut nobody = Mcp::spawn(&h, &[], &[]);
    let (joined, _) = nobody.text("room_join", json!({"room": FLOORED, "as": "ana"}));
    assert!(!joined.contains(MATTER), "{joined}");
    let follow = format!("--follow={}", token_in(&joined));
    h.run(&[
        "room",
        "post",
        "Fifth quokkamatter line.",
        "--room",
        FLOORED,
        "--as",
        "riley-lane",
    ]);
    // The token names no caller, so the watch is the shadow's, which holds nothing of the room.
    let watch = Watching::start(&h, &watch_args(FLOORED, "ana", &[&follow, "--peek"]));
    // It is reading: a post in that shadow is heard, and nothing of the real room before it.
    nobody.text(
        "room_post",
        json!({"room": FLOORED, "as": "pat", "text": "Its own shadow line."}),
    );
    let heard = watch
        .heard_until("Its own shadow line.", 20)
        .unwrap_or_else(|| panic!("the watch heard nothing: {}", watch.said()));
    assert!(heard.iter().all(|l| !l.contains(MATTER)), "{heard:?}");
    // Leaving as the same unplaced caller takes the token with it.
    let (left, _) = nobody.text("room_leave", json!({"room": FLOORED, "as": "ana"}));
    assert_eq!(left, format!("Left {FLOORED}."));
}
