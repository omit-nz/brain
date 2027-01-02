//! Rooms: `brain room post`, `new` and `list` over `rooms/<name>/` in the vault, with the seen
//! set in brain's data folder.

use std::fs;
use std::io::Read;
use std::path::Path;

use super::Home;

const T: &str = "2026-11-26T08:00:00Z";

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// `brain --now <at> room <args>`, which must succeed; its stdout.
fn room(h: &Home, at: &str, args: &[&str]) -> String {
    let mut all = vec!["--now", at, "room"];
    all.extend_from_slice(args);
    h.run(&all)
}

/// `brain room <args>` expected to fail; its stderr.
fn refused(h: &Home, args: &[&str]) -> String {
    let mut all = vec!["--now", T, "room"];
    all.extend_from_slice(args);
    let out = h.brain().args(&all).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "brain {all:?} should fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn read(h: &Home, rel: &str) -> String {
    fs::read_to_string(h.vault.path().join(rel)).unwrap()
}

/// Every file under `dir`, as paths relative to it.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if dir.is_dir() {
        for e in walk(dir) {
            out.push(
                e.strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn a_post_lands_in_its_room_named_by_time_and_title() {
    let h = home();
    let out = room(
        &h,
        T,
        &[
            "post",
            "Ship it",
            "--title",
            "Release go",
            "--as",
            "manager",
        ],
    );
    assert_eq!(
        h.post_path(&out),
        "rooms/squads/20261126T080000Z-release-go.md"
    );
    assert!(
        h.vault
            .path()
            .join("rooms/squads/20261126T080000Z-release-go.md")
            .is_file()
    );
}

#[test]
fn a_post_has_the_frontmatter_of_a_message() {
    let h = home();
    let rel = h.post_path(&room(
        &h,
        T,
        &[
            "post",
            "Ship it",
            "--title",
            "Release go",
            "--as",
            "manager",
        ],
    ));
    let text = read(&h, &rel);
    let (fm, body) = text
        .strip_prefix("---\n")
        .and_then(|t| t.split_once("---\n"))
        .unwrap();
    let lines: Vec<&str> = fm.lines().collect();
    let id = lines[0].strip_prefix("id: ").unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 7);
    assert_eq!(
        &lines[1..],
        [
            "room: squads",
            "author: manager",
            "posted: 2026-11-26T08:00:00Z",
            "title: Release go",
            "visibility: private",
            "written_by: agent",
        ]
    );
    assert_eq!(body, "Ship it\n");

    // No title: the text's first line; no --as: the config's me.
    let rel = h.post_path(&room(
        &h,
        T,
        &["post", "\n  First line here  \nsecond line"],
    ));
    assert_eq!(rel, "rooms/squads/20261126T080000Z-first-line-here.md");
    let text = read(&h, &rel);
    assert!(text.contains("\nauthor: riley\n"), "{text}");
    assert!(text.contains("\ntitle: First line here\n"), "{text}");
    assert!(
        !text.contains("owner:") && !text.contains("review:"),
        "{text}"
    );
}

#[test]
fn a_long_first_line_is_cut_at_80_characters_for_the_title() {
    let h = home();
    let long = "é".repeat(100);
    let rel = h.post_path(&room(&h, T, &["post", &long]));
    let text = read(&h, &rel);
    assert!(
        text.contains(&format!("\ntitle: {}\n", "é".repeat(80))),
        "{text}"
    );
}

#[test]
fn two_posts_in_one_second_with_one_title_keep_both() {
    let h = home();
    let a = h.post_path(&room(&h, T, &["post", "first", "--title", "Release go"]));
    let b = h.post_path(&room(&h, T, &["post", "second", "--title", "Release go"]));
    assert_eq!(a, "rooms/squads/20261126T080000Z-release-go.md");
    assert_eq!(b, "rooms/squads/20261126T080000Z-release-go-1.md");
    assert!(read(&h, &a).ends_with("first\n"));
    assert!(read(&h, &b).ends_with("second\n"));
}

#[test]
fn a_room_name_outside_the_pattern_is_refused_and_nothing_is_written() {
    let h = home();
    let before = files(h.vault.path());
    let long = "a".repeat(41);
    for name in [
        "../x",
        "Squads",
        "a/b",
        "",
        "-a",
        "a_b",
        "a.b",
        long.as_str(),
    ] {
        let err = refused(&h, &["post", "hi", &format!("--room={name}")]);
        assert!(err.contains("room name"), "{name}: {err}");
    }
    assert_eq!(files(h.vault.path()), before);
    assert!(!h.vault.path().join("rooms").exists());
    // 40 characters, digits and inner dashes are a name.
    let ok = format!("a1-{}", "b".repeat(37));
    room(&h, T, &["post", "hi", "--room", &ok]);
    assert!(h.vault.path().join("rooms").join(&ok).is_dir());
}

#[test]
fn a_title_with_path_characters_stays_in_the_room() {
    let h = home();
    for title in ["../../../etc/passwd", "a/b\\c", ".."] {
        let rel = h.post_path(&room(&h, T, &["post", "x", "--title", title]));
        let name = rel.strip_prefix("rooms/squads/").unwrap();
        assert!(!name.contains('/') && !name.contains('\\'), "{rel}");
        assert!(h.vault.path().join(&rel).is_file());
    }
    let err = refused(&h, &["post", "x", "--title", "two\nlines"]);
    assert!(err.contains("line break"), "{err}");
}

#[test]
fn an_author_name_that_is_empty_long_or_two_lines_is_refused() {
    let h = home();
    let long = "n".repeat(61);
    for name in ["", long.as_str(), "a\nb", "a\rb"] {
        let err = refused(&h, &["post", "x", &format!("--as={name}")]);
        assert!(err.contains("name"), "{name:?}: {err}");
        let err = refused(&h, &["new", &format!("--as={name}")]);
        assert!(err.contains("name"), "{name:?}: {err}");
    }
    room(&h, T, &["post", "x", "--as", &"n".repeat(60)]);
}

#[test]
fn an_empty_post_is_refused() {
    let h = home();
    let err = refused(&h, &["post", "  \n "]);
    assert!(err.contains("empty"), "{err}");
}

#[cfg(unix)]
#[test]
fn a_room_folder_that_is_a_link_is_refused() {
    let h = home();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(h.vault.path().join("rooms")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.vault.path().join("rooms/squads")).unwrap();
    let err = refused(&h, &["post", "x"]);
    assert!(err.contains("link"), "{err}");
    let err = refused(&h, &["new"]);
    assert!(err.contains("link"), "{err}");
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);

    let h = home();
    std::os::unix::fs::symlink(elsewhere.path(), h.vault.path().join("rooms")).unwrap();
    let err = refused(&h, &["post", "x"]);
    assert!(err.contains("link"), "{err}");
    let err = refused(&h, &["list"]);
    assert!(err.contains("link"), "{err}");
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    put_post_at(elsewhere.path(), "squads/20261126T080000Z-x.md", "x");
    let err = refused(&h, &["new"]);
    assert!(err.contains("link"), "{err}");
}

/// The post titles `brain room new` printed, in order.
fn titles(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| !l.starts_with("    ") && l.contains("  ") && !l.contains("(cannot be read: "))
        .map(|l| l.rsplit("  ").next().unwrap().to_string())
        .collect()
}

#[test]
fn read_shows_the_last_posts_newest_last_and_marks_none_seen() {
    let h = home();
    for (i, t) in ["A", "B", "C"].iter().enumerate() {
        room(
            &h,
            &format!("2026-11-26T08:00:0{i}Z"),
            &[
                "post",
                &format!("{t} body"),
                "--title",
                t,
                "--as",
                "manager",
            ],
        );
    }
    let out = room(&h, T, &["read", "--last", "2"]);
    assert_eq!(titles(&out), ["B", "C"], "{out}");
    assert!(
        out.contains("2026-11-26T08:00:01Z  manager [unstamped]  [id ")
            && out.contains("]  B\n    B body\n"),
        "{out}"
    );
    assert!(out.contains("1 older not shown"), "{out}");
    let all = room(&h, T, &["read"]);
    assert_eq!(titles(&all), ["A", "B", "C"], "{all}");
    // Reading is not being shown: `new` still has all three for a reader.
    let new = room(&h, T, &["new", "--as", "manager"]);
    assert_eq!(titles(&new), ["A", "B", "C"], "{new}");
    assert_eq!(
        room(&h, T, &["read", "--room", "ops"]).trim(),
        "nothing in ops"
    );
    let err = refused(&h, &["read", "--last", "0"]);
    assert!(err.contains("1 to 50"), "{err}");
}

#[test]
fn new_shows_each_post_once_per_reader() {
    let h = home();
    room(
        &h,
        T,
        &["post", "a body", "--title", "A", "--as", "manager"],
    );
    room(
        &h,
        "2026-11-26T08:00:01Z",
        &["post", "b body", "--title", "B"],
    );
    let out = room(&h, T, &["new", "--as", "manager"]);
    assert_eq!(titles(&out), ["A", "B"], "{out}");
    assert!(
        out.contains("2026-11-26T08:00:00Z  manager [unstamped]  [id ")
            && out.contains("]  A\n    a body\n"),
        "{out}"
    );
    assert!(
        out.contains("2026-11-26T08:00:01Z  riley [unstamped]  [id ") && out.contains("]  B\n"),
        "{out}"
    );
    assert_eq!(
        room(&h, T, &["new", "--as", "manager"]).trim(),
        "nothing new in squads"
    );
    room(&h, "2026-11-26T08:00:02Z", &["post", "c", "--title", "C"]);
    assert_eq!(titles(&room(&h, T, &["new", "--as", "manager"])), ["C"]);
    assert_eq!(
        titles(&room(&h, T, &["new", "--as", "coo"])),
        ["A", "B", "C"]
    );
    // Without --as the reader is the config's me, a reader of its own.
    assert_eq!(titles(&room(&h, T, &["new"])), ["A", "B", "C"]);
    // Another room is read apart.
    assert_eq!(
        room(&h, T, &["new", "--room", "ops", "--as", "manager"]).trim(),
        "nothing new in ops"
    );
}

