use brain_whatsapp_wire::proto::{ConnState, Event};
use brain_whatsapp_wire::spool::Spool;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn ev(n: u32) -> Event {
    Event::State {
        state: ConnState::Syncing { progress: Some(n) },
    }
}

fn seqs(s: &Spool) -> Vec<u64> {
    s.pending().iter().map(|e| e.seq).collect()
}

/// What a fresh open finds on disk.
fn on_disk(p: &Path) -> Vec<u64> {
    seqs(&Spool::open(p).unwrap())
}

fn progress(s: &Spool) -> Vec<u32> {
    s.pending()
        .into_iter()
        .map(|e| match e.event {
            Event::State {
                state: ConnState::Syncing { progress: Some(n) },
            } => n,
            _ => panic!("not a fixture event"),
        })
        .collect()
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn spool_numbers_events_in_one_sequence_across_restarts() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("whatsapp.spool");
    let mut s = Spool::open(&p).unwrap();
    let a = s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    assert_eq!(a.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    drop(s);
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(4), ev(5)]).unwrap();
    assert_eq!(seqs(&s), [1, 2, 3, 4, 5]);
    assert_eq!(progress(&s), [1, 2, 3, 4, 5]);
}

#[test]
fn ack_drops_lines_at_or_below_and_keeps_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.ack(2).unwrap();
    assert_eq!(seqs(&s), [3]);
    assert_eq!(on_disk(&p), [3]);
    s.ack(2).unwrap();
    assert_eq!(seqs(&s), [3], "an old ack drops nothing more");
}

#[test]
fn numbering_survives_an_ack_that_empties_the_spool() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.ack(3).unwrap();
    drop(s);
    let mut s = Spool::open(&p).unwrap();
    assert_eq!(s.append(&[ev(4)]).unwrap()[0].seq, 4);
}

#[test]
fn events_appended_before_a_hello_survive_it() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.ack(3).unwrap();
    drop(s);
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(4), ev(5)]).unwrap();
    s.hello(3).unwrap();
    assert_eq!(seqs(&s), [4, 5]);
    assert_eq!(on_disk(&p), [4, 5]);

    let fresh = d.path().join("fresh");
    let mut s = Spool::open(&fresh).unwrap();
    s.append(&[ev(1), ev(2)]).unwrap();
    s.hello(40).unwrap();
    assert_eq!(seqs(&s), [41, 42]);
    assert_eq!(on_disk(&fresh), [41, 42]);
    assert_eq!(progress(&s), [1, 2], "renumbered in order, none lost");
    assert_eq!(s.append(&[ev(3)]).unwrap()[0].seq, 43);
    drop(s);
    let mut s = Spool::open(&fresh).unwrap();
    assert_eq!(s.append(&[ev(4)]).unwrap()[0].seq, 44);
}

#[test]
fn a_torn_last_line_is_dropped_on_open() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2)]).unwrap();
    drop(s);
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    std::io::Write::write_all(&mut f, b"{\"seq\":3,\"event\":{\"ty").unwrap();
    drop(f);
    let mut s = Spool::open(&p).unwrap();
    assert_eq!(seqs(&s), [1, 2]);
    assert_eq!(s.append(&[ev(3)]).unwrap()[0].seq, 3);
    drop(s);
    assert_eq!(
        on_disk(&p),
        [1, 2, 3],
        "the torn bytes were cut, not glued onto"
    );
}

#[test]
fn a_whole_last_line_missing_its_newline_is_kept_and_mended() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1)]).unwrap();
    drop(s);
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..bytes.len() - 1]).unwrap();
    let mut s = Spool::open(&p).unwrap();
    assert_eq!(seqs(&s), [1]);
    s.append(&[ev(2)]).unwrap();
    drop(s);
    assert_eq!(on_disk(&p), [1, 2]);
}

#[test]
fn a_hello_at_the_highest_number_drops_what_brain_stored() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.hello(3).unwrap();
    assert!(seqs(&s).is_empty(), "brain has stored all three");
    drop(s);
    let mut s = Spool::open(&p).unwrap();
    assert_eq!(s.append(&[ev(4)]).unwrap()[0].seq, 4);
}

#[test]
fn a_line_too_long_is_refused_and_numbers_nothing() {
    use brain_whatsapp_wire::proto::{Body, ChatRef};
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1)]).unwrap();
    let chat = ChatRef {
        jid: "1@lid".into(),
        alt: None,
    };
    let huge = Event::Message {
        chat: chat.clone(),
        id: "m".into(),
        sender: chat,
        from_me: false,
        at_ms: 1,
        push_name: None,
        body: Body::Text {
            text: "x".repeat(brain_whatsapp_wire::line::MAX_LINE),
        },
        history: false,
    };
    let err = s.append(&[ev(2), huge]).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(s.append(&[ev(3)]).unwrap()[0].seq, 2);
    drop(s);
    assert_eq!(on_disk(&p), [1, 2]);
}

#[cfg(unix)]
#[test]
fn an_existing_spool_is_made_private_on_open() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    Spool::open(&p).unwrap().append(&[ev(1)]).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    Spool::open(&p).unwrap();
    assert_eq!(mode(&p), 0o600);
}

#[cfg(unix)]
#[test]
fn the_spool_file_is_private() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1)]).unwrap();
    assert_eq!(mode(&p), 0o600);
    s.ack(1).unwrap();
    assert_eq!(mode(&p), 0o600, "after the rename too");
}

