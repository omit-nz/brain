//! Nodes closed by an answer posted in a room, and what is left open after. Every name here is
//! made up.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use brain_index::records::{WriteError, Writer};
use brain_work::clears::{RoomPost, RoomPosts, Sweep, sweep};
use brain_work::open::{OpenList, open_for};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Outcome};
use brain_work::{Names, Work};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use tempfile::TempDir;

use super::Home;
use super::daemon::{Daemon, until};
use super::mcp::Mcp;

/// The second every node starts to wait in, and a time in it.
const SINCE: i64 = 1_767_600_000;
const NOW: i64 = SINCE * 1000 + 999;
/// When the sweeps look.
const LATER: i64 = NOW + 60_000;
const ROOM: &str = "review";
/// What every locked node here waits for. It has what a reply must escape and put on one line.
const WAIT: &str = "the <printer>\nproof";

struct Graph {
    work: Work,
    /// Held while the test runs, for a graph that is not in a `Home`.
    data: Option<TempDir>,
}

/// No list: any name may be stored.
struct AnyName;

impl Names for AnyName {
    fn refuse(&self, _: &[&str]) -> anyhow::Result<()> {
        Ok(())
    }
}

fn open(data: &Path) -> Work {
    Work::open_in(data, Box::new(AnyName)).unwrap()
}

/// A data folder a writer has made the work in.
fn graph() -> Graph {
    let data = TempDir::new().unwrap();
    Work::make_in(data.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    Graph {
        work: open(data.path()),
        data: Some(data),
    }
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn version(conn: &Connection, id: &str) -> i64 {
    let sql = "SELECT version FROM work_nodes WHERE id = ?1";
    conn.query_row(sql, [id], |r| r.get(0)).unwrap()
}

/// A locked node of `owner`.
fn step(work: &mut Work, owner: &str, title: &str) -> String {
    let claim = Claim {
        owner: Some(owner),
        target: Some("the bakery menu"),
        target_date: Some(NOW + 86_400_000),
        done_check: Some("the menu is printed"),
    };
    let id = verbs::add(work, me(), NOW, title, None, None, claim)
        .unwrap()
        .node;
    verbs::lock(work, me(), NOW, &id, 0, Claim::default(), WAIT).unwrap();
    id
}

fn await_in(work: &mut Work, id: &str, room: &str) -> Outcome {
    let at = version(work.conn(), id);
    verbs::wait_for(work, me(), NOW, id, at, room, "noor").unwrap()
}

fn block_on(work: &mut Work, id: &str, decision: &str) {
    let at = version(work.conn(), id);
    let on = Blocker {
        class: "owner_decision",
        by: decision,
    };
    let ask_again = FollowUp {
        at_ms: LATER + 86_400_000,
        room: ROOM,
    };
    verbs::block(work, me(), NOW, id, at, on, ask_again).unwrap();
}

fn finish(work: &mut Work, id: &str, evidence: &str) {
    let at = version(work.conn(), id);
    verbs::done(work, me(), NOW, id, at, evidence).unwrap();
}

impl Graph {
    fn conn(&self) -> &Connection {
        self.work.conn()
    }

    /// A locked node of Noor's that an answer of hers in `ROOM` closes.
    fn waiting(&mut self, title: &str) -> String {
        let id = step(&mut self.work, "noor", title);
        await_in(&mut self.work, &id, ROOM);
        id
    }

    fn sweep(&mut self, rooms: &dyn RoomPosts) -> Sweep {
        sweep(&mut self.work, rooms, LATER).unwrap()
    }

    fn state(&mut self, id: &str) -> String {
        let sql = "SELECT state FROM work_nodes WHERE id = ?1";
        self.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    /// What closed `id`, and when.
    fn closed_by(&mut self, id: &str) -> Option<(String, i64)> {
        let sql = "SELECT evidence, at FROM work_moves WHERE node = ?1 AND to_state = 'done'";
        self.conn()
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .unwrap()
    }

    fn batches(&mut self) -> i64 {
        let sql = "SELECT count(*) FROM batches";
        self.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn open(&mut self, owner: &str) -> OpenList {
        open_for(self.conn(), Some(owner), LATER).unwrap()
    }

    /// A sweep over `posts` in `ROOM` closes nothing, tries nothing and writes nothing.
    #[track_caller]
    fn leaves_open(&mut self, id: &str, posts: Vec<RoomPost>) {
        self.leaves_open_in(id, &rooms(ROOM, posts));
    }

    #[track_caller]
    fn leaves_open_in(&mut self, id: &str, rooms: &Rooms) {
        let batches = self.batches();
        let swept = self.sweep(rooms);
        assert!(swept.closes.is_empty(), "{:?}", swept.closes);
        assert!(swept.unread.is_empty(), "{:?}", swept.unread);
        assert_eq!(self.state(id), "locked");
        assert_eq!(self.batches(), batches);
    }
}

/// Rooms as a test fills them, given from a second on as the vault's are.
#[derive(Default)]
struct Rooms {
    posts: HashMap<String, Vec<RoomPost>>,
    reads: Cell<usize>,
}

impl RoomPosts for Rooms {
    fn posts_since(&self, room: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>> {
        self.reads.set(self.reads.get() + 1);
        let posts = self.posts.get(room).cloned().unwrap_or_default();
        Ok(posts.into_iter().filter(|p| p.at_s >= since_s).collect())
    }
}

fn rooms(room: &str, posts: Vec<RoomPost>) -> Rooms {
    Rooms {
        posts: [(room.to_string(), posts)].into(),
        ..Rooms::default()
    }
}

/// Noor's answer to `id`, a second after the wait began: the control every other post here is
/// one change away from.
fn answer(id: &str) -> RoomPost {
    RoomPost {
        uuid: "p1".into(),
        author: "noor".into(),
        text: format!("Print it as it is.\n{}\n", verbs::answer_line(id)),
        at_s: SINCE + 1,
        copy_of: None,
        at_terminal: true,
    }
}

#[track_caller]
fn closed(swept: &Sweep) -> Vec<&str> {
    assert!(swept.unread.is_empty(), "{:?}", swept.unread);
    swept
        .closes
        .iter()
        .map(|(id, close)| {
            assert!(close.is_ok(), "{id}: {close:?}");
            id.as_str()
        })
        .collect()
}

/// The one close `swept` tried on `id`, which was refused, as it says why.
#[track_caller]
fn refused(swept: &Sweep, id: &str) -> String {
    let (_, close) = swept.closes.iter().find(|(node, _)| node == id).unwrap();
    match close {
        Err(WriteError::Refused(why)) => why.clone(),
        other => panic!("{other:?}"),
    }
}

/// The controls below differ from this in one thing each.
#[test]
fn an_answer_closes_its_node() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let swept = g.sweep(&rooms(ROOM, vec![answer(&id)]));
    assert_eq!(closed(&swept), [id.as_str()]);
    assert_eq!(g.state(&id), "done");
    assert_eq!(g.closed_by(&id).unwrap().0, "room:p1");
    let writer: String = g
        .conn()
        .query_row(
            "SELECT writer_kind FROM batches ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(writer, "daemon");
}

#[test]
fn wrong_author_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    for author in ["sam", "Noor", "noor (scheduled)", ""] {
        let post = RoomPost {
            author: author.into(),
            ..answer(&id)
        };
        g.leaves_open(&id, vec![post]);
    }
}

#[test]
fn wrong_room_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    g.leaves_open_in(&id, &rooms("bakery", vec![answer(&id)]));
}

#[test]
fn a_question_naming_the_node_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let post = RoomPost {
        text: format!("have you {} yet?", verbs::answer_line(&id)),
        ..answer(&id)
    };
    g.leaves_open(&id, vec![post]);
}

#[test]
fn an_answer_to_a_longer_id_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let line = verbs::answer_line(&id);
    for longer in [format!("{line}0"), format!("{line}-2"), format!("{line}.")] {
        let post = RoomPost {
            text: longer,
            ..answer(&id)
        };
        g.leaves_open(&id, vec![post]);
    }
    let post = RoomPost {
        text: format!("{line}\tprint it"),
        ..answer(&id)
    };
    assert_eq!(
        closed(&g.sweep(&rooms(ROOM, vec![post]))),
        [id.as_str()],
        "white space ends the id"
    );
}

#[test]
fn post_at_exactly_since_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let post = RoomPost {
        at_s: SINCE,
        ..answer(&id)
    };
    g.leaves_open(&id, vec![post]);
}