/// The closed pipe is made in a process that runs nothing else: under `cargo test` a child another
/// test starts can keep its read end open (macOS marks a new pipe close-on-exec only after making
/// it), and the post then prints.
#[test]
fn new_leaves_a_post_unseen_when_it_could_not_be_printed() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["room::unprinted_post_child", "--exact", "--ignored"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("1 passed"), "the child ran no test: {said}");
}

/// Run by `new_leaves_a_post_unseen_when_it_could_not_be_printed`.
#[test]
#[ignore = "run by new_leaves_a_post_unseen_when_it_could_not_be_printed"]
fn unprinted_post_child() {
    let h = home();
    room(&h, T, &["post", "a", "--title", "A"]);
    let (reader, closed) = std::io::pipe().unwrap();
    drop(reader);
    let out = h
        .command()
        .args(["--now", T, "room", "new", "--as", "manager"])
        .stdout(closed)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(titles(&room(&h, T, &["new", "--as", "manager"])), ["A"]);
}

#[test]
fn a_new_nobody_drains_holds_up_no_watch_and_no_new_for_ever() {
    let h = home();
    // More than a pipe holds, so the first `new` blocks in its write.
    // Written as files: a Windows command line holds no argument this long.
    for (i, title) in ["A", "B", "C"].iter().enumerate() {
        let name = format!("20261126T08000{i}Z-p.md");
        put_post(&h, &name, title);
        let at = h.vault.path().join("rooms/squads").join(name);
        let text = fs::read_to_string(&at).unwrap() + &"x".repeat(100_000);
        fs::write(at, text).unwrap();
    }
    let (mut reader, writer) = std::io::pipe().unwrap();
    let mut stuck = h
        .command()
        .args(["--now", T, "room", "new", "--as", "manager"])
        .stdout(writer)
        .spawn()
        .unwrap();
    reader.read_exact(&mut [0]).unwrap();
    let bounded = |args: &[&str]| {
        h.brain()
            .args(["--now", T, "room"])
            .args(args)
            .args(["--as", "manager"])
            .timeout(std::time::Duration::from_secs(20))
            .output()
            .unwrap()
    };
    // A second `new` gives up rather than show a post twice or wait for ever.
    let second = bounded(&["new"]);
    // A watch takes no part in that wait.
    let watch = bounded(&["watch", "--once"]);
    stuck.kill().unwrap();
    stuck.wait().unwrap();
    assert_eq!(second.status.code(), Some(1), "{:?}", second.status);
    let err = String::from_utf8_lossy(&second.stderr);
    assert!(err.contains("still printing"), "{err}");
    assert!(second.stdout.is_empty());
    assert!(watch.status.success(), "{:?}", watch.status);
    assert!(!watch.stdout.is_empty());
}

#[test]
fn a_post_written_late_in_a_seen_second_is_still_new() {
    let h = home();
    room(&h, T, &["post", "z", "--title", "zeta"]);
    assert_eq!(titles(&room(&h, T, &["new", "--as", "manager"])), ["zeta"]);
    room(&h, T, &["post", "a", "--title", "alpha"]);
    assert_eq!(titles(&room(&h, T, &["new", "--as", "manager"])), ["alpha"]);
}

/// A post file put straight into the room, as another writer would leave it.
fn put_post(h: &Home, name: &str, title: &str) {
    put_post_at(
        &h.vault.path().join("rooms"),
        &format!("squads/{name}"),
        title,
    );
}

fn put_post_at(rooms: &Path, rel: &str, title: &str) {
    let p = rooms.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(
        p,
        format!(
            "---\nid: 0190b7c2-0000-7000-8000-000000000000\nroom: squads\nauthor: lane\nposted: 2026-11-26T08:00:00Z\ntitle: {title}\nvisibility: private\n---\nbody of {title}\n"
        ),
    )
    .unwrap();
}

#[test]
fn fifty_one_new_posts_come_in_two_pages() {
    let h = home();
    for i in 0..51 {
        put_post(
            &h,
            &format!("20261126T0800{i:02}Z-p.md"),
            &format!("p{i:02}"),
        );
    }
    let out = room(&h, T, &["new"]);
    let want: Vec<String> = (0..50).map(|i| format!("p{i:02}")).collect();
    assert_eq!(titles(&out), want);
    assert!(
        out.trim_end()
            .ends_with("1 more not shown; run brain room new again"),
        "{out}"
    );
    let out = room(&h, T, &["new"]);
    assert_eq!(titles(&out), ["p50"]);
    assert!(!out.contains("more not shown"), "{out}");
}

#[test]
fn only_finished_posts_are_read() {
    let h = home();
    put_post(&h, "20261126T080000Z-real.md", "real");
    put_post(&h, ".brain-x1y2z3", "temp");
    put_post(&h, ".20261126T080001Z-hidden.md", "hidden");
    h.put("rooms/squads/notes.txt", "not a post\n");
    put_post(
        &h,
        "20261126T080002Z-folder.md/20261126T080002Z-deep.md",
        "deep",
    );
    assert_eq!(titles(&room(&h, T, &["new"])), ["real"]);
    assert!(room(&h, T, &["list"]).contains("squads  1 post  "));
}

#[test]
fn an_unreadable_post_is_shown_by_name_and_the_rest_still_read() {
    let h = home();
    put_post(&h, "20261126T080000Z-a.md", "a");
    let bad = h.vault.path().join("rooms/squads/20261126T080001Z-bad.md");
    fs::write(&bad, b"---\ntitle: \xff\xfe\n---\n").unwrap();
    put_post(&h, "20261126T080002Z-c.md", "c");
    let out = room(&h, T, &["new"]);
    assert_eq!(titles(&out), ["a", "c"], "{out}");
    assert!(
        out.contains(
            "20261126T080001Z-bad.md  (cannot be read: not utf-8: the file is not UTF-8 text)"
        ),
        "{out}"
    );
    assert_eq!(room(&h, T, &["new"]).trim(), "nothing new in squads");
}

#[cfg(unix)]
#[test]
fn posts_stay_new_when_the_seen_set_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    room(&h, T, &["post", "x", "--title", "kept"]);
    // The folder reads (no set yet) but takes no new file.
    let seen = h.home.path().join("data/rooms");
    fs::create_dir_all(&seen).unwrap();
    fs::set_permissions(&seen, fs::Permissions::from_mode(0o500)).unwrap();
    let err = refused(&h, &["new"]);
    assert!(err.contains("saving what this reader has seen"), "{err}");
    fs::set_permissions(&seen, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(titles(&room(&h, T, &["new"])), ["kept"]);
}

#[test]
fn list_shows_each_room_with_its_count_and_newest() {
    let h = home();
    assert_eq!(room(&h, T, &["list"]).trim(), "no rooms yet");
    room(&h, T, &["post", "a"]);
    room(&h, "2026-11-26T08:00:01Z", &["post", "b"]);
    room(&h, "2026-11-27T09:30:00Z", &["post", "c", "--room", "ops"]);
    fs::create_dir_all(h.vault.path().join("rooms/empty")).unwrap();
    fs::create_dir_all(h.vault.path().join("rooms/Not-A-Room")).unwrap();
    assert_eq!(
        room(&h, T, &["list"]).lines().collect::<Vec<_>>(),
        [
            "empty  0 posts",
            "ops  1 post  newest 2026-11-27T09:30:00Z",
            "squads  2 posts  newest 2026-11-26T08:00:01Z",
        ]
    );
}

#[test]
fn a_post_is_found_by_search_but_never_shared() {
    let h = home();
    let rel = h.post_path(&room(
        &h,
        T,
        &["post", "the zanzibar deploy is green", "--title", "Deploy"],
    ));
    h.run(&["index"]);
    h.share_all();
    let unasked = h.json(&["search", "--json", "zanzibar"]);
    assert_eq!(unasked["hits"].as_array().unwrap().len(), 0, "{unasked}");
    let mine = h.json(&["search", "--json", "--rooms", "zanzibar"]);
    let paths: Vec<&str> = mine["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [rel]);
    let shared = h.json(&["search", "--json", "--rooms", "--shared-only", "zanzibar"]);
    assert_eq!(shared["hits"].as_array().unwrap().len(), 0, "{shared}");
}

#[test]
fn a_title_that_needs_quotes_reads_back_as_written() {
    let h = home();
    let title = r#"say "hi": now \ then"#;
    room(&h, T, &["post", "x", "--title", title]);
    assert_eq!(titles(&room(&h, T, &["new"])), [title]);
}

#[test]
fn posts_in_one_second_with_one_title_come_back_in_posting_order() {
    let h = home();
    for text in ["first written", "second written", "third written"] {
        room(&h, T, &["post", text, "--title", "Status"]);
    }
    let out = room(&h, T, &["new"]);
    let bodies: Vec<&str> = out.lines().filter_map(|l| l.strip_prefix("    ")).collect();
    assert_eq!(bodies, ["first written", "second written", "third written"]);
}

#[test]
fn a_title_with_control_characters_or_over_200_characters_is_refused() {
    let h = home();
    for title in ["a\u{1b}[31mb", "a\u{7}b", "a\tb"] {
        let err = refused(&h, &["post", "x", "--title", title]);
        assert!(err.contains("title"), "{title:?}: {err}");
    }
    let err = refused(&h, &["post", "x", "--title", &"t".repeat(201)]);
    assert!(err.contains("title"), "{err}");
    room(&h, T, &["post", "x", "--title", &"t".repeat(200)]);
    // A title taken from the text drops control characters.
    let rel = h.post_path(&room(&h, T, &["post", "be\u{7}ll \u{1b}[31mred"]));
    assert!(
        read(&h, &rel).contains("\ntitle: bell [31mred\n"),
        "{}",
        read(&h, &rel)
    );
}

#[test]
fn a_post_without_frontmatter_is_shown_as_its_text() {
    let h = home();
    h.put(
        "rooms/squads/20261126T080000Z-plain.md",
        "just text\nmore\n",
    );
    let out = room(&h, T, &["new"]);
    assert!(
        out.starts_with("2026-11-26T08:00:00Z   [unstamped]  just text\n    just text\n    more"),
        "{out}"
    );
}

#[test]
fn a_seen_set_that_is_not_text_is_read_as_far_as_it_goes() {
    let h = home();
    room(&h, T, &["post", "x", "--title", "kept"]);
    room(&h, T, &["new"]);
    let dir = h.home.path().join("data/rooms");
    let seen: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_none())
        .collect();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let mut bytes = fs::read(&seen[0]).unwrap();
    bytes.extend_from_slice(b"\xff\xfe\n");
    fs::write(&seen[0], bytes).unwrap();
    assert_eq!(room(&h, T, &["new"]).trim(), "nothing new in squads");
}