/// A rename is only on disk once its folder is flushed, or a power cut brings the old file back.
#[cfg(unix)]
#[test]
fn an_ack_flushes_the_rewritten_file_and_its_folder() {
    let d = tempfile::tempdir().unwrap();
    let mut s = Spool::open(&d.path().join("s")).unwrap();
    s.append(&[ev(1), ev(2)]).unwrap();
    let before = brain_platform::fs::syncs_on_this_thread();
    s.ack(1).unwrap();
    assert_eq!(brain_platform::fs::syncs_on_this_thread() - before, 2);
}

/// The spool's file with complete line `n` (1 is the head) replaced by bytes that don't read.
fn corrupt_line(p: &Path, n: usize) {
    let text = std::fs::read_to_string(p).unwrap();
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    lines[n] = "not json\n";
    std::fs::write(p, lines.concat()).unwrap();
}

#[test]
fn a_spool_mended_past_a_bad_line_announces_the_loss() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3), ev(4), ev(5)]).unwrap();
    drop(s);
    corrupt_line(&p, 4);
    let mut s = Spool::open(&p).unwrap();
    let pending = s.pending();
    assert_eq!(seqs(&s), [1, 2, 3, 5]);
    assert_eq!(
        pending.last().unwrap().event,
        Event::Lost { since: 4 },
        "lines 4 and 5 are lost, announced as 5"
    );
    assert_eq!(s.append(&[ev(6)]).unwrap()[0].seq, 6);
    drop(s);
    assert_eq!(on_disk(&p), [1, 2, 3, 5, 6], "the mended spool is written");
}

#[test]
fn a_torn_last_line_is_not_a_loss() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2)]).unwrap();
    drop(s);
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    std::io::Write::write_all(&mut f, b"{\"seq\":3,\"ev").unwrap();
    drop(f);
    let s = Spool::open(&p).unwrap();
    assert!(
        s.pending()
            .iter()
            .all(|e| !matches!(e.event, Event::Lost { .. }))
    );
    assert_eq!(seqs(&s), [1, 2]);
}

#[test]
fn hello_below_the_oldest_line_announces_the_loss() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3), ev(4), ev(5), ev(6), ev(7), ev(8)])
        .unwrap();
    s.ack(6).unwrap();
    let replay = s.hello(2).unwrap();
    assert_eq!(replay.iter().map(|e| e.seq).collect::<Vec<_>>(), [6, 7, 8]);
    assert_eq!(replay[0].event, Event::Lost { since: 3 });
    assert_eq!(seqs(&s), [7, 8], "the announcement is sent, not kept");
}

#[test]
fn hello_at_the_oldest_line_replays_without_a_loss() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.ack(1).unwrap();
    let replay = s.hello(1).unwrap();
    assert_eq!(replay.iter().map(|e| e.seq).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(progress(&s), [2, 3]);
    s.ack(3).unwrap();
    assert!(
        s.hello(3).unwrap().is_empty(),
        "nothing pending, nothing lost"
    );
}

#[test]
fn a_spool_whose_oldest_line_is_bad_announces_a_loss_brain_can_pass() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    s.ack(1).unwrap();
    drop(s);
    corrupt_line(&p, 1);
    let mut s = Spool::open(&p).unwrap();
    assert_eq!(
        s.pending(),
        [brain_whatsapp_wire::proto::Envelope {
            seq: 5,
            event: Event::Lost { since: 1 }
        }],
        "lines 2 and 3 are lost; their first number is unknown, so it starts at 1"
    );
    assert_eq!(s.append(&[ev(4)]).unwrap()[0].seq, 6);
}

#[test]
fn a_bad_line_then_a_torn_tail_loses_only_the_whole_lines() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3), ev(4)]).unwrap();
    drop(s);
    corrupt_line(&p, 2);
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    std::io::Write::write_all(&mut f, b"{\"seq\":5,\"ev").unwrap();
    drop(f);
    let s = Spool::open(&p).unwrap();
    assert_eq!(
        s.pending().last().unwrap(),
        &brain_whatsapp_wire::proto::Envelope {
            seq: 4,
            event: Event::Lost { since: 2 }
        },
        "lines 2 to 4 were sent and lost; the torn fifth never was"
    );
}

#[test]
fn a_bad_line_then_a_whole_unended_tail_counts_the_tail() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    drop(s);
    corrupt_line(&p, 2);
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..bytes.len() - 1]).unwrap();
    let s = Spool::open(&p).unwrap();
    assert_eq!(
        s.pending().last().unwrap(),
        &brain_whatsapp_wire::proto::Envelope {
            seq: 3,
            event: Event::Lost { since: 2 }
        },
        "the last line reads, so it was whole and is lost with the rest"
    );
}

#[test]
fn a_lost_line_renumbered_after_a_lost_spool_keeps_its_span() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s");
    let mut s = Spool::open(&p).unwrap();
    s.append(&[ev(1), ev(2), ev(3)]).unwrap();
    drop(s);
    corrupt_line(&p, 2);
    let mut s = Spool::open(&p).unwrap();
    let replay = s.hello(40).unwrap();
    assert_eq!(
        replay.last().unwrap(),
        &brain_whatsapp_wire::proto::Envelope {
            seq: 43,
            event: Event::Lost { since: 42 }
        },
        "the line before the loss moves to 41, and the two lost lines keep two numbers"
    );
}