/// The room gives it all the same, as one read from a second further back would.
#[test]
fn post_before_since_clears_nothing() {
    struct Everything(Vec<RoomPost>);
    impl RoomPosts for Everything {
        fn posts_since(&self, _: &str, _: i64) -> anyhow::Result<Vec<RoomPost>> {
            Ok(self.0.clone())
        }
    }
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let post = RoomPost {
        at_s: SINCE - 1,
        ..answer(&id)
    };
    let swept = g.sweep(&Everything(vec![post]));
    assert!(swept.closes.is_empty(), "{:?}", swept.closes);
    assert_eq!(g.state(&id), "locked");
}

/// Two nodes wait in one room, the second from later on: each is judged by its own time.
#[test]
fn a_post_between_two_waits_clears_the_first_alone() {
    let mut g = graph();
    let first = g.waiting("choose the cover");
    let second = step(&mut g.work, "noor", "choose the paper");
    let at = version(g.conn(), &second);
    verbs::wait_for(&mut g.work, me(), NOW + 5_000, &second, at, ROOM, "noor").unwrap();
    let both = RoomPost {
        text: format!(
            "{}\n{}",
            verbs::answer_line(&first),
            verbs::answer_line(&second)
        ),
        at_s: SINCE + 3,
        ..answer(&first)
    };
    let swept = g.sweep(&rooms(ROOM, vec![both]));
    assert_eq!(closed(&swept), [first.as_str()]);
    assert_eq!(g.state(&second), "locked");
}

#[test]
fn post_naming_no_node_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    for text in ["Print it as it is.", "answered", "answered work:"] {
        let post = RoomPost {
            text: text.into(),
            ..answer(&id)
        };
        g.leaves_open(&id, vec![post]);
    }
}

#[test]
fn post_naming_another_node_clears_nothing() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let other = step(&mut g.work, "noor", "choose the paper");
    g.leaves_open(&id, vec![answer(&other)]);
    assert_eq!(g.state(&other), "locked", "it waits for no answer");
}

#[test]
fn second_node_waiting_on_same_reviewer_stays_open() {
    let mut g = graph();
    let first = g.waiting("choose the cover");
    let second = g.waiting("choose the paper");
    let swept = g.sweep(&rooms(ROOM, vec![answer(&first)]));
    assert_eq!(closed(&swept), [first.as_str()]);
    assert_eq!(g.state(&second), "locked");
    let left: Vec<String> = g.open("noor").nodes.into_iter().map(|n| n.id).collect();
    assert_eq!(left, [second]);
}

/// Another computer's post can come after a sweep has read past its time.
#[test]
fn post_synced_late_with_an_old_time_is_seen() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let newer = RoomPost {
        uuid: "p2".into(),
        text: "Has anyone seen the paper?".into(),
        at_s: SINCE + 40,
        ..answer(&id)
    };
    g.leaves_open(&id, vec![newer.clone()]);
    let swept = g.sweep(&rooms(ROOM, vec![answer(&id), newer]));
    assert_eq!(closed(&swept), [id.as_str()]);
}