#[cfg(unix)]
#[test]
fn one_unreadable_room_is_named_and_the_rest_listed() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    room(&h, T, &["post", "a"]);
    room(&h, T, &["post", "b", "--room", "ops"]);
    let ops = h.vault.path().join("rooms/ops");
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o000)).unwrap();
    let out = h.brain().args(["room", "list"]).output().unwrap();
    fs::set_permissions(&ops, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("ops  unreadable: "), "{out}");
    assert_eq!(lines[1], "squads  1 post  newest 2026-11-26T08:00:00Z");
}

/// The seen set file for the one reader the test used.
fn seen_names(h: &Home) -> Vec<String> {
    let dir = h.home.path().join("data/rooms");
    let files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_none())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    fs::read_to_string(&files[0])
        .unwrap()
        .lines()
        .map(String::from)
        .collect()
}

#[test]
fn the_seen_set_forgets_posts_no_longer_in_the_room() {
    let h = home();
    let a = h.post_path(&room(&h, T, &["post", "a", "--title", "a"]));
    room(&h, T, &["post", "b", "--title", "b"]);
    room(&h, T, &["new"]);
    fs::remove_file(h.vault.path().join(a)).unwrap();
    room(&h, "2026-11-26T08:00:01Z", &["post", "c", "--title", "c"]);
    assert_eq!(titles(&room(&h, T, &["new"])), ["c"]);
    assert_eq!(
        seen_names(&h),
        ["20261126T080000Z-b.md", "20261126T080001Z-c.md"]
    );
}

#[test]
fn two_readers_of_one_name_at_once_see_each_post_once() {
    for round in 0..4 {
        let h = home();
        for i in 0..60 {
            put_post(
                &h,
                &format!("20261126T08{:02}{:02}Z-p.md", i / 60, i % 60),
                &format!("p{i:02}"),
            );
        }
        let outs: Vec<String> = std::thread::scope(|s| {
            let a = s.spawn(|| room(&h, T, &["new", "--as", "manager"]));
            let b = s.spawn(|| room(&h, T, &["new", "--as", "manager"]));
            [a.join().unwrap(), b.join().unwrap()].into()
        });
        let mut all: Vec<String> = outs.iter().flat_map(|o| titles(o)).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n, "round {round}: a post was shown twice");
        assert_eq!(n, 60, "round {round}: {outs:?}");
    }
}

const ASK: &str = "For ana, from bo: next job, the spring catalogue laid out for print.";
const ASKED: &str = "2026-12-06T05:14:59Z";

/// `reader` says it is up in `room` and reads it, at `at`.
fn reads(h: &Home, room_name: &str, reader: &str, at: &str) {
    room(h, at, &["post", "--room", room_name, "--as", reader, "up"]);
    room(h, at, &["new", "--room", room_name, "--as", reader]);
}

/// The posts in a room, by file name.
fn in_room(h: &Home, room_name: &str) -> Vec<String> {
    files(&h.vault.path().join("rooms").join(room_name))
}

fn ask(h: &Home, at: &str) -> String {
    room(
        h,
        at,
        &["post", "--room", "lane-bo", "--as", "bo [c4e2a9]", ASK],
    )
}

#[test]
fn an_ask_in_a_room_its_addressee_left_days_ago_is_copied() {
    let h = home();
    reads(&h, "lane-bo", "ana", "2026-12-03T04:44:29Z");
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = ask(&h, ASKED);
    assert!(out.contains("copied to lane-ana"), "{out}");
}

#[test]
fn an_ask_in_a_room_read_two_hours_before_the_last_read_is_not_copied() {
    let h = home();
    reads(&h, "lane-bo", "ana", "2026-12-06T02:44:29Z");
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = ask(&h, ASKED);
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn an_ask_is_copied_to_the_room_its_addressee_reads() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = ask(&h, ASKED);
    assert!(out.contains("copied to lane-ana"), "{out}");
    let new = room(&h, ASKED, &["new", "--room", "lane-ana", "--as", "ana"]);
    assert!(new.contains("next job, the spring catalogue"), "{new}");
    let copy = &in_room(&h, "lane-ana")[1];
    let text = read(&h, &format!("rooms/lane-ana/{copy}"));
    let original = read(&h, &format!("rooms/lane-bo/{}", in_room(&h, "lane-bo")[0]));
    let id = original
        .lines()
        .find_map(|l| l.strip_prefix("id: "))
        .unwrap();
    assert!(text.contains(&format!("copy_of: {id}")), "{text}");
    assert!(text.contains("posted_in: lane-bo"), "{text}");
    assert!(text.contains("written_by: agent"), "{text}");
    assert!(text.contains("author: bo [c4e2a9]"), "{text}");
}

#[test]
fn a_reader_last_read_1h59_ago_gets_a_copy() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T03:16:00Z");
    assert!(ask(&h, ASKED).contains("copied to lane-ana"));
}

#[test]
fn an_ask_for_the_person_is_never_copied_or_refused() {
    let h = home();
    // The terminal reads as the person's own name, riley, three hours before.
    room(
        &h,
        "2026-12-06T02:14:59Z",
        &["post", "--room", "lane-riley", "--as", "x", "up"],
    );
    room(&h, "2026-12-06T02:14:59Z", &["new", "--room", "lane-riley"]);
    let out = room(
        &h,
        ASKED,
        &[
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "For riley: the export is in.",
        ],
    );
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "lane-riley").len(), 1);
}

#[test]
fn a_gone_reader_is_said_to_read_each_room_it_last_read_once() {
    let h = home();
    reads(&h, "lane-old", "ana", "2026-12-03T03:13:58Z");
    reads(&h, "lane-ana", "ana [a1b2c3]", "2026-12-06T03:12:58Z");
    reads(&h, "lane-ana", "ana [d4e5f6]", "2026-12-06T03:13:58Z");
    let out = h
        .brain()
        .args([
            "--now", ASKED, "room", "post", "--room", "lane-bo", "--as", "bo", ASK,
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("ana has read nothing since 2026-12-06T03:13:58Z (it reads lane-ana)"),
        "{err}"
    );
}

#[test]
fn a_reader_last_read_exactly_two_hours_ago_is_not_gone() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T03:14:59Z");
    assert!(ask(&h, ASKED).lines().any(|l| l == "copied to lane-ana"));
}

#[test]
fn a_bad_room_name_is_refused_as_one_before_any_addressee() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T03:13:58Z");
    let out = h
        .brain()
        .args([
            "--now", ASKED, "room", "post", "--room", "Lane Bo", "--as", "bo", ASK,
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is not a room name"), "{err}");
}

#[test]
fn a_reader_last_read_2h01_ago_is_gone() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T03:13:58Z");
    let out = h
        .brain()
        .args([
            "--now", ASKED, "room", "post", "--room", "lane-bo", "--as", "bo", ASK,
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("ana has read nothing since 2026-12-06T03:13:58Z (it reads lane-ana)"),
        "{err}"
    );
    assert!(in_room(&h, "lane-bo").is_empty());
}

#[test]
fn a_reader_of_the_room_gets_no_copy() {
    let h = home();
    reads(&h, "inbox", "ana", "2026-12-06T04:52:36Z");
    reads(&h, "lane-ana", "ana", "2026-12-06T05:02:36Z");
    let out = room(
        &h,
        ASKED,
        &["post", "--room", "inbox", "--as", "bo", "For the ana. x"],
    );
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn a_name_nobody_reads_is_no_address() {
    let h = home();
    let out = room(
        &h,
        ASKED,
        &["post", "--room", "inbox", "--as", "bo", "For every lane, x"],
    );
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "inbox").len(), 1);
}

#[test]
fn an_unknown_reader_is_copied_not_refused() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T00:52:36Z");
    // What a reader on a brain that kept no stamp leaves: its lock alone.
    for e in fs::read_dir(h.home.path().join("data/room-readers")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "read") {
            fs::remove_file(p).unwrap();
        }
    }
    assert!(ask(&h, ASKED).contains("copied to lane-ana"));
}

#[test]
fn no_copy_into_a_removed_room() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:52:36Z");
    fs::remove_dir_all(h.vault.path().join("rooms/lane-ana")).unwrap();
    let out = ask(&h, ASKED);
    assert!(out.contains("not copied to lane-ana"), "{out}");
    assert_eq!(in_room(&h, "lane-bo").len(), 1);
    assert!(!h.vault.path().join("rooms/lane-ana").exists());
}

#[test]
fn a_reader_silent_five_hours_whose_watch_has_just_read_is_not_refused() {
    let h = home();
    let back = (brain_platform::clock::Clock::now(&brain_platform::clock::SystemClock)
        - jiff::SignedDuration::from_hours(5))
    .to_string();
    reads(&h, "lane-other", "ana", &back);
    // A lane's first post makes its room's folder, which a watch never does.
    room(
        &h,
        &back,
        &["post", "--room", "lane-ana", "--as", "ana", "up"],
    );
    let mut watch = h
        .command()
        .args(["room", "watch", "--room", "lane-ana", "--as", "ana"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(watch.stderr.take().unwrap()),
        &mut said,
    )
    .unwrap();
    assert!(said.starts_with("watching"), "{said}");
    let out = h.run(&["room", "post", "--room", "lane-bo", "--as", "bo", ASK]);
    let _ = watch.kill();
    let _ = watch.wait();
    assert!(out.lines().any(|l| l == "copied to lane-ana"), "{out}");
}

#[test]
fn removing_the_original_leaves_the_copy() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:52:36Z");
    ask(&h, ASKED);
    fs::remove_dir_all(h.vault.path().join("rooms/lane-bo")).unwrap();
    let new = room(&h, ASKED, &["new", "--room", "lane-ana", "--as", "ana"]);
    assert!(new.contains("next job, the spring catalogue"), "{new}");
}