/// The asker watches the room an answer addressed to them is copied into.
#[test]
fn a_copy_is_named_by_the_post_it_copies() {
    let mut g = graph();
    let id = step(&mut g.work, "noor", "choose the cover");
    await_in(&mut g.work, &id, "lane-sam");
    let copy = RoomPost {
        uuid: "p2".into(),
        copy_of: Some("p1".into()),
        ..answer(&id)
    };
    let swept = g.sweep(&rooms("lane-sam", vec![copy]));
    assert_eq!(closed(&swept), [id.as_str()]);
    assert_eq!(g.closed_by(&id).unwrap().0, "room:p1");
}

#[test]
fn queued_node_with_a_clears_row_is_refused_and_the_next_node_still_closes() {
    let mut g = graph();
    let queued = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "choose the cover",
        None,
        None,
        Claim::default(),
    )
    .unwrap()
    .node;
    g.conn()
        .execute(
            "INSERT INTO work_clears(node, room, author, since) VALUES (?1, ?2, 'noor', ?3)",
            (&queued, ROOM, SINCE),
        )
        .unwrap();
    let next = g.waiting("choose the paper");
    let posts = vec![answer(&queued), answer(&next)];
    let swept = g.sweep(&rooms(ROOM, posts));
    let tried: Vec<&str> = swept.closes.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        tried,
        [queued.as_str(), next.as_str()],
        "the refused one first"
    );
    let said = refused(&swept, &queued);
    assert!(said.contains(&format!("{queued} is queued")), "{said}");
    assert_eq!(g.state(&queued), "queued");
    assert_eq!(g.state(&next), "done");
}

#[test]
fn an_answer_for_a_node_with_an_open_blocker_closes_it_only_after_the_blocker_closes() {
    let mut g = graph();
    let paper = step(&mut g.work, "sam", "choose the paper");
    let cover = step(&mut g.work, "noor", "choose the cover");
    let at = version(g.conn(), &paper);
    verbs::link(&mut g.work, me(), NOW, &paper, at, "blocks", &cover).unwrap();
    await_in(&mut g.work, &cover, ROOM);
    let posts = rooms(ROOM, vec![answer(&cover)]);
    let said = refused(&g.sweep(&posts), &cover);
    assert!(said.contains(&paper), "{said}");
    assert_eq!(g.state(&cover), "locked");
    finish(&mut g.work, &paper, "adapter:shop:7");
    assert_eq!(closed(&g.sweep(&posts)), [cover.as_str()]);
    assert_eq!(g.state(&cover), "done");
}

#[test]
fn sweeping_twice_closes_once() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let posts = rooms(ROOM, vec![answer(&id)]);
    assert_eq!(closed(&g.sweep(&posts)), [id.as_str()]);
    let (batches, reads) = (g.batches(), posts.reads.get());
    assert!(g.sweep(&posts).closes.is_empty());
    assert_eq!(g.batches(), batches);
    assert_eq!(
        posts.reads.get(),
        reads,
        "no room is read while nothing waits"
    );
}

#[test]
fn two_answers_close_with_the_earliest() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let at = |uuid: &str, at_s| RoomPost {
        uuid: uuid.into(),
        at_s,
        ..answer(&id)
    };
    let posts = vec![
        at("p1", SINCE + 9),
        at("p3", SINCE + 2),
        at("p2", SINCE + 2),
    ];
    assert_eq!(closed(&g.sweep(&rooms(ROOM, posts))), [id.as_str()]);
    assert_eq!(g.closed_by(&id).unwrap().0, "room:p2");
}

/// The person did answer, so an agent's earlier post under their name is not what closes it.
#[test]
fn an_answer_typed_at_a_terminal_is_chosen_over_an_earlier_one_of_an_agent() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let agents = RoomPost {
        uuid: "p1".into(),
        at_s: SINCE + 1,
        at_terminal: false,
        ..answer(&id)
    };
    let typed = RoomPost {
        uuid: "p2".into(),
        at_s: SINCE + 2,
        ..answer(&id)
    };
    assert_eq!(
        closed(&g.sweep(&rooms(ROOM, vec![agents, typed]))),
        [id.as_str()]
    );
    assert_eq!(g.closed_by(&id).unwrap().0, "room:p2");
}

#[test]
fn a_swept_close_writes_its_move_in_milliseconds() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    g.sweep(&rooms(ROOM, vec![answer(&id)]));
    assert_eq!(g.closed_by(&id).unwrap().1, LATER);
}

/// The answer is there, and the node was blocked after the sweep had read what waits.
#[test]
fn a_block_made_while_the_room_is_read_is_not_closed() {
    struct Blocks {
        work: RefCell<Work>,
        id: String,
        decision: String,
    }
    impl RoomPosts for Blocks {
        fn posts_since(&self, _: &str, _: i64) -> anyhow::Result<Vec<RoomPost>> {
            block_on(&mut self.work.borrow_mut(), &self.id, &self.decision);
            Ok(vec![answer(&self.id)])
        }
    }
    let mut g = graph();
    let id = step(&mut g.work, "sam", "print the menu");
    let decision = step(&mut g.work, "noor", "choose the cover");
    let at = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, at, Claim::default()).unwrap();
    await_in(&mut g.work, &id, ROOM);
    let meanwhile = Blocks {
        work: RefCell::new(open(g.data.as_ref().unwrap().path())),
        id: id.clone(),
        decision,
    };
    let swept = g.sweep(&meanwhile);
    let [(node, Err(WriteError::Stale { .. }))] = swept.closes.as_slice() else {
        panic!("{:?}", swept.closes);
    };
    assert_eq!(*node, id);
    assert_eq!(g.state(&id), "blocked");
}