#[test]
fn a_copy_never_shows_beside_its_original_in_search() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:52:36Z");
    ask(&h, ASKED);
    assert_eq!(in_room(&h, "lane-ana").len(), 2, "the copy is made");
    h.run(&["index"]);
    let unasked = h.json(&["search", "--json", "spring catalogue print"]);
    assert_eq!(unasked["hits"].as_array().unwrap().len(), 0, "{unasked}");
    let found = h.json(&["search", "--json", "--rooms", "spring catalogue print"]);
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(paths[0].starts_with("rooms/lane-bo/"), "{paths:?}");
}

/// A post's time is a moment; the day it was said is the person's own.
#[test]
fn a_post_is_said_on_the_local_day() {
    for (tz, day) in [("Pacific/Auckland", "2026-11-20"), ("UTC", "2026-11-19")] {
        let h = home();
        h.put(
            "rooms/r/20261119T200000Z-bond.md",
            "---\nroom: r\nauthor: a\nposted: 2026-11-19T20:00:00Z\ntitle: bond\n---\nhall rental bond fee\n",
        );
        let indexed = h.command().env("TZ", tz).arg("index").output().unwrap();
        assert!(indexed.status.success(), "{indexed:?}");
        let found = h.json(&["search", "--json", "--rooms", "hall rental bond"]);
        assert_eq!(found["hits"][0]["said"], day, "{tz}");
    }
}

#[test]
fn a_post_with_a_kind_keeps_it_in_its_frontmatter_and_read_shows_it() {
    let h = home();
    let rel = h.post_path(&room(&h, T, &["post", "all quiet", "--kind", "status"]));
    assert!(
        read(&h, &rel).contains("\npost_kind: status\n"),
        "{}",
        read(&h, &rel)
    );
    // `kind` is a note's own key; a post's lives under another so no note reads it.
    assert!(!read(&h, &rel).contains("\nkind:"));
    let plain = h.post_path(&room(&h, T, &["post", "no kind given"]));
    assert!(
        !read(&h, &plain).contains("post_kind:"),
        "{}",
        read(&h, &plain)
    );
    let shown = room(&h, T, &["read"]);
    assert!(shown.contains("  [status]  all quiet"), "{shown}");
    assert!(
        shown.contains("  no kind given") && !shown.contains("[status]  no kind given"),
        "{shown}"
    );
}

#[test]
fn an_unknown_kind_is_refused_at_post_and_read_as_an_ask() {
    let h = home();
    let out = h
        .brain()
        .args(["room", "post", "x", "--kind", "urgent"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let dir = h.vault.path().join("rooms/squads");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("20261126T080000Z-odd.md"),
        "---\nid: a\nroom: squads\nauthor: w\nposted: 2026-11-26T08:00:00Z\ntitle: Odd\npost_kind: urgent\n---\nbody\n",
    )
    .unwrap();
    let shown = room(&h, T, &["read"]);
    assert!(
        shown.contains("  w [unstamped]  ") && shown.contains("  Odd"),
        "{shown}"
    );
}

#[test]
fn the_copy_of_an_ask_carries_its_kind() {
    let h = home();
    reads(&h, "lane-bo", "ana", "2026-12-03T04:44:29Z");
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = room(
        &h,
        ASKED,
        &[
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo [c4e2a9]",
            ASK,
            "--kind",
            "red",
        ],
    );
    assert!(out.contains("copied to lane-ana"), "{out}");
    let copy = in_room(&h, "lane-ana")
        .into_iter()
        .map(|f| read(&h, &format!("rooms/lane-ana/{f}")))
        .find(|t| t.contains("\ncopy_of: "))
        .expect("no copy");
    assert!(copy.contains("\npost_kind: red\n"), "{copy}");
}

const OPENED: &str = "2026-12-15T06:21:00Z";
const ANSWERED: &str = "2026-12-15T06:26:00Z";
const TIMED_ASK: &str = "19:21 For bo, from ana: the heads moved";

/// `asker` posts a time-prefixed ask for bo in lane-bo, having a room of its own.
fn asks_bo(h: &Home, asker: &str, at: &str) {
    asks_bo_having_read_at(h, asker, "2026-12-15T06:00:00Z", at);
}

/// The same, the asker's own room last read at `read_at`.
fn asks_bo_having_read_at(h: &Home, asker: &str, read_at: &str, at: &str) {
    reads(h, &format!("lane-{asker}"), asker, read_at);
    room(
        h,
        at,
        &["post", "--room", "lane-bo", "--as", asker, TIMED_ASK],
    );
}

/// `brain room post` at `at` expected to fail; its stderr.
fn refused_at(h: &Home, at: &str, room_name: &str, author: &str, text: &str) -> String {
    let out = h
        .brain()
        .args([
            "--now", at, "room", "post", "--room", room_name, "--as", author, text,
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn bo_posts(h: &Home, at: &str, text: &str) -> String {
    room(h, at, &["post", "--room", "lane-bo", "--as", "bo", text])
}

#[test]
fn a_verdict_in_the_answerers_room_reaches_the_asker_whose_ask_has_a_time_in_front() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    let out = bo_posts(&h, ANSWERED, "HAPPY PR 42");
    assert!(out.contains("copied to lane-ana"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 2);
}

#[test]
fn the_copy_lands_though_the_asker_read_the_answerers_room_after_asking() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    room(
        &h,
        "2026-12-15T06:22:00Z",
        &["new", "--room", "lane-bo", "--as", "ana"],
    );
    let out = bo_posts(&h, ANSWERED, "HAPPY PR 42");
    assert!(out.contains("copied to lane-ana"), "{out}");
}

#[test]
fn each_open_asker_gets_the_verdict_in_its_own_room() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    asks_bo(&h, "cy", "2026-12-15T06:22:00Z");
    bo_posts(&h, ANSWERED, "HAPPY PR 42");
    assert_eq!(in_room(&h, "lane-ana").len(), 2);
    assert_eq!(in_room(&h, "lane-cy").len(), 2);
}

#[test]
fn a_claim_line_and_the_verdict_after_it_are_both_copied() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    bo_posts(&h, "2026-12-15T06:23:00Z", "claiming the read");
    bo_posts(&h, ANSWERED, "HAPPY PR 42");
    assert_eq!(in_room(&h, "lane-ana").len(), 3);
}

#[test]
fn an_addressed_verdict_reaches_an_open_asker_who_read_the_room_since() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    room(
        &h,
        "2026-12-15T06:22:00Z",
        &["new", "--room", "lane-bo", "--as", "ana"],
    );
    let out = bo_posts(&h, ANSWERED, "For ana, from bo: HAPPY");
    assert!(out.contains("copied to lane-ana"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 2);
}

#[test]
fn an_ask_older_than_two_hours_is_not_open() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    let out = bo_posts(&h, "2026-12-15T08:21:01Z", "HAPPY PR 42");
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn a_post_addressed_to_another_lane_goes_there_and_not_to_the_asker() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    reads(&h, "lane-cy", "cy", "2026-12-15T06:20:00Z");
    let out = bo_posts(&h, ANSWERED, "For cy: HAPPY PR 42");
    assert!(out.contains("copied to lane-cy"), "{out}");
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn a_post_by_someone_else_in_the_answerers_room_is_not_copied_to_the_asker() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    room(
        &h,
        ANSWERED,
        &["post", "--room", "lane-bo", "--as", "cy", "HAPPY"],
    );
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn an_open_asker_who_read_nothing_for_hours_never_refuses_the_answer() {
    let h = home();
    asks_bo_having_read_at(&h, "ana", "2026-12-15T04:00:00Z", OPENED);
    for text in ["HAPPY", "For ana, from bo: HAPPY"] {
        let out = bo_posts(&h, "2026-12-15T07:50:00Z", text);
        assert!(out.contains("copied to lane-ana"), "{out}");
    }
}

#[test]
fn an_addressee_who_never_asked_and_read_nothing_for_hours_is_still_refused() {
    let h = home();
    asks_bo_having_read_at(&h, "ana", "2026-12-15T04:00:00Z", OPENED);
    reads(&h, "lane-cy", "cy", "2026-12-15T04:00:00Z");
    let err = refused_at(&h, "2026-12-15T07:50:00Z", "lane-bo", "bo", "For cy: HAPPY");
    assert!(err.contains("cy has read nothing since"), "{err}");
}

#[test]
fn a_slip_naming_the_author_is_no_ask() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-15T06:00:00Z");
    let dir = h.vault.path().join("rooms/lane-bo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("20261215T062100Z-slip.md"),
        "---\nid: 0193a000-0000-7000-8000-000000000001\nauthor: ana\nslip_of: 0193a000-0000-7000-8000-000000000002\nowes: bo\n---\nFor bo: a slip that quotes the ask.\n",
    )
    .unwrap();
    bo_posts(&h, ANSWERED, "HAPPY");
    assert_eq!(in_room(&h, "lane-ana").len(), 1);
}

#[test]
fn an_asker_with_no_room_folder_is_skipped_and_the_post_still_lands() {
    let h = home();
    room(
        &h,
        OPENED,
        &["post", "--room", "lane-bo", "--as", "ana", TIMED_ASK],
    );
    let out = bo_posts(&h, ANSWERED, "HAPPY");
    assert!(!out.contains("copied"), "{out}");
    assert!(in_room(&h, "lane-ana").is_empty());
}

#[test]
fn an_author_with_a_session_suffix_still_finds_its_asker() {
    let h = home();
    asks_bo(&h, "ana", OPENED);
    room(
        &h,
        ANSWERED,
        &["post", "--room", "lane-bo", "--as", "bo [c4e2a9]", "HAPPY"],
    );
    assert_eq!(in_room(&h, "lane-ana").len(), 2);
}

#[test]
fn a_one_digit_hour_opens_the_ask_and_an_hour_past_23_does_not() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-15T06:00:00Z");
    reads(&h, "lane-cy", "cy", "2026-12-15T06:00:00Z");
    for (asker, ask) in [("ana", "9:05 For bo: moved"), ("cy", "25:05 For bo: moved")] {
        room(
            &h,
            OPENED,
            &["post", "--room", "lane-bo", "--as", asker, ask],
        );
    }
    bo_posts(&h, ANSWERED, "HAPPY");
    assert_eq!(in_room(&h, "lane-ana").len(), 2);
    assert_eq!(in_room(&h, "lane-cy").len(), 1);
}

#[test]
fn an_asker_whose_name_maps_to_the_authors_own_room_is_not_copied_into_it() {
    let h = home();
    reads(&h, "lane-foo-bar", "foo-bar", "2026-12-15T06:00:00Z");
    room(
        &h,
        OPENED,
        &[
            "post",
            "--room",
            "lane-foo-bar",
            "--as",
            "foo bar",
            "For foo-bar: moved",
        ],
    );
    let before = in_room(&h, "lane-foo-bar").len();
    let out = room(
        &h,
        ANSWERED,
        &["post", "--room", "lane-foo-bar", "--as", "foo-bar", "HAPPY"],
    );
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(in_room(&h, "lane-foo-bar").len(), before + 1);
}

#[test]
fn an_asker_whose_name_is_no_room_name_is_skipped() {
    let h = home();
    fs::create_dir_all(h.vault.path().join("rooms/lane-ana.x")).unwrap();
    room(
        &h,
        OPENED,
        &["post", "--room", "lane-bo", "--as", "ana.x", TIMED_ASK],
    );
    let out = bo_posts(&h, ANSWERED, "HAPPY");
    assert!(!out.contains("copied"), "{out}");
    assert!(in_room(&h, "lane-ana.x").is_empty());
}

#[cfg(unix)]
#[test]
fn an_asker_whose_room_folder_is_a_link_is_skipped() {
    let h = home();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(h.vault.path().join("rooms")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.vault.path().join("rooms/lane-ana")).unwrap();
    room(
        &h,
        OPENED,
        &["post", "--room", "lane-bo", "--as", "ana", TIMED_ASK],
    );
    let out = bo_posts(&h, ANSWERED, "HAPPY");
    assert!(!out.contains("copied"), "{out}");
    assert_eq!(files(elsewhere.path()).len(), 0);
}

const SESSION: &str = "0a1b2c3d-1111-4222-8333-444455556666";

/// `brain --now <at> room <args>` run inside Claude Code session `session`, whatever it exits as.
fn room_in(h: &Home, session: &str, at: &str, args: &[&str]) -> std::process::Output {
    h.command()
        .args(["--now", at, "room"])
        .args(args)
        .env("CLAUDE_CODE_SESSION_ID", session)
        .output()
        .unwrap()
}

#[test]
fn a_post_made_in_a_session_carries_its_session() {
    let h = home();
    let out = room_in(&h, SESSION, T, &["post", "hi", "--as", "manager"]);
    assert!(out.status.success(), "{out:?}");
    let rel = h.post_path(&String::from_utf8(out.stdout).unwrap());
    let text = read(&h, &rel);
    assert!(text.contains(&format!("\nsession: {SESSION}\n")), "{text}");
}

#[test]
fn a_post_through_mcp_carries_its_session() {
    let h = home();
    let mut lane = super::mcp::Mcp::spawn(
        &h,
        &[("CLAUDE_CODE_SESSION_ID", SESSION)],
        &["--as", "manager"],
    );
    let (text, err) = lane.text("room_post", serde_json::json!({"text": "hi"}));
    assert!(!err, "{text}");
    let posts = in_room(&h, "squads");
    assert_eq!(posts.len(), 1, "{posts:?}");
    let text = read(&h, &format!("rooms/squads/{}", posts[0]));
    assert!(text.contains(&format!("\nsession: {SESSION}\n")), "{text}");
}

/// A session posting as the owner's own name is how one command forges the owner.
#[test]
fn a_session_cannot_post_as_the_owner() {
    let h = home();
    for args in [
        &["post", "hi"][..],
        &["post", "hi", "--as", "riley"],
        &["post", "hi", "--as", "RILEY"],
        &["post", "hi", "--as", " Riley "],
        &["post", "hi", "--as", "ri\u{200c}ley"],
        &["post", "hi", "--as", "riley\u{200d}"],
        &["post", "hi", "--as", "ri\u{fe0f}ley"],
        &["post", "hi", "--as", "ri\u{e0100}ley"],
        &["post", "hi", "--as", "ri\u{180b}ley"],
    ] {
        let out = room_in(&h, SESSION, T, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(why.contains("--as <lane name>"), "{args:?}: {why}");
    }
    assert!(in_room(&h, "squads").is_empty());
    // Another name goes through, and the owner outside a session posts as before.
    let ok = room_in(&h, SESSION, T, &["post", "hi", "--as", "manager"]);
    assert!(ok.status.success(), "{ok:?}");
    let rel = h.post_path(&room(&h, T, &["post", "mine"]));
    assert!(read(&h, &rel).contains("\nauthor: riley\n"));
}

#[test]
fn a_copy_carries_the_session_of_the_post_it_copies() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = room_in(
        &h,
        SESSION,
        ASKED,
        &["post", "--room", "lane-bo", "--as", "bo [c4e2a9]", ASK],
    );
    assert!(out.status.success(), "{out:?}");
    // Both are written by the one call, so the copy cannot take another session than its
    // original's; the test pins that they agree and that neither goes unstamped.
    let stamp = format!("\nsession: {SESSION}\n");
    let original = read(&h, &format!("rooms/lane-bo/{}", in_room(&h, "lane-bo")[0]));
    assert!(original.contains(&stamp), "{original}");
    let copy = &in_room(&h, "lane-ana")[1];
    let text = read(&h, &format!("rooms/lane-ana/{copy}"));
    assert!(text.contains("copy_of: "), "{text}");
    assert!(text.contains(&stamp), "{text}");
}

#[test]
fn a_session_cannot_post_as_the_owner_through_mcp() {
    let h = home();
    let mut lane = super::mcp::Mcp::spawn(&h, &[("CLAUDE_CODE_SESSION_ID", SESSION)], &[]);
    for args in [
        serde_json::json!({"text": "hi"}),
        serde_json::json!({"text": "hi", "author": "Riley"}),
    ] {
        let (text, err) = lane.text("room_post", args);
        assert!(
            err && text.contains("a session cannot post as riley"),
            "{text}"
        );
    }
    assert!(in_room(&h, "squads").is_empty());
}

#[test]
fn a_name_with_an_invisible_character_is_refused() {
    let h = home();
    for mark in [
        '\u{ad}',
        '\u{34f}',
        '\u{61c}',
        '\u{115f}',
        '\u{180e}',
        '\u{200b}',
        '\u{200e}',
        '\u{200f}',
        '\u{202e}',
        '\u{2062}',
        '\u{2066}',
        '\u{206a}',
        '\u{3164}',
        '\u{feff}',
        '\u{fff9}',
        '\u{e0041}',
    ] {
        let why = refused(&h, &["post", "hi", "--as", &format!("ri{mark}ley")]);
        assert!(
            why.contains("a name is 1 to 60 characters"),
            "{mark:?}: {why}"
        );
    }
    assert!(in_room(&h, "squads").is_empty());
    // A joiner some scripts need in a person's name stays allowed.
    room(&h, T, &["post", "hi", "--as", "my\u{200c}name"]);
    assert_eq!(in_room(&h, "squads").len(), 1);
}

#[test]
fn read_shows_the_session_beside_the_author_and_unstamped_where_there_is_none() {
    let h = home();
    room_in(&h, SESSION, T, &["post", "signed", "--as", "manager"]);
    put_post(&h, "20261126T080001Z-old.md", "written before stamps");
    let out = room(&h, T, &["read"]);
    assert!(out.contains("manager [0a1b2c3d]  [id "), "{out}");
    assert!(out.contains("]  signed"), "{out}");
    assert!(out.contains("[unstamped]"), "{out}");
}

/// `brain --now T room post <args>` with `input` on stdin.
fn post_stdin(h: &Home, args: &[&str], input: impl Into<Vec<u8>>) -> std::process::Output {
    let mut all = vec!["--now", T, "room", "post"];
    all.extend_from_slice(args);
    h.brain().args(&all).write_stdin(input).output().unwrap()
}

#[test]
fn room_post_stdin_reads_the_text() {
    let h = home();
    let out = post_stdin(
        &h,
        &["--stdin", "--room", "lane-bo", "--as", "bo"],
        "Release go\nship it tonight\n",
    );
    assert!(out.status.success(), "{out:?}");
    let shown = room(&h, T, &["read", "--room", "lane-bo"]);
    assert!(shown.contains("bo [unstamped]  [id "), "{shown}");
    assert!(shown.contains("]  Release go"), "{shown}");
    assert!(shown.contains("ship it tonight"), "{shown}");
}

#[test]
fn room_post_stdin_drops_a_leading_byte_order_mark() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-11-26T07:00:00Z");
    let out = post_stdin(
        &h,
        &["--stdin", "--room", "lane-bo", "--as", "bo"],
        "\u{feff}For ana: is the catalogue in?",
    );
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.lines().any(|l| l == "copied to lane-ana"), "{said}");
}

#[test]
fn room_post_stdin_not_utf8_posts_nothing() {
    let h = home();
    let out = post_stdin(&h, &["--stdin"], vec![0xff, 0xfe, b'a']);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(files(&h.vault.path().join("rooms")).is_empty());
}

#[test]
fn room_post_text_dash_is_posted_as_given() {
    let h = home();
    let rel = h.post_path(&room(&h, T, &["post", "-", "--as", "bo"]));
    let note = read(&h, &rel);
    assert!(note.ends_with("---\n-\n"), "{note}");
}

#[test]
fn room_post_stdin_with_text_is_refused() {
    let h = home();
    let out = post_stdin(&h, &["x", "--stdin"], "y");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(files(&h.vault.path().join("rooms")).is_empty());
}

#[test]
fn room_post_without_text_or_stdin_is_refused() {
    let h = home();
    let out = post_stdin(&h, &["--as", "bo"], "");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(files(&h.vault.path().join("rooms")).is_empty());
}

#[test]
fn room_post_stdin_empty_posts_nothing() {
    let h = home();
    for input in ["", "  \n"] {
        let out = post_stdin(&h, &["--stdin"], input);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("empty"),
            "{out:?}"
        );
    }
    assert!(files(&h.vault.path().join("rooms")).is_empty());
}