#[test]
fn undone_event_close_is_not_closed_again_by_the_sweep() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let posts = rooms(ROOM, vec![answer(&id)]);
    let swept = g.sweep(&posts);
    let batch = swept.closes[0].1.as_ref().unwrap().batch.clone();
    verbs::undo(&mut g.work, Writer::Person, LATER, &batch).unwrap();
    g.leaves_open(&id, vec![answer(&id)]);
    // Waited for anew, only a post made after that counts.
    let at = version(g.conn(), &id);
    verbs::wait_for(&mut g.work, me(), LATER, &id, at, ROOM, "noor").unwrap();
    g.leaves_open(&id, vec![answer(&id)]);
}

/// It is no room with no answer, and the nodes that wait in another still close.
#[test]
fn an_unreadable_room_is_reported() {
    struct OneShut(Rooms);
    impl RoomPosts for OneShut {
        fn posts_since(&self, room: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>> {
            anyhow::ensure!(room != "bakery", "the folder is shut");
            self.0.posts_since(room, since_s)
        }
    }
    let mut g = graph();
    let shut: Vec<String> = ["choose the flour", "choose the oven"]
        .map(|title| {
            let id = step(&mut g.work, "noor", title);
            await_in(&mut g.work, &id, "bakery");
            id
        })
        .into();
    let id = g.waiting("choose the cover");
    let swept = g.sweep(&OneShut(rooms(ROOM, vec![answer(&id)])));
    let [(room, why)] = swept.unread.as_slice() else {
        panic!("{:?}", swept.unread);
    };
    assert_eq!(
        (room.as_str(), why.to_string().as_str()),
        ("bakery", "the folder is shut")
    );
    assert_eq!(g.state(&id), "done");
    for id in shut {
        assert_eq!(g.state(&id), "locked");
    }
}

#[test]
fn a_closed_decision_gives_back_the_nudge_it_was_waiting_with() {
    let mut g = graph();
    let id = step(&mut g.work, "sam", "print the menu");
    let at = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, at, Claim::default()).unwrap();
    let decision = g.waiting("choose the cover");
    block_on(&mut g.work, &id, &decision);
    let at = version(g.conn(), &id);
    brain_work::set_follow_up_post(&g.work, &id, at, "held-1").unwrap();
    let swept = g.sweep(&rooms(ROOM, vec![answer(&decision)]));
    let close = swept.closes[0].1.as_ref().unwrap();
    assert_eq!(close.cancel_follow_ups, ["held-1"]);
    assert_eq!(g.state(&id), "active");
}

// The daemon's own sweep, over posts in a vault. It looks every 100 ms here, and every absence
// waits for a witness first.

/// When posts are made, two seconds after `SINCE`, and the daemon's own time.
const POSTED: &str = "2026-01-05T08:00:02Z";
const DAEMON: &str = "2026-01-05T08:01:00Z";
const TEST_EMBEDDER: (&str, &str) = ("BRAIN_TEST_EMBEDDER", "1");
const EVERY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100");

/// brain set up and indexed once, with the work a daemon's start makes.
fn home() -> Home {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    h
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

fn graph_of(h: &Home) -> Graph {
    Graph {
        work: open(&data(h)),
        data: None,
    }
}

/// Posts `text` as `author` at `POSTED`; the post's id.
fn post(h: &Home, room: &str, author: &str, text: &str) -> String {
    let said = h.run(&[
        "--now", POSTED, "room", "post", "--room", room, "--as", author, text,
    ]);
    let rel = said.lines().next().unwrap();
    let text = fs::read_to_string(h.vault.path().join(rel)).unwrap();
    let id = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    id.to_string()
}

fn answer_in(h: &Home, room: &str, id: &str) -> String {
    let text = format!("Print it as it is.\n{}", verbs::answer_line(id));
    post(h, room, "noor", &text)
}

fn wait_done(g: &mut Graph, id: &str, d: &Daemon) {
    let g = RefCell::new(g);
    until(
        &format!("{id} done"),
        || g.borrow_mut().state(id) == "done",
        || d.stderr(),
    );
}

/// Two nodes in a room of their own are answered and closed in turn, so a sweep that began after
/// this call is over, and what it had to say is said.
fn witness(h: &Home, g: &mut Graph, d: &Daemon) {
    for n in ["first", "second"] {
        let id = step(&mut g.work, "noor", n);
        await_in(&mut g.work, &id, "witness");
        answer_in(h, "witness", &id);
        wait_done(g, &id, d);
    }
}

fn said(d: &Daemon, what: &str) -> usize {
    d.stderr().lines().filter(|l| l.contains(what)).count()
}

#[test]
fn daemon_tick_closes_node_on_matching_post() {
    let h = home();
    let mut g = graph_of(&h);
    let id = g.waiting("choose the cover");
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let answer = answer_in(&h, ROOM, &id);
    wait_done(&mut g, &id, &d);
    let by = (format!("room:{answer}"), (SINCE + 60) * 1000);
    assert_eq!(g.closed_by(&id), Some(by));
}

/// Sam asked from their own lane, so the answer Noor posts where they read is copied there.
#[test]
fn an_answer_copied_into_the_watched_room_closes_it() {
    let h = home();
    post(&h, "lane-sam", "bo", "hello");
    h.run(&[
        "--now", POSTED, "room", "new", "--room", "lane-sam", "--as", "sam",
    ]);
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "noor", "choose the cover");
    await_in(&mut g.work, &id, "lane-sam");
    let text = format!("For sam: print it as it is.\n{}", verbs::answer_line(&id));
    let answer = post(&h, "lane-noor", "noor", &text);
    let copies: Vec<String> = fs::read_dir(h.vault.path().join("rooms/lane-sam"))
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .collect();
    assert!(
        copies
            .iter()
            .any(|t| t.contains(&format!("copy_of: {answer}"))),
        "{copies:?}"
    );
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    wait_done(&mut g, &id, &d);
    assert_eq!(g.closed_by(&id).unwrap().0, format!("room:{answer}"));
}

#[test]
fn an_unreadable_room_is_logged_once() {
    let h = home();
    let mut g = graph_of(&h);
    let id = g.waiting("choose the cover");
    h.put("rooms/review", "a file, not a room\n");
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let shut = || said(&d, "answers: room review: ");
    until("the room said", || shut() > 0, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(shut(), 1, "{}", d.stderr());
    // Read again, it is said anew when it shuts again.
    let file = h.vault.path().join("rooms/review");
    fs::remove_file(&file).unwrap();
    witness(&h, &mut g, &d);
    h.put("rooms/review", "a file, not a room\n");
    until("the room said again", || shut() > 1, || d.stderr());
    fs::remove_file(&file).unwrap();
    answer_in(&h, ROOM, &id);
    wait_done(&mut g, &id, &d);
    assert_eq!(shut(), 2, "{}", d.stderr());
}

#[test]
fn an_unreadable_post_is_logged_once_and_the_others_still_count() {
    let h = home();
    let mut g = graph_of(&h);
    let id = g.waiting("choose the cover");
    let bad = h.vault.path().join("rooms/review/20260105T080001Z-bad.md");
    fs::create_dir_all(bad.parent().unwrap()).unwrap();
    fs::write(&bad, b"\xff\xfe\xff").unwrap();
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let shut = || said(&d, "answers: rooms/review/20260105T080001Z-bad.md: ");
    until("the post said", || shut() > 0, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(shut(), 1, "{}", d.stderr());
    answer_in(&h, ROOM, &id);
    wait_done(&mut g, &id, &d);
}

#[test]
fn a_refused_close_is_logged_once_until_its_node_changes_state() {
    let h = home();
    let mut g = graph_of(&h);
    let paper = step(&mut g.work, "sam", "choose the paper");
    let cover = step(&mut g.work, "noor", "choose the cover");
    let at = version(g.conn(), &paper);
    verbs::link(&mut g.work, me(), NOW, &paper, at, "serves", &cover).unwrap();
    await_in(&mut g.work, &cover, ROOM);
    answer_in(&h, ROOM, &cover);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let refusals = || said(&d, &format!("answers: {cover} stays open: "));
    until("the refusal said", || refusals() > 0, || d.stderr());
    // A change that leaves the state is no reason to say it again.
    let menu = step(&mut g.work, "sam", "print the menu");
    let at = version(g.conn(), &cover);
    verbs::link(&mut g.work, me(), NOW, &cover, at, "serves", &menu).unwrap();
    witness(&h, &mut g, &d);
    assert_eq!(refusals(), 1, "{}", d.stderr());
    let at = version(g.conn(), &cover);
    verbs::start(&mut g.work, me(), NOW, &cover, at, Claim::default()).unwrap();
    until("it said again", || refusals() > 1, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(refusals(), 2, "{}", d.stderr());
    finish(&mut g.work, &paper, "adapter:shop:7");
    wait_done(&mut g, &cover, &d);
}

/// The answer releases the step, and what would have asked again about it is taken back.
#[test]
fn an_answer_cancels_the_nudge_of_the_step_it_releases() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "sam", "print the menu");
    let at = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, at, Claim::default()).unwrap();
    let decision = g.waiting("choose the cover");
    block_on(&mut g.work, &id, &decision);
    let held = "01a29660-0000-7000-8000-000000000000";
    let file = data(&h).join("room-scheduled").join(format!("{held}.json"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    // Only its name is asked for: one that cannot be read is taken back too.
    fs::write(&file, "{}").unwrap();
    let at = version(g.conn(), &id);
    brain_work::set_follow_up_post(&g.work, &id, at, held).unwrap();
    answer_in(&h, ROOM, &decision);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    until("the nudge gone", || !file.exists(), || d.stderr());
    assert_eq!(g.state(&decision), "done");
    assert_eq!(g.state(&id), "active");
}

// The read tool.

/// `count` open nodes of Sam's that grow when escaped, one served by all the others; its id.
pub(crate) fn flood_work(h: &Home, count: usize) -> String {
    Work::make_in(&data(h), jiff::Timestamp::UNIX_EPOCH).unwrap();
    let mut g = graph_of(h);
    let long = "&".repeat(9_000);
    let claim = Claim {
        owner: Some("sam"),
        target: Some(&long),
        done_check: Some(&long),
        ..Claim::default()
    };
    let mut add = || {
        verbs::add(&mut g.work, me(), NOW, &long, None, None, claim)
            .unwrap()
            .node
    };
    let top = add();
    let parts: Vec<String> = (1..count).map(|_| add()).collect();
    for part in parts {
        let at = version(g.conn(), &part);
        verbs::link(&mut g.work, me(), NOW, &part, at, "serves", &top).unwrap();
    }
    top
}

#[test]
fn work_tool_says_what_a_node_holds() {
    let h = home();
    let mut g = graph_of(&h);
    let menu = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "the menu",
        None,
        Some(NOW),
        Claim::default(),
    )
    .unwrap()
    .node;
    let id = step(&mut g.work, "sam", "print <b>it</b>");
    let at = version(g.conn(), &id);
    verbs::link(&mut g.work, me(), NOW, &id, at, "serves", &menu).unwrap();
    let at = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, at, Claim::default()).unwrap();
    let decision = g.waiting("choose the cover");
    block_on(&mut g.work, &id, &decision);
    let (at, on) = (version(g.conn(), &id), version(g.conn(), &decision));

    let mut m = Mcp::start(&h);
    let (sams, err) = m.text("work", json!({"action": "open", "owner": "sam"}));
    assert!(!err, "{sams}");
    let node = format!(
        "<node id=\"{id}\" version=\"{at}\" state=\"blocked\" owner=\"sam\" \
         last_moved=\"2026-01-05T08:00:00Z\" past_date=\"true\" blocked_on=\"owner_decision\" \
         blocker=\"{decision}\" blocker_state=\"locked\" \
         follow_up=\"2026-01-06T08:01:00Z, not scheduled, past due\">\
         print &lt;b&gt;it&lt;/b&gt;</node>"
    );
    assert_eq!(
        sams,
        format!("1 open, oldest last moved 2026-01-05T08:00:00Z:\n{node}")
    );

    let (all, _) = m.text("work", json!({"action": "open"}));
    assert!(all.starts_with("3 open, "), "{all}");
    let waits = format!(
        "<node id=\"{decision}\" version=\"{on}\" state=\"locked\" owner=\"noor\" \
         last_moved=\"2026-01-05T08:00:00Z\" past_date=\"true\" waits_for=\"the &lt;printer&gt; proof\" \
         waits_on=\"noor\" in_room=\"review\">\
         choose the cover</node>"
    );
    assert!(all.contains(&waits), "{all}");

    let (shown, err) = m.text("work", json!({"action": "show", "node": id}));
    assert!(!err, "{shown}");
    assert!(
        shown.starts_with(&node[..node.find('>').unwrap()]),
        "{shown}"
    );
    let lines: Vec<&str> = shown.strip_suffix("</node>").unwrap().lines().collect();
    for line in [
        "tier: brief",
        "target: the bakery menu",
        "target date: 2026-01-06T08:00:00Z",
        "done when: the menu is printed",
        &format!("blocked by {decision}, locked: choose the cover"),
        &format!("serves {menu}, queued: the menu"),
        &format!("part of {menu}, queued: the menu"),
    ] {
        assert!(lines.contains(&line), "{line}: {shown}");
    }

    let (none, err) = m.text("work", json!({"action": "open", "owner": "bo"}));
    assert_eq!((none.as_str(), err), ("Nothing is open with bo.", false));
    let (gone, err) = m.text("work", json!({"action": "show", "node": "nobody"}));
    assert_eq!((gone.as_str(), err), ("there is no node nobody", true));
    let (_, err) = m.text("work", json!({"action": "show"}));
    assert!(err);
    let (said, err) = m.text("work", json!({"action": "drop", "node": id}));
    assert_eq!(
        (said.as_str(), err),
        ("drop is not an action: open or show", true)
    );
}