#[test]
fn room_post_stdin_over_the_note_cap_posts_nothing() {
    let cap = brain_note::MAX_NOTE_BYTES as usize;
    let mut cut_in_spaces = vec![b'a'; cap - 2000];
    cut_in_spaces.extend(vec![b' '; 4000]);
    cut_in_spaces.extend(b"the tail");
    let inputs: [Vec<u8>; 3] = [
        vec![b'a'; cap + 1],
        cut_in_spaces,
        "\u{e9}".repeat(cap / 2 + 1).into_bytes(),
    ];
    for input in inputs {
        let h = home();
        let out = post_stdin(&h, &["--stdin"], input);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&format!("at most {} MiB", cap >> 20)),
            "{out:?}"
        );
        assert!(files(&h.vault.path().join("rooms")).is_empty());
    }
}

#[test]
fn room_post_stdin_stops_reading_at_the_cap() {
    use std::io::Write;
    let h = home();
    let mut child = h
        .command()
        .args(["--now", T, "room", "post", "--stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Past the cap, and the pipe stays open: only a bounded read can end.
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&vec![b'a'; brain_note::MAX_NOTE_BYTES as usize + 1])
        .unwrap();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if started.elapsed().as_secs() >= 30 {
            let _ = child.kill();
            panic!("it kept reading past the cap");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    drop(stdin);
    assert_eq!(status.code(), Some(1));
    assert!(files(&h.vault.path().join("rooms")).is_empty());
}

// Replacing a post.

const T1: &str = "2026-11-26T08:01:00Z";
const T2: &str = "2026-11-26T08:02:00Z";

/// `brain room post <args>` at `at`: the id it printed, on its first line.
fn post_id(h: &Home, at: &str, args: &[&str]) -> String {
    let out = room(h, at, &[&["post"][..], args].concat());
    let id = out.lines().next().unwrap().to_string();
    assert!(uuid::Uuid::parse_str(&id).is_ok(), "no id: {out}");
    id
}

/// The one file under `rooms/<room>` whose post holds `line`, as text.
fn holding(h: &Home, room_name: &str, line: &str) -> String {
    let mut found = in_room(h, room_name)
        .into_iter()
        .map(|f| read(h, &format!("rooms/{room_name}/{f}")))
        .filter(|t| t.lines().any(|l| l == line));
    let one = found
        .next()
        .unwrap_or_else(|| panic!("no post with {line}"));
    assert!(found.next().is_none(), "two posts with {line}");
    one
}

#[test]
fn replaced_plan_is_shown_overtaken_in_room_read() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    let b = post_id(&h, T1, &["plan two", "--as", "ana", "--replaces", &a]);
    assert!(holding(&h, "squads", &format!("id: {b}")).contains(&format!("\nsupersedes: {a}\n")));
    assert_eq!(
        room(&h, T1, &["read"]),
        format!(
            "2026-11-26T08:00:00Z  ana [unstamped]  [id {a}]  plan one\n  overtaken by {b}\n    plan one\n\
             2026-11-26T08:01:00Z  ana [unstamped]  [id {b}]  plan two\n    plan two\n"
        )
    );
    let mut m = super::mcp::Mcp::start(&h);
    let (text, err) = m.text("room_read", serde_json::json!({}));
    assert!(!err, "{text}");
    let mark = format!(" title=\"plan one\" overtaken_by=\"{b}\">plan one</post>");
    assert!(text.contains(&mark), "{text}");
    assert_eq!(text.matches("overtaken_by").count(), 1, "{text}");
    // A mark stands only beside the post that made it.
    let last = room(&h, T1, &["read", "--last", "1"]);
    assert!(!last.contains("overtaken"), "{last}");
}

#[test]
fn replaces_given_to_the_tool_marks_the_older_post() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    let mut m = super::mcp::Mcp::start(&h);
    let (text, err) = m.text(
        "room_post",
        serde_json::json!({"text": "plan two", "as": "ana", "replaces": a}),
    );
    assert!(!err, "{text}");
    let b = holding(&h, "squads", &format!("supersedes: {a}"));
    let b = b.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    assert!(text.contains(&format!("id=\"{b}\"")), "{text}");
    let shown = room(&h, T1, &["read"]);
    assert!(shown.contains(&format!("overtaken by {b}")), "{shown}");
    let (text, err) = m.text(
        "room_post",
        serde_json::json!({"text": "plan three", "replaces": "plan two"}),
    );
    assert!(err && text.contains("is not a post's id"), "{text}");
    assert_eq!(in_room(&h, "squads").len(), 2);
}

#[test]
fn replaced_twice_marks_both_older() {
    let h = home();
    let a = post_id(&h, T, &["plan one"]);
    let b = post_id(&h, T1, &["plan two", "--replaces", &a]);
    let c = post_id(&h, T2, &["plan three", "--replaces", &b]);
    let shown = room(&h, T2, &["read"]);
    for (title, by) in [("plan one", &b), ("plan two", &c)] {
        let mark = format!("  {title}\n  overtaken by {by}\n    {title}\n");
        assert!(shown.contains(&mark), "{shown}");
    }
    assert_eq!(shown.matches("overtaken by").count(), 2, "{shown}");
    assert!(shown.contains("plan three"), "{shown}");
}

/// A post from no known session may be an agent's, so the person's own name replaces no more.
#[test]
fn only_a_post_by_the_same_author_marks_the_one_it_replaces() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    let b = post_id(
        &h,
        T1,
        &["plan two", "--as", "Ana [c4e2a9]", "--replaces", &a],
    );
    // Later, so either would be the one named if it counted.
    post_id(&h, T2, &["not hers", "--as", "bo", "--replaces", &a]);
    post_id(&h, T2, &["nor this", "--replaces", &a]);
    let shown = room(&h, T2, &["read"]);
    let mark = format!("  plan one\n  overtaken by {b}\n");
    assert!(shown.contains(&mark), "{shown}");
    assert_eq!(shown.matches("overtaken by").count(), 1, "{shown}");
    let mut m = super::mcp::Mcp::start(&h);
    let (text, err) = m.text("room_read", serde_json::json!({}));
    assert!(!err, "{text}");
    let mark = format!(" title=\"plan one\" overtaken_by=\"{b}\">");
    assert!(text.contains(&mark), "{text}");
    assert_eq!(text.matches("overtaken_by").count(), 1, "{text}");
}

/// Two posts written by hand name no author, and no one is the same author as no one.
#[test]
fn a_post_with_no_author_marks_no_other_with_none() {
    let h = home();
    h.put("rooms/squads/20261126T080000Z-one.md", "plan one\n");
    h.put(
        "rooms/squads/20261126T080100Z-two.md",
        "---\nsupersedes: rooms/squads/20261126T080000Z-one.md\n---\nplan two\n",
    );
    let shown = room(&h, T2, &["read"]);
    assert!(!shown.contains("overtaken by"), "{shown}");
}

#[test]
fn addressee_copies_carry_supersedes() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let bo = ["--room", "lane-bo", "--as", "bo"];
    let a = post_id(&h, ASKED, &[&bo[..], &["the first layout"]].concat());
    let b = post_id(&h, ASKED, &[&bo[..], &[ASK, "--replaces", &a]].concat());
    let copy = holding(&h, "lane-ana", &format!("copy_of: {b}"));
    assert!(copy.contains(&format!("\nsupersedes: {a}\n")), "{copy}");
}

/// The copy supersedes what its original does and is minted later, so it would win the mark if
/// search held it.
#[test]
fn search_marks_the_replaced_post_with_the_original_not_its_copy() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let bo = ["--room", "lane-bo", "--as", "bo"];
    let a = post_id(&h, ASKED, &[&bo[..], &["the first almanac"]].concat());
    let b = post_id(
        &h,
        ASKED,
        &[&bo[..], &["For ana: the second plan", "--replaces", &a]].concat(),
    );
    holding(&h, "lane-ana", &format!("copy_of: {b}"));
    let path = in_room(&h, "lane-bo")
        .into_iter()
        .map(|f| format!("rooms/lane-bo/{f}"))
        .find(|p| read(&h, p).contains(&format!("\nid: {b}\n")))
        .unwrap();
    h.run(&["index"]);
    let found = h.json(&["search", "--json", "--rooms", "first almanac"]);
    let old = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["path"].as_str().unwrap().contains("almanac"))
        .unwrap_or_else(|| panic!("{found}"));
    assert_eq!(old["overtaken_by"], path.as_str(), "{found}");
}

/// The copy keeps its own id, so the replacement names the original alone.
#[test]
fn replacing_a_post_that_has_a_copy_still_marks_the_original() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let bo = ["--room", "lane-bo", "--as", "bo"];
    let a = post_id(&h, ASKED, &[&bo[..], &[ASK]].concat());
    holding(&h, "lane-ana", &format!("copy_of: {a}"));
    let b = post_id(
        &h,
        "2026-12-06T05:15:59Z",
        &[&bo[..], &["For ana: the autumn one", "--replaces", &a]].concat(),
    );
    let shown = room(&h, ASKED, &["read", "--room", "lane-bo"]);
    assert_eq!(
        shown.matches(&format!("\n  overtaken by {b}\n")).count(),
        1,
        "{shown}"
    );
    // The copy of the old post is not marked, as docs/rooms.md says.
    let shown = room(&h, ASKED, &["read", "--room", "lane-ana"]);
    assert!(!shown.contains("overtaken"), "{shown}");
}

#[test]
fn replaces_that_is_not_a_uuid_is_refused() {
    let h = home();
    room(&h, T, &["post", "plan one"]);
    for at in [&[][..], &["--at", "2026-11-26T09:00:00Z"]] {
        let args = [
            "post",
            "plan two",
            "--room",
            "new",
            "--replaces",
            "plan-one",
        ];
        let said = refused(&h, &[&args[..], at].concat());
        assert!(said.contains("\"plan-one\" is not a post's id"), "{said}");
    }
    assert_eq!(in_room(&h, "new"), Vec::<String>::new());
    assert!(!h.home.path().join("data/room-scheduled").exists());
}

#[test]
fn replaces_naming_no_post_in_the_room_is_refused() {
    let h = home();
    let elsewhere = post_id(&h, T, &["plan one", "--room", "ops"]);
    room(&h, T, &["post", "hello"]);
    for at in [&[][..], &["--at", "2026-11-26T09:00:00Z"]] {
        let args = ["post", "plan two", "--replaces", &elsewhere];
        let said = refused(&h, &[&args[..], at].concat());
        assert!(said.contains("no post in squads has the id"), "{said}");
    }
    assert_eq!(in_room(&h, "squads").len(), 1);
    assert!(!h.home.path().join("data/room-scheduled").exists());
}