#[test]
fn work_tool_cut_reply_still_says_how_many_are_open() {
    let h = home();
    flood_work(&h, 100);
    let mut m = Mcp::start(&h);
    let (said, err) = m.text("work", json!({"action": "open", "owner": "sam"}));
    assert!(!err, "{said}");
    assert!(said.starts_with("100 open, "), "{said}");
    let shown = said.matches("</node>").count();
    assert!(shown > 0 && shown < 100, "{shown}");
    let last = said.lines().last().unwrap();
    assert_eq!(last, format!("{} more not shown.", 100 - shown));
}

/// A hand-written post with no id names no evidence, so it closes nothing and hides no later answer.
#[test]
fn an_answer_with_no_id_is_passed_over_for_one_that_has_one() {
    let mut g = graph();
    let id = g.waiting("choose the cover");
    let unnamed = RoomPost {
        uuid: String::new(),
        ..answer(&id)
    };
    g.leaves_open(&id, vec![unnamed.clone()]);
    let swept = g.sweep(&rooms(ROOM, vec![unnamed, answer(&id)]));
    assert_eq!(closed(&swept), [id.as_str()]);
    assert_eq!(g.closed_by(&id).unwrap().0, "room:p1");
}

/// The graph is a table any writer of it can fill, so the room it names is checked before a read.
#[test]
fn a_waited_room_that_is_no_room_name_is_not_read() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "noor", "choose the cover");
    await_in(&mut g.work, &id, "../inbox");
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    until(
        "the room refused",
        || said(&d, "answers: room ../inbox: ") > 0,
        || d.stderr(),
    );
}

/// The evidence is the answer's id, which a hand-written post words as it likes: the daemon asks the
/// same list the commands do.
#[test]
fn the_daemon_closes_nothing_with_a_listed_name() {
    let h = home();
    let mut g = graph_of(&h);
    let id = g.waiting("choose the cover");
    let list = h.home.path().join("names.txt");
    fs::write(&list, "Zorblat Widgets\n").unwrap();
    let guard = format!(
        "guarded = ['elsewhere']\nnames_lists = ['{}']\n",
        list.display()
    );
    fs::write(h.home.path().join("config/rooms-guard.toml"), guard).unwrap();
    h.put(
        "rooms/review/20260105T080001Z-a.md",
        &format!(
            "---\nid: zorblat-widgets\nauthor: noor\n---\n{}\n",
            verbs::answer_line(&id)
        ),
    );
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let refused = || {
        said(
            &d,
            &format!("answers: {id} stays open: refused: names a client in"),
        )
    };
    until("the refusal said", || refused() > 0, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(refused(), 1, "{}", d.stderr());
    assert!(!d.stderr().to_lowercase().contains("zorblat"));
    assert_eq!(g.state(&id), "locked");
}

/// The answer came and the nudge fell due while no daemon ran. The first look settles the node before
/// it posts anything, so nothing already answered is asked again.
#[test]
fn an_answer_found_at_start_takes_back_a_nudge_already_due() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "sam", "print the menu");
    let v = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, v, Claim::default()).unwrap();
    let decision = g.waiting("choose the cover");
    let v = version(g.conn(), &id).to_string();
    // Due half a minute before the daemon starts.
    let mut args = vec!["--now", POSTED, "work", "block", &id, "--version", &v];
    args.extend(["--class", "owner_decision", "--by", &decision]);
    args.extend([
        "--follow-up",
        "2026-01-05T08:00:30Z",
        "--follow-up-room",
        ROOM,
    ]);
    h.run(&args);
    let held = || {
        fs::read_dir(data(&h).join("room-scheduled"))
            .unwrap()
            .count()
    };
    assert_eq!(held(), 1);
    answer_in(&h, ROOM, &decision);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    wait_done(&mut g, &decision, &d);
    until("the nudge taken back", || held() == 0, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(g.state(&id), "active");
    let posts = fs::read_dir(h.vault.path().join("rooms").join(ROOM)).unwrap();
    let asked = posts
        .map(|p| fs::read_to_string(p.unwrap().path()).unwrap())
        .filter(|p| p.contains("ask again about"))
        .count();
    assert_eq!(asked, 0, "{}", d.stderr());
}

/// Neither the answered node nor the one it sets going is kept from moving by a name in their words
/// that was listed after they were written.
#[test]
fn the_daemon_closes_an_answered_node_whose_words_were_listed_since() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "sam", "print the Zorblat Widgets menu");
    let v = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, v, Claim::default()).unwrap();
    let decision = g.waiting("choose the Zorblat Widgets cover");
    block_on(&mut g.work, &id, &decision);
    let list = h.home.path().join("names.txt");
    fs::write(&list, "Zorblat Widgets\n").unwrap();
    let guard = format!(
        "guarded = ['elsewhere']\nnames_lists = ['{}']\n",
        list.display()
    );
    fs::write(h.home.path().join("config/rooms-guard.toml"), guard).unwrap();
    answer_in(&h, ROOM, &decision);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    wait_done(&mut g, &decision, &d);
    assert_eq!(g.state(&id), "active");
}

/// brain's own record is there, so waiting would not help, and the reply must not say it would.
#[test]
fn work_tool_with_no_graph_says_to_start_brain_again() {
    let h = home();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data(&h).join(format!("{}{end}", brain_work::FILE)));
    }
    let mut m = Mcp::start(&h);
    for args in [
        json!({"action": "open"}),
        json!({"action": "show", "node": "x"}),
    ] {
        let (said, err) = m.text("work", args);
        assert!(err, "{said}");
        assert!(said.contains("stop it and start it again"), "{said}");
        assert!(!said.contains("updating"), "{said}");
    }
}

#[test]
fn a_close_refused_for_another_reason_is_logged_again() {
    let h = home();
    let mut g = graph_of(&h);
    let cover = g.waiting("choose the cover");
    let lead_in = |g: &mut Graph, title: &str| {
        let id = step(&mut g.work, "sam", title);
        let at = version(g.conn(), &id);
        verbs::link(&mut g.work, me(), NOW, &id, at, "serves", &cover).unwrap();
        id
    };
    let paper = lead_in(&mut g, "choose the paper");
    answer_in(&h, ROOM, &cover);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let refusals = || said(&d, &format!("answers: {cover} stays open: "));
    until("the refusal said", || refusals() > 0, || d.stderr());
    let ink = lead_in(&mut g, "choose the ink");
    until("the new reason said", || refusals() > 1, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(refusals(), 2, "{}", d.stderr());
    assert_eq!(said(&d, &ink), 1, "{}", d.stderr());
    assert_eq!(said(&d, &paper), 2, "{}", d.stderr());
}

/// A close or a block cut short leaves a post held that no node is waiting for.
#[test]
fn a_follow_up_no_node_waits_for_is_not_posted() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "sam", "print the menu");
    let v = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, v, Claim::default()).unwrap();
    let v = version(g.conn(), &id).to_string();
    let mut args = vec!["--now", POSTED, "work", "block", &id, "--version", &v];
    args.extend(["--class", "tooling_ci", "--by", "red"]);
    args.extend([
        "--follow-up",
        "2026-01-05T08:00:30Z",
        "--follow-up-room",
        ROOM,
    ]);
    h.run(&args);
    // As the daemon or the command leaves it when killed before it takes the post back.
    let v = version(g.conn(), &id);
    verbs::unblock(&mut g.work, me(), NOW, &id, v).unwrap();
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let why = "no blocked node waits for it";
    until("why it is held", || said(&d, why) > 0, || d.stderr());
    witness(&h, &mut g, &d);
    assert_eq!(said(&d, why), 1, "{}", d.stderr());
    assert!(!h.vault.path().join("rooms").join(ROOM).exists());
    assert!(h.run(&["room", "scheduled"]).contains(why));
}

const UNANSWERED: &str = "closed by an agent, not answered by you";

/// A step of Sam's blocked on a decision that Noor's answer in `ROOM` closes; the step, then the
/// decision.
fn blocked_on_noor(g: &mut Graph) -> (String, String) {
    let id = step(&mut g.work, "sam", "print the menu");
    let at = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, at, Claim::default()).unwrap();
    let decision = g.waiting("choose the cover");
    block_on(&mut g.work, &id, &decision);
    (id, decision)
}

/// What the work tool shows of `id`.
fn shown(h: &Home, id: &str) -> String {
    let (said, err) = Mcp::start(h).text("work", json!({"action": "show", "node": id}));
    assert!(!err, "{said}");
    said
}