/// A post written by hand on 26 November 2026 at `minute` past noon, or the day `day` says, with
/// `keys` in its frontmatter.
fn put_plan(h: &Home, day: u32, minute: u32, title: &str, keys: &str) {
    h.put(
        &format!("rooms/squads/202611{day}T12{minute:02}00Z-{title}.md"),
        &format!("---\nauthor: ana\nposted: 2026-11-{day}T12:{minute:02}:00Z\ntitle: {title}\n{keys}---\nwords\n"),
    );
}

const ONE: &str = "0195f2e0-0000-7000-8000-000000000001";
const TWO: &str = "0195f2e0-0000-7000-8000-000000000002";
const THREE: &str = "0195f2e0-0000-7000-8000-000000000003";

/// The mark matches ids as brain writes them, in any case: a post it cannot match is refused, not
/// taken and never marked.
#[test]
fn replaces_takes_only_an_id_the_mark_will_match() {
    let h = home();
    let bare = ONE.replace('-', "");
    for id in [
        bare.clone(),
        format!("\"{{{ONE}}}\""),
        format!("urn:uuid:{ONE}"),
    ] {
        put_plan(&h, 26, 0, "one", &format!("id: {id}\n"));
        for given in [ONE, &bare] {
            let said = refused(&h, &["post", "plan two", "--replaces", given]);
            assert!(said.contains(&format!("the id {ONE}")), "{id}: {said}");
        }
    }
    assert_eq!(in_room(&h, "squads").len(), 1);
    put_plan(&h, 26, 0, "one", &format!("id: {}\n", ONE.to_uppercase()));
    let b = post_id(
        &h,
        "2026-11-26T12:01:00Z",
        &["plan two", "--as", "ana", "--replaces", &bare],
    );
    let shown = room(&h, T, &["read"]);
    assert!(
        shown.contains(&format!("  one\n  overtaken by {b}\n")),
        "{shown}"
    );
}

#[test]
fn a_post_and_its_replacement_new_together_are_marked_as_read_marks_them() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    room(&h, T, &["new", "--as", "early"]);
    let b = post_id(&h, T1, &["plan two", "--as", "ana", "--replaces", &a]);
    let new = room(&h, T1, &["new", "--as", "bo"]);
    assert!(
        new.contains(&format!("  plan one\n  overtaken by {b}\n")),
        "{new}"
    );
    assert_eq!(new, room(&h, T1, &["read"]));
    let mut m = super::mcp::Mcp::start(&h);
    let (text, err) = m.text("room_new", serde_json::json!({"as": "cy"}));
    assert!(!err, "{text}");
    let mark = format!(" title=\"plan one\" overtaken_by=\"{b}\">plan one</post>");
    assert!(text.contains(&mark), "{text}");
    assert_eq!(text.matches("overtaken_by").count(), 1, "{text}");
    let (text, err) = m.text(
        "room_join",
        serde_json::json!({"room": "squads", "as": "dee"}),
    );
    assert!(!err, "{text}");
    assert!(text.contains(&mark), "{text}");
    assert_eq!(text.matches("overtaken_by").count(), 1, "{text}");
    let watch = h
        .brain()
        .args(["--now", T1, "room", "watch", "--once", "--as", "eli"])
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    assert!(watch.status.success(), "{watch:?}");
    let heard = String::from_utf8_lossy(&watch.stdout);
    assert!(heard.contains(&mark), "{heard}");
    assert_eq!(heard.matches("overtaken_by").count(), 1, "{heard}");
    // Shown the first post before there was a second, a reader is given the second unmarked.
    let later = room(&h, T1, &["new", "--as", "early"]);
    assert!(
        later.contains("plan two") && !later.contains("overtaken"),
        "{later}"
    );
}

#[test]
fn the_post_a_mark_names_shows_that_id() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    let ask = ["plan two", "--as", "ana", "--kind", "ask", "--replaces", &a];
    let b = post_id(&h, T1, &ask);
    room(&h, T2, &["post", "lunch", "--as", "ana"]);
    for args in [&["read"][..], &["new", "--as", "bo"]] {
        let shown = room(&h, T2, args);
        assert!(
            shown.contains(&format!("\n  overtaken by {b}\n")),
            "{shown}"
        );
        let own = format!("  ana [unstamped]  [id {b}]  [ask]  plan two\n");
        assert!(shown.contains(&own), "{args:?}: {shown}");
        assert_eq!(shown.matches("[id ").count(), 3, "{args:?}: {shown}");
    }
    // Without the post it replaces beside it, no mark names it.
    let last = room(&h, T2, &["read", "--last", "2"]);
    assert!(
        last.contains("plan two") && !last.contains("overtaken"),
        "{last}"
    );
}

#[test]
fn a_watch_marks_a_post_only_beside_the_one_that_replaced_it() {
    let h = home();
    let one = ["plan one", "--as", "bo [c4e2a9]", "--kind", "ask"];
    let a = post_id(&h, T, &one);
    let two = ["plan two", "--as", "bo", "--kind", "status", "--replaces"];
    let b = post_id(&h, T1, &[&two[..], &[&a]].concat());
    let heard = |args: &[&str]| {
        let args = [&["watch", "--once", "--peek"][..], args].concat();
        let said = room(&h, T1, &args);
        assert!(said.contains(">plan one</post>"), "{args:?}: {said}");
        said
    };
    assert!(heard(&["--as", "eli"]).contains(&format!(" overtaken_by=\"{b}\"")));
    for passed_over in [
        &["--as", "eli", "--ignore", "plan two"][..],
        &["--as", "eli", "--kind", "ask"],
        &["--as", "bo"],
    ] {
        let said = heard(passed_over);
        assert!(!said.contains("overtaken_by"), "{passed_over:?}: {said}");
    }
}

/// Eight of these are more than a reply holds, though it gives only the start of each.
fn long() -> String {
    "x".repeat(5_000)
}

#[test]
fn a_reply_cut_short_marks_only_beside_the_posts_it_holds() {
    let h = home();
    let long = long();
    let a = post_id(&h, T, &["plan one"]);
    let b = post_id(&h, T, &["plan two", "--room", "both"]);
    let c = post_id(&h, T, &["plan three", "--room", "both", "--replaces", &b]);
    for name in ["squads", "both"] {
        for _ in 0..8 {
            room(&h, T1, &["post", &long, "--room", name]);
        }
    }
    post_id(&h, T2, &["the last plan", "--replaces", &a]);
    post_id(
        &h,
        T2,
        &["the last plan", "--room", "both", "--replaces", &b],
    );
    let mut m = super::mcp::Mcp::start(&h);
    let mut new = |name: &str| {
        let args = serde_json::json!({"room": name, "as": "bo"});
        let (text, err) = m.text("room_new", args);
        assert!(!err && text.contains("more not shown"), "{text}");
        assert!(!text.contains("the last plan"), "{text}");
        text
    };
    let text = new("squads");
    assert!(text.contains(">plan one</post>") && !text.contains("overtaken_by"));
    // Of two that replace it, the one that is shown is named.
    let text = new("both");
    let mark = format!(" overtaken_by=\"{c}\">plan two</post>");
    assert!(text.contains(&mark), "{text}");
}

/// A post written by hand can name a later one of its day.
#[test]
fn a_read_cut_short_marks_only_beside_the_posts_it_holds() {
    let h = home();
    put_plan(
        &h,
        26,
        0,
        "early",
        &format!("id: {TWO}\nsupersedes: {ONE}\n"),
    );
    let long = long();
    for _ in 0..8 {
        room(&h, "2026-11-26T12:01:00Z", &["post", &long]);
    }
    put_plan(&h, 26, 3, "late", &format!("id: {ONE}\n"));
    let mut m = super::mcp::Mcp::start(&h);
    let (text, err) = m.text("room_read", serde_json::json!({}));
    assert!(!err && text.contains("older not shown"), "{text}");
    assert!(text.contains("title=\"late\"") && !text.contains("title=\"early\""));
    assert!(!text.contains("overtaken_by"));
    // The whole of it, in a terminal, has both.
    let shown = room(&h, T, &["read"]);
    assert!(shown.contains(&format!("  late\n  overtaken by {TWO}\n")));
}

#[test]
fn a_listed_supersedes_marks_each() {
    let h = home();
    put_plan(&h, 26, 0, "one", &format!("id: {ONE}\n"));
    put_plan(&h, 26, 1, "two", &format!("id: {TWO}\n"));
    let both = format!("id: {THREE}\nsupersedes:\n  - {ONE}\n  - {TWO}\n");
    put_plan(&h, 26, 2, "three", &both);
    let shown = room(&h, T, &["read"]);
    for title in ["one", "two"] {
        let mark = format!("  {title}\n  overtaken by {THREE}\n");
        assert!(shown.contains(&mark), "{shown}");
    }
    assert_eq!(shown.matches("overtaken by").count(), 2, "{shown}");
}

#[test]
fn a_post_of_an_earlier_day_overtakes_nothing() {
    let h = home();
    put_plan(
        &h,
        25,
        0,
        "early",
        &format!("id: {TWO}\nsupersedes: {ONE}\n"),
    );
    put_plan(&h, 26, 0, "late", &format!("id: {ONE}\n"));
    let shown = room(&h, T, &["read"]);
    assert!(
        shown.contains("  early\n") && shown.contains("  late\n"),
        "{shown}"
    );
    assert!(!shown.contains("overtaken"), "{shown}");
}

#[test]
fn a_post_with_no_id_is_named_by_its_path() {
    let h = home();
    put_plan(&h, 26, 0, "one", &format!("id: {ONE}\n"));
    put_plan(&h, 26, 1, "two", &format!("supersedes: {ONE}\n"));
    let shown = room(&h, T, &["read"]);
    let path = "rooms/squads/20261126T120100Z-two.md";
    let mark = format!("  one\n  overtaken by {path}\n");
    assert!(shown.contains(&mark), "{shown}");
    let own = format!("  ana [unstamped]  [path {path}]  two\n");
    assert!(shown.contains(&own), "{shown}");
    assert_eq!(shown.matches("[path ").count(), 1, "{shown}");
}