#[test]
fn a_decision_closed_by_a_post_over_mcp_reads_as_an_agents_close() {
    let h = home();
    let mut g = graph_of(&h);
    let (id, decision) = blocked_on_noor(&mut g);
    let mut m = Mcp::spawn(&h, &[], &["--now", POSTED]);
    let (said, err) = m.text(
        "room_post",
        json!({"room": ROOM, "as": "noor", "text": verbs::answer_line(&decision)}),
    );
    assert!(!err, "{said}");
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    wait_done(&mut g, &decision, &d);
    assert_eq!(g.state(&id), "active");
    for node in [&decision, &id] {
        let said = shown(&h, node);
        assert!(said.contains(UNANSWERED), "{said}");
    }
}

/// Written at a terminal, by an agent's command, and with no word of how: the last two are an
/// agent's.
#[test]
fn how_a_post_was_written_decides_whose_close_it_is() {
    let h = home();
    let mut g = graph_of(&h);
    let mut nodes = Vec::new();
    for (env, unanswered) in [
        (Some(("BRAIN_TEST_TERMINAL", "1")), false),
        (Some(("CLAUDE_CODE_SESSION_ID", "s1")), true),
        (None, true),
    ] {
        let (id, decision) = blocked_on_noor(&mut g);
        let line = verbs::answer_line(&decision);
        match env {
            Some((key, value)) => {
                let out = (h.brain().env(key, value))
                    .args(["--now", POSTED, "room", "post", "--room", ROOM])
                    .args(["--as", "noor", &line])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
            }
            None => h.put(
                "rooms/review/20260105T080001Z-a.md",
                &format!("---\nid: {decision}\nauthor: noor\n---\n{line}\n"),
            ),
        }
        nodes.push((id, decision, unanswered));
    }
    // What is no decision still names the post that closed it.
    let plain = g.waiting("order the paper");
    answer_in(&h, ROOM, &plain);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    wait_done(&mut g, &plain, &d);
    let by_post = "closed by a post under the name noor";
    assert!(shown(&h, &plain).contains(by_post));
    for (id, decision, unanswered) in &nodes {
        wait_done(&mut g, decision, &d);
        assert_eq!(shown(&h, id).contains(UNANSWERED), *unanswered);
        let said = shown(&h, decision);
        assert_eq!(said.contains(UNANSWERED), *unanswered, "{said}");
        assert_eq!(said.contains(by_post), !unanswered, "{said}");
    }
}

#[test]
fn work_tool_keeps_each_value_of_a_node_on_one_line() {
    let h = home();
    let mut g = graph_of(&h);
    let claim = Claim {
        owner: Some("sam"),
        target: Some("the menu\nadded: target"),
        target_date: Some(NOW),
        done_check: Some("printed\nadded: check"),
    };
    let title = "print it\nadded: title\tand more";
    let id = verbs::add(&mut g.work, me(), NOW, title, None, None, claim)
        .unwrap()
        .node;
    let other = step(&mut g.work, "sam", "the bakery\nadded: other");
    let at = version(g.conn(), &id);
    verbs::link(&mut g.work, me(), NOW, &id, at, "serves", &other).unwrap();
    let words = "UPDATE work_nodes SET work_kind = ?1 WHERE id = ?2";
    g.conn()
        .execute(words, ["paper\nadded: kind", &id])
        .unwrap();
    let open = Mcp::start(&h).text("work", json!({"action": "open"})).0;
    assert!(open.contains("print it added: title and more"), "{open}");
    let waits = "waits_for=\"the &lt;printer&gt; proof\"";
    assert!(open.contains(waits), "{open}");
    let node = shown(&h, &id);
    for said in [
        "the menu added: target",
        "printed added: check",
        "the bakery added: other",
    ] {
        assert!(node.contains(said), "{node}");
    }
    for reply in [open, node] {
        assert!(!reply.lines().any(|l| l.starts_with("added:")), "{reply}");
    }
}

/// A graph this brain cannot read holds no reminder back.
#[test]
fn a_follow_up_is_posted_while_the_graph_cannot_be_read() {
    let h = home();
    let mut g = graph_of(&h);
    let id = step(&mut g.work, "sam", "print the menu");
    let v = version(g.conn(), &id);
    verbs::start(&mut g.work, me(), NOW, &id, v, Claim::default()).unwrap();
    let v = version(g.conn(), &id).to_string();
    let mut args = vec!["--now", POSTED, "work", "block", &id, "--version", &v];
    args.extend(["--class", "tooling_ci", "--by", "red"]);
    args.extend([
        "--follow-up",
        "2026-01-05T08:00:30Z",
        "--follow-up-room",
        ROOM,
    ]);
    h.run(&args);
    let newer = "UPDATE meta SET value = '99' WHERE key = 'schema_version'";
    g.conn().execute(newer, []).unwrap();
    let d = Daemon::start_at(&h, DAEMON, &[EVERY, TEST_EMBEDDER]);
    let room = h.vault.path().join("rooms").join(ROOM);
    until("the post", || room.exists(), || d.stderr());
}

/// A tag attribute is cut to a title's length, so the wait has a line of its own too.
#[test]
fn show_says_the_whole_of_a_long_wait() {
    let h = home();
    let mut g = graph_of(&h);
    let claim = Claim {
        owner: Some("sam"),
        target: Some("the bakery menu"),
        done_check: Some("the menu is printed"),
        ..Claim::default()
    };
    let id = verbs::add(&mut g.work, me(), NOW, "print the menu", None, None, claim)
        .unwrap()
        .node;
    let wait = format!("{}the last word", "a proof from the printer, ".repeat(12));
    let at = version(g.conn(), &id);
    verbs::lock(&mut g.work, me(), NOW, &id, at, Claim::default(), &wait).unwrap();
    let said = shown(&h, &id);
    assert!(said.contains(&format!("\nwaits for: {wait}")), "{said}");
}