/// Ordinary posts, one written by hand, as `room read` and `room_read` have always given them.
#[test]
fn room_read_without_supersedes_is_unchanged() {
    let h = home();
    h.put(
        "rooms/squads/20261126T080000Z-one.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\nroom: squads\nauthor: ana\nposted: 2026-11-26T08:00:00Z\ntitle: Plan one\nvisibility: private\npost_kind: status\n---\nfirst\n\nsecond\n",
    );
    h.put("rooms/squads/20261126T080100Z-two.md", "by hand\n");
    h.put(
        "rooms/squads/20261126T080200Z-three.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000003\nroom: squads\nauthor: bo\nposted: 2026-11-26T08:02:00Z\ntitle: Plan three\nvisibility: private\nsession: 0a1b2c3d-1\n---\nwords\n",
    );
    assert_eq!(
        room(&h, T2, &["read"]),
        "2026-11-26T08:00:00Z  ana [unstamped]  [id 0195f2e0-0000-7000-8000-000000000001]  [status]  Plan one\n    first\n    \n    second\n\
         2026-11-26T08:01:00Z   [unstamped]  by hand\n    by hand\n\
         2026-11-26T08:02:00Z  bo [0a1b2c3d]  [id 0195f2e0-0000-7000-8000-000000000003]  Plan three\n    words\n"
    );
    let (text, _) = super::mcp::Mcp::start(&h).text("room_read", serde_json::json!({}));
    assert_eq!(
        text,
        "Last in squads, newest last:\n\
         <post id=\"0195f2e0-0000-7000-8000-000000000001\" room=\"squads\" author=\"ana\" session=\"unstamped\" posted=\"2026-11-26T08:00:00Z\" title=\"Plan one\">first\n\nsecond</post>\n\
         <post id=\"\" room=\"squads\" author=\"\" session=\"unstamped\" posted=\"2026-11-26T08:01:00Z\" title=\"by hand\">by hand</post>\n\
         <post id=\"0195f2e0-0000-7000-8000-000000000003\" room=\"squads\" author=\"bo\" session=\"0a1b2c3d\" posted=\"2026-11-26T08:02:00Z\" title=\"Plan three\">words</post>"
    );
}

/// A vault of two notes and two posts about one subject, the second post with `extra` in its
/// frontmatter, searched with rooms: each hit's path, snippet and marks, in order.
fn searched(extra: &str) -> Vec<String> {
    found_in(&quinces("ana", extra))
}

/// The vault `searched` searches, its second post by `author`.
fn quinces(author: &str, extra: &str) -> Home {
    let h = home();
    let post = |n: u32, author: &str, extra: &str, text: &str| {
        h.put(
            &format!("rooms/squads/20261126T080{n}00Z-plan.md"),
            &format!("---\nid: 0195f2e0-0000-7000-8000-00000000000{n}\nauthor: {author}\nposted: 2026-11-26T08:0{n}:00Z\ntitle: Plan {n}\n{extra}---\n{text}\n"),
        );
    };
    h.put(
        "orchard.md",
        "---\ndate: 2026-11-20\n---\nthe quince orchard is pruned\n",
    );
    h.put("kiln.md", "---\ndate: 2026-11-21\n---\nthe kiln is hot\n");
    post(1, "ana", "", "prune the quince on Monday");
    post(2, author, extra, "prune the quince on Friday");
    h.run(&["--now", T2, "index"]);
    h
}

fn found_in(h: &Home) -> Vec<String> {
    let found = h.json(&["--now", T2, "search", "--json", "--rooms", "quince"]);
    ["hits", "near"]
        .iter()
        .flat_map(|k| found[k].as_array().unwrap())
        .map(|x| {
            format!(
                "{} {} {} {}",
                x["path"], x["snippet"], x["overtaken_by"], x["older_than"]
            )
        })
        .collect()
}

#[test]
fn search_with_rooms_shows_overtaken_post() {
    let hits = searched("supersedes: 0195f2e0-0000-7000-8000-000000000001\n");
    let old = hits
        .iter()
        .find(|x| x.contains("080100Z-plan.md\" \"prune"))
        .unwrap_or_else(|| panic!("{hits:?}"));
    assert!(
        old.contains(" \"rooms/squads/20261126T080200Z-plan.md\" "),
        "{hits:?}"
    );
}

#[test]
fn search_with_rooms_does_not_mark_another_authors_post() {
    let h = quinces("bo", "supersedes: 0195f2e0-0000-7000-8000-000000000001\n");
    let hits = found_in(&h);
    assert!(
        hits.iter().any(|x| x.contains("080200Z-plan.md")),
        "{hits:?}"
    );
    for hit in &hits {
        assert!(hit.contains(" null "), "{hits:?}");
    }
    let args = serde_json::json!({"query": "quince", "include_rooms": true});
    let (text, err) = super::mcp::Mcp::start(&h).text("search_my_brain", args);
    assert!(!err && text.contains("080200Z-plan.md"), "{text}");
    assert!(!text.contains("overtaken_by"), "{text}");
}

#[test]
fn search_without_supersedes_unchanged() {
    assert_eq!(
        searched(""),
        [
            r#""orchard.md" "the quince orchard is pruned" null null"#,
            r#""rooms/squads/20261126T080100Z-plan.md" "prune the quince on Monday" null null"#,
            r#""rooms/squads/20261126T080200Z-plan.md" "prune the quince on Friday" null null"#,
        ]
    );
}

/// An id a mark names, or one to pass to `--replaces`, is on screen for every post.
#[test]
fn room_read_and_new_print_each_post_id() {
    let h = home();
    let a = post_id(&h, T, &["plan one", "--as", "ana"]);
    let b = post_id(&h, T1, &["plan two", "--as", "bo"]);
    for args in [&["read"][..], &["new", "--as", "noor"]] {
        let shown = room(&h, T2, args);
        for id in [&a, &b] {
            assert!(shown.contains(&format!("[id {id}]  ")), "{args:?}: {shown}");
        }
    }
}

/// `ana` and `cy` each read their own room just before the ask, and `bo` posts `text` in its own.
fn post_to_two_readers(h: &Home, text: &str) -> String {
    reads(h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    reads(h, "lane-cy", "cy", "2026-12-06T04:44:29Z");
    room(h, ASKED, &["post", "--room", "lane-bo", "--as", "bo", text])
}

#[test]
fn every_copied_name_gets_the_post() {
    let h = home();
    let out = post_to_two_readers(&h, "For bo, cc ana, cy: the menu is out.");
    assert!(out.contains("copied to lane-ana"), "{out}");
    assert!(out.contains("copied to lane-cy"), "{out}");
}

#[test]
fn a_name_no_reader_has_is_said() {
    let h = home();
    let out = post_to_two_readers(&h, "For zed, cc the print shop: the menu is out.");
    assert!(out.contains("Reached nobody: zed, print shop."), "{out}");
}

#[test]
fn a_reader_of_this_room_the_person_and_every_lane_are_not_said_to_be_unreached() {
    let h = home();
    reads(&h, "lane-bo", "dee", "2026-12-06T04:44:29Z");
    for text in [
        "For dee, cc riley: the menu is out.",
        "For every lane: hold the merges.",
        "For bo, cc all: hold the merges.",
    ] {
        let out = post_to_two_readers(&h, text);
        assert!(!out.contains("Reached nobody"), "{text}: {out}");
    }
}

#[test]
fn a_copied_reader_gone_quiet_is_posted_to_and_said() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T01:00:00Z");
    let out = room(
        &h,
        ASKED,
        &[
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "For bo, cc ana: done.",
        ],
    );
    assert!(out.contains("copied to lane-ana"), "{out}");
    assert!(out.contains("ana has read nothing since"), "{out}");
}

#[test]
fn a_held_post_says_who_it_reaches_not_and_reaches_the_copied() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    let out = room(
        &h,
        ASKED,
        &[
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "--at",
            "2026-12-06T05:15:00Z",
            "For bo, cc ana, zed: done.",
        ],
    );
    assert!(out.contains("Reaches nobody yet: zed."), "{out}");
    let daemon = super::daemon::Daemon::start_at(
        &h,
        "2026-12-06T05:16:00Z",
        &[("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
    );
    super::daemon::until(
        "the copy",
        || in_room(&h, "lane-ana").len() == 2,
        || daemon.stderr(),
    );
}

#[test]
fn a_held_post_whose_readers_cannot_be_read_is_not_held() {
    let h = home();
    let readers = h.home.path().join("data/room-readers");
    let _ = fs::remove_dir_all(&readers);
    fs::write(&readers, "not a folder").unwrap();
    let post = |text: &str| {
        let out = h
            .brain()
            .args([
                "--now",
                ASKED,
                "room",
                "post",
                "--at",
                "2026-12-06T05:15:00Z",
                text,
            ])
            .output()
            .unwrap();
        (
            out.status.success(),
            h.home.path().join("data/room-scheduled"),
        )
    };
    let (ok, held) = post("For bo: done.");
    assert!(!ok);
    assert!(files(&held).is_empty());
    // A post refused by a check of its own says that, whatever the readers are.
    let said = refused(&h, &["post", "--at", "tomorrow", "For bo: done."]);
    assert!(said.contains("tomorrow"), "{said}");
    let (ok, held) = post("done.");
    assert!(ok, "a post for nobody reads no readers");
    assert_eq!(files(&held).len(), 1);
}

/// Only whom a post asks may answer it into their own room.
#[test]
fn a_copied_name_does_not_get_the_askers_answers() {
    let h = home();
    reads(&h, "lane-ana", "ana", "2026-12-06T04:44:29Z");
    reads(&h, "lane-cy", "cy", "2026-12-06T04:44:29Z");
    reads(&h, "lane-bo", "bo", "2026-12-06T04:44:29Z");
    room(
        &h,
        ASKED,
        &[
            "post",
            "--room",
            "lane-bo",
            "--as",
            "ana",
            "For cy, cc bo: x",
        ],
    );
    let out = room(
        &h,
        ASKED,
        &["post", "--room", "lane-bo", "--as", "bo", "done."],
    );
    assert!(!out.contains("copied to lane-ana"), "{out}");
}
