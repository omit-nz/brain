//! Removal, rotation and the wipe (Task 14), against the relay's own logic run in process: an
//! owner's computer, a member's computer with a vault, and a folder both are in.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use brain_relay::sql::Sql;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{Then, handle, record_blobs, route};
use brain_seal::{
    ActorKind, Anchor, Canonical, Clear, Device, DeviceSeed, EpochKey, Folder, FolderOp, Held,
    Member, Op, Payload, Position, Proposable, Receipt, Sealed, SignedOp, Team, TeamOp,
    open_payload, seal_payload,
};
use brain_sync::folder::{Here, apply, local_changes};
use brain_sync::remove::{Finding, audit, remove_device, remove_from_folder};
use brain_sync::wipe::{WIPE_LOG, receipt, send_receipt, wipe};
use brain_sync::{Access, Keys, Local, Offline, Pulled, State, SyncError, Transport, pull, push};
use brain_wire::{
    AccessWrite, Commit, Entry, Got, Id, Listed, MOST_BLOB_BYTES, Method, Page, Receipts, Request,
    Response, Right, SIGNATURE_HEADER, SUITE, Stored, TICKET_HEADER, Want, Wire, sign_request,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::sync_log::{asked, deliver};

const ORG: Id = Id([9; 16]);
const FOLDER: Id = Id([7; 16]);
const OWNER: [u8; 16] = [1; 16];
const MEMBER: [u8; 16] = [2; 16];
const MEMBER_DEVICE: Id = Id([2; 16]);

fn now_ms() -> u64 {
    u64::try_from(SystemClock.now().as_millisecond()).unwrap()
}

/// The relay: one database a log and the blobs of R2 in a map. A log named in `down` does not
/// answer, as one whose object is unreachable.
#[derive(Default)]
struct Relay {
    logs: Mutex<HashMap<Id, Connection>>,
    blobs: Mutex<MemoryBlobs>,
    down: Mutex<Option<Id>>,
    /// A log that is not told of a removal from the team.
    untold: Mutex<Option<Id>>,
}

fn reply(status: u16, body: Vec<u8>) -> Response {
    Response { status, body }
}

impl Transport for Relay {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let now = now_ms();
        let route = route(&req).expect("a path of the relay's");
        if *self.down.lock().unwrap() == Some(route.log) {
            return Err(Offline);
        }
        let mut logs = self.logs.lock().unwrap();
        for log in [ORG, route.log] {
            logs.entry(log)
                .or_insert_with(|| Connection::open_in_memory().unwrap());
        }
        let team = asked(&logs, now, &req);
        let conn = &logs[&route.log];
        let db: &dyn Sql = &SqliteSql(conn);
        conn.execute_batch("BEGIN").unwrap();
        let answer = match handle(db, now, &route, &req, team.as_ref()).unwrap() {
            Then::Reply(response) => response,
            Then::PutBlobs(put) => {
                let mut blobs = self.blobs.lock().unwrap();
                let hashes: Vec<[u8; 32]> = put.iter().map(|b| b.sha256()).collect();
                put.iter().for_each(|b| blobs.put(b).unwrap());
                record_blobs(db, &hashes).unwrap();
                reply(200, Stored { hashes }.to_bytes())
            }
            Then::GetBlobs(keys) => {
                let held = self.blobs.lock().unwrap();
                let (mut blobs, mut size) = (Vec::new(), 0);
                let mut omitted = Want::from_bytes(&req.body).unwrap().hashes;
                for blob in keys.iter().filter_map(|key| held.get(key)) {
                    if size + blob.len() > MOST_BLOB_BYTES {
                        break;
                    }
                    size += blob.len();
                    let hash: [u8; 32] = Sha256::digest(blob).into();
                    omitted.retain(|h| *h != hash);
                    blobs.push(blob.to_vec());
                }
                reply(200, Got { blobs, omitted }.to_bytes())
            }
            Then::Socket => unreachable!("no socket is opened here"),
        };
        conn.execute_batch("COMMIT").unwrap();
        let untold = self.down.lock().unwrap().or(*self.untold.lock().unwrap());
        deliver(&mut logs, now, untold);
        Ok(answer)
    }
}

fn listed(list: Vec<brain_seal::Listing>) -> Vec<Listed> {
    list.into_iter()
        .map(|l| Listed {
            key: l.key,
            right: match l.right {
                Held::Read => Right::Read,
                Held::Write => Right::Write,
                Held::Admin => Right::Admin,
                Held::Recover => Right::Recover,
                Held::Removed { .. } => unreachable!("nothing is removed at the start"),
            },
            not_after: l.not_after,
        })
        .collect()
}

/// One computer: its seed, the client's state and a vault with the shared folder in it.
struct Computer {
    id: [u8; 16],
    keys: Keys,
    access: Access,
    state: State,
    vault: Vault,
    folder: PathBuf,
    dir: tempfile::TempDir,
}

impl Computer {
    fn new(n: u8) -> Computer {
        let seed = DeviceSeed::from_bytes(&[n; 32]);
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("vault/team")).unwrap();
        let vault = Vault::open(&dir.path().join("vault")).unwrap();
        let folder = vault.root.join("team");
        let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
        state.set_folder(FOLDER, &folder).unwrap();
        Computer {
            id: [n; 16],
            access: Access {
                key: seed.access(ORG.0),
                ticket: "a ticket".into(),
            },
            keys: Keys {
                seed,
                org: ORG,
                genesis: [0; 32],
                inviter: [0; 32],
                machine: [0; 32],
                relay: "https://relay.invalid".into(),
            },
            state,
            vault,
            folder,
            dir,
        }
    }

    fn device(&self) -> Device {
        Device {
            id: self.id,
            computer: format!("computer {}", self.id[0]),
            identity: self.keys.seed.identity(ORG.0).public(),
            wrap: self.keys.seed.wrap_key(ORG.0).1,
            access: self.access.key.verifying_key().to_bytes(),
        }
    }

    fn member(&self, right: Held) -> Member {
        let d = self.device();
        Member {
            device: d.id,
            computer: d.computer,
            identity: d.identity,
            wrap: d.wrap,
            access: d.access,
            right,
            not_after: None,
        }
    }

    fn here(&self) -> Here {
        Here {
            save: "saved".into(),
            computer: format!("computer {}", self.id[0]),
        }
    }

    /// Pulls the team log then the folder's, and writes what arrived into the folder.
    fn sync(&self, relay: &Relay) -> Result<(), SyncError> {
        let team = pull(&self.state, relay, &self.access, ORG, &self.keys)?;
        self.state.written(ORG, &[], Some(team.cursor)).unwrap();
        let pulled = pull(&self.state, relay, &self.access, FOLDER, &self.keys)?;
        apply(
            &self.state,
            &self.vault,
            &self.folder,
            FOLDER,
            &pulled,
            &self.here(),
        )
        .unwrap();
        Ok(())
    }

    /// Sends what changed in the folder.
    fn send(&self, relay: &Relay) -> Result<(), SyncError> {
        let changed = local_changes(&self.state, &self.vault, &self.folder, &self.here()).unwrap();
        let changes: Vec<Local> = changed.changes;
        push(
            &self.state,
            relay,
            &self.access,
            FOLDER,
            &self.keys,
            &changes,
        )
        .map(drop)
    }

    fn write(&self, rel: &str, body: &str) {
        let path = self.folder.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn has(&self, rel: &str) -> bool {
        self.folder.join(rel).exists()
    }

    fn wipe(&self) {
        let folders = self.state.folders().unwrap();
        wipe(&self.state, &self.vault, &folders, &self.keys).unwrap();
    }
}

fn put(file: u8, path: &str, body: &str) -> Local {
    Local {
        file: Id([file; 16]),
        base: None,
        path: path.into(),
        body: Some(body.as_bytes().to_vec()),
        moved: false,
        actor: ActorKind::Agent,
    }
}

/// An owner with one computer, a member with one, the kit, and a folder all three are in.
struct World {
    relay: Relay,
    owner: Computer,
    member: Computer,
    /// The folder's epoch 1 key: the last the member holds once it is removed.
    key: EpochKey,
    team: Team,
    folder: Folder,
}

impl World {
    fn new() -> World {
        let relay = Relay::default();
        let mut owner = Computer::new(1);
        let mut member = Computer::new(2);
        let kit = Computer::new(3);
        let identity = owner.keys.seed.identity(ORG.0);

        let team_key = EpochKey::random();
        let at = |log: Id, seq, prev| Position {
            org: ORG.0,
            log: log.0,
            seq,
            prev,
            epoch: 1,
        };
        let position = at(ORG, 1, [0; 32]);
        let wraps = [kit.device().wrap, owner.device().wrap];
        let clear = Clear::new(ORG.0, ORG.0, 1, &team_key, None, &wraps).unwrap();
        let genesis = Op::Team(TeamOp::Genesis {
            person: OWNER,
            name: "owner".into(),
            recovery: kit.device(),
            first: owner.device(),
        });
        let op = SignedOp::new(genesis, owner.id, &identity, &position, &clear);
        let first = entry(&owner, position, &team_key, clear.clone(), &op);
        owner.keys.genesis = first.hash();
        member.keys.genesis = first.hash();
        let mut team = Team::from_genesis(&op, &position, &clear, first.hash()).unwrap();
        commit(
            &relay,
            &owner,
            vec![first.clone()],
            Some((0, 1, listed(team.access_list()))),
        );

        let position = at(ORG, 2, first.hash());
        let clear = Clear::new(ORG.0, ORG.0, 1, &team_key, None, &[member.device().wrap]).unwrap();
        let add = Op::Team(TeamOp::Change(Proposable::AddDevice {
            person: MEMBER,
            name: "member".into(),
            device: member.device(),
        }));
        let op = SignedOp::new(add, owner.id, &identity, &position, &clear);
        let added = entry(&owner, position, &team_key, clear.clone(), &op);
        team.apply(&op, &position, &clear, added.hash()).unwrap();
        commit(
            &relay,
            &owner,
            vec![added],
            Some((1, 1, listed(team.access_list()))),
        );

        let key = EpochKey::random();
        let position = at(FOLDER, 1, [0; 32]);
        let members = vec![
            owner.member(Held::Admin),
            member.member(Held::Write),
            kit.member(Held::Recover),
        ];
        let wraps: Vec<_> = members.iter().map(|m| m.wrap.clone()).collect();
        let clear = Clear::new(ORG.0, FOLDER.0, 1, &key, None, &wraps).unwrap();
        let create = Op::Folder(FolderOp::Create {
            name: "plans".into(),
            members,
        });
        let op = SignedOp::new(create, owner.id, &identity, &position, &clear);
        let made = entry(&owner, position, &key, clear.clone(), &op);
        let folder =
            Folder::create(&op, &position, &clear, made.hash(), &Anchor::Team(&team)).unwrap();
        commit(
            &relay,
            &owner,
            vec![made],
            Some((0, 1, listed(folder.access_list()))),
        );

        World {
            relay,
            owner,
            member,
            key,
            team,
            folder,
        }
    }

    /// The owner shares two notes, the member writes one of its own, and both sync, so the
    /// member holds `a.md` and `sub/b.md` as received and `mine.md` as its own. The member said
    /// yes to removal deleting the copies received, unless `consent` is false.
    fn shared(consent: bool) -> World {
        let w = World::new();
        w.owner.sync(&w.relay).unwrap();
        let notes = [put(1, "a.md", "one\n"), put(2, "sub/b.md", "two\n")];
        push(
            &w.owner.state,
            &w.relay,
            &w.owner.access,
            FOLDER,
            &w.owner.keys,
            &notes,
        )
        .unwrap();
        w.member.sync(&w.relay).unwrap();
        if consent {
            w.member.state.record_consent(FOLDER, 1_000).unwrap();
        }
        w.member.write("mine.md", "my own\n");
        w.member.send(&w.relay).unwrap();
        w.owner.sync(&w.relay).unwrap();
        assert!(w.member.has("a.md") && w.member.has("sub/b.md"));
        w
    }

    fn remove_member(&self) {
        let removal = remove_device(
            &self.owner.state,
            &self.relay,
            &self.owner.access,
            &self.owner.keys,
            MEMBER_DEVICE,
        )
        .unwrap();
        assert_eq!(removal.done, [ORG, FOLDER]);
        assert!(removal.waiting.is_empty());
    }

    fn receipts(&self) -> Receipts {
        let reply = send(
            &self.relay,
            &self.owner,
            FOLDER,
            "removed",
            Method::Get,
            Vec::new(),
        );
        assert_eq!(reply.status, 200);
        Receipts::from_bytes(&reply.body).unwrap()
    }
}

/// An entry of `position`'s log signed by `by`, carrying `op` sealed under `key`.
fn entry(by: &Computer, position: Position, key: &EpochKey, clear: Clear, op: &SignedOp) -> Entry {
    let mut entry = Entry {
        suite: SUITE,
        org: Id(position.org),
        log: Id(position.log),
        seq: position.seq,
        prev: position.prev,
        epoch: position.epoch,
        author: by.access.key.verifying_key().to_bytes(),
        blobs: Vec::new(),
        payload: Vec::new(),
        signature: [0; 64],
    };
    let plain = Sealed::Op(op.clone()).to_bytes();
    entry.payload = Payload {
        sealed: seal_payload(key, &entry.header_bytes(), &plain),
        clear,
    }
    .to_bytes();
    entry.sign(&by.access.key);
    entry
}

fn send(
    relay: &Relay,
    by: &Computer,
    log: Id,
    what: &str,
    method: Method,
    body: Vec<u8>,
) -> Response {
    let mut request = Request {
        method,
        path: format!("/v1/o/{}/l/{}/{what}", ORG.hex(), log.hex()),
        headers: Vec::new(),
        body,
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).unwrap();
    let signature = sign_request(&by.access.key, &request, now_ms(), nonce);
    request.headers = vec![
        (SIGNATURE_HEADER.into(), signature),
        (TICKET_HEADER.into(), by.access.ticket.clone()),
    ];
    relay.send(request).unwrap()
}

/// Commits entries of one log, with the access list as `(replaces, epoch, keys)` when given.
fn commit(
    relay: &Relay,
    by: &Computer,
    entries: Vec<Entry>,
    access: Option<(u64, u32, Vec<Listed>)>,
) {
    let log = entries[0].log;
    let commit = Commit {
        entries,
        access: access.map(|(replaces, epoch, keys)| AccessWrite {
            replaces,
            epoch,
            keys,
        }),
    };
    let reply = send(relay, by, log, "entries", Method::Post, commit.to_bytes());
    assert_eq!(reply.status, 200, "a commit");
}

fn entries(w: &World, log: Id) -> Vec<Entry> {
    let reply = send(
        &w.relay,
        &w.owner,
        log,
        "entries?after=0",
        Method::Get,
        Vec::new(),
    );
    Page::from_bytes(&reply.body).unwrap().entries
}

fn wipe_log(c: &Computer) -> String {
    fs::read_to_string(c.dir.path().join(WIPE_LOG)).unwrap_or_default()
}

#[test]
fn a_removed_computer_deletes_the_copies_it_received_and_reports_it() {
    let w = World::shared(true);
    w.remove_member();

    // It learns of its removal from the log, and the relay refuses it what it may no longer do.
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    w.member.write("late.md", "after\n");
    // The team's cut has reached the folder, which ends it before the entry that revokes it.
    assert_eq!(w.member.send(&w.relay), Err(SyncError::Refused(403)));
    let access = |w: &World| {
        let (relay, by) = (&w.relay, &w.member);
        send(relay, by, FOLDER, "access", Method::Get, Vec::new())
    };
    assert_eq!(access(&w).status, 403);
    w.member.wipe();
    assert!(!w.member.has("a.md") && !w.member.has("sub/b.md"));
    assert!(w.member.has("mine.md") && w.member.has("late.md"));
    assert!(w.member.state.files(FOLDER).unwrap().is_empty());
    assert_eq!(w.member.state.folder(FOLDER).unwrap(), None);
    let line = wipe_log(&w.member);
    assert!(line.contains("deleted 2 left 2"), "{line}");
    assert!(!line.contains("a.md") && !line.contains("team"), "{line}");

    let made = receipt(&w.member.state, &w.member.keys, FOLDER)
        .unwrap()
        .unwrap();
    assert_eq!((made.deleted, made.left, made.waiting), (2, 2, 0));
    assert_eq!(made.accepted_ms, Some(1_000));
    assert_eq!(made.device, MEMBER_DEVICE.0);
    assert!(
        send_receipt(
            &w.member.state,
            &w.relay,
            &w.member.access,
            &w.member.keys,
            FOLDER
        )
        .unwrap()
    );
    // Taken, so the record and the log are gone, and nothing is sent twice.
    assert_eq!(w.member.state.wipe(FOLDER).unwrap(), None);
    assert!(
        !send_receipt(
            &w.member.state,
            &w.relay,
            &w.member.access,
            &w.member.keys,
            FOLDER
        )
        .unwrap()
    );

    let held = w.receipts();
    assert_eq!(held.receipts.len(), 1);
    let sealed = &held.receipts[0].1.sealed;
    // The relay holds it sealed: no count or id of it reads in the clear.
    assert!(!sealed.windows(16).any(|w| w == MEMBER_DEVICE.0));
    let opened = Receipt::open(ORG.0, FOLDER.0, sealed, |e| (e == 1).then_some(&w.key)).unwrap();
    assert_eq!((opened.deleted, opened.left), (2, 2));
    assert_eq!(
        opened.verify(&w.member.keys.seed.identity(ORG.0).public()),
        Ok(())
    );
    let member_key = w.member.access.key.verifying_key().to_bytes();
    assert!(held.removed.iter().any(|r| r.key == member_key));
    assert!(held.first_refused.iter().any(|r| r.key == member_key));
}

#[test]
fn a_received_note_edited_here_is_never_wiped() {
    let w = World::shared(true);
    w.member.write("a.md", "one, and my edit\n");
    w.remove_member();
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    w.member.wipe();
    assert_eq!(
        fs::read_to_string(w.member.folder.join("a.md")).unwrap(),
        "one, and my edit\n"
    );
    assert!(!w.member.has("sub/b.md"));
}

#[test]
fn a_refusal_alone_deletes_nothing() {
    let w = World::shared(true);
    // A relay that does not answer, or answers 403, leaves no removal in the log.
    *w.relay.down.lock().unwrap() = Some(FOLDER);
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Offline));
    *w.relay.down.lock().unwrap() = None;
    let reply = send(
        &w.relay,
        &w.member,
        FOLDER,
        "access",
        Method::Get,
        Vec::new(),
    );
    assert_eq!(reply.status, 403);
    w.member.wipe();
    assert!(w.member.has("a.md") && w.member.has("sub/b.md"));
    assert_eq!(w.member.state.wipe(FOLDER).unwrap(), None);
    assert!(w.member.state.folder(FOLDER).unwrap().is_some());
}

#[test]
fn a_computer_with_no_consent_recorded_keeps_its_files_and_counts_them() {
    let w = World::shared(false);
    w.remove_member();
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    w.member.wipe();
    assert!(w.member.has("a.md") && w.member.has("sub/b.md"));
    let made = receipt(&w.member.state, &w.member.keys, FOLDER)
        .unwrap()
        .unwrap();
    assert_eq!((made.deleted, made.left, made.accepted_ms), (0, 3, None));
}

#[test]
fn a_wipe_waits_for_a_missing_folder() {
    let w = World::shared(true);
    w.remove_member();
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    let away = w.member.vault.root.join("away");
    fs::rename(&w.member.folder, &away).unwrap();
    w.member.wipe();
    let made = receipt(&w.member.state, &w.member.keys, FOLDER)
        .unwrap()
        .unwrap();
    assert_eq!((made.deleted, made.waiting), (0, 2));
    assert!(w.member.state.folder(FOLDER).unwrap().is_some());
    // A waiting receipt is posted and the record kept, so the finished one replaces it.
    assert!(
        send_receipt(
            &w.member.state,
            &w.relay,
            &w.member.access,
            &w.member.keys,
            FOLDER
        )
        .unwrap()
    );
    assert!(w.member.state.wipe(FOLDER).unwrap().is_some());

    fs::rename(&away, &w.member.folder).unwrap();
    w.member.wipe();
    assert!(!w.member.has("a.md"));
    let made = receipt(&w.member.state, &w.member.keys, FOLDER)
        .unwrap()
        .unwrap();
    assert_eq!((made.deleted, made.waiting), (2, 0));
    assert!(
        send_receipt(
            &w.member.state,
            &w.relay,
            &w.member.access,
            &w.member.keys,
            FOLDER
        )
        .unwrap()
    );
    assert_eq!(w.receipts().receipts.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_deletes_nothing_outside_it() {
    let w = World::shared(true);
    w.remove_member();
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    let elsewhere = w.member.dir.path().join("elsewhere");
    fs::rename(&w.member.folder, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &w.member.folder).unwrap();
    w.member.wipe();
    assert!(elsewhere.join("a.md").exists() && elsewhere.join("sub/b.md").exists());
}

#[test]
fn a_wipe_cut_short_finishes_on_the_next_pass() {
    let w = World::shared(true);
    w.remove_member();
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    // Cut after the record and one delete: the file is gone, its row is not.
    w.member.state.start_wipe(FOLDER, 9).unwrap();
    fs::remove_file(w.member.folder.join("a.md")).unwrap();
    w.member.wipe();
    let made = receipt(&w.member.state, &w.member.keys, FOLDER)
        .unwrap()
        .unwrap();
    assert_eq!((made.removal_seq, made.deleted, made.left), (9, 2, 1));
    assert!(!w.member.has("sub/b.md"));
}

/// The member's folder away, and a wipe of it running for the removal from the team, whose own
/// entry in the folder's log is not written yet. Returns where the folder is and the removal.
fn wiping_while_away(w: &World) -> (PathBuf, u64) {
    let (state, access, keys) = (&w.owner.state, &w.owner.access, &w.owner.keys);
    *w.relay.down.lock().unwrap() = Some(FOLDER);
    let first = remove_device(state, &w.relay, access, keys, MEMBER_DEVICE).unwrap();
    assert_eq!(first.waiting, [FOLDER]);
    *w.relay.down.lock().unwrap() = None;
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    let away = w.member.vault.root.join("away");
    fs::rename(&w.member.folder, &away).unwrap();
    w.member.wipe();
    let running = w.member.state.wipe(FOLDER).unwrap().unwrap();
    assert_eq!((running.deleted, running.waiting), (0, 2));
    (away, running.removal_seq)
}

fn report(w: &World) -> bool {
    let c = &w.member;
    send_receipt(&c.state, &w.relay, &c.access, &c.keys, FOLDER).unwrap()
}

#[test]
fn a_second_removal_while_a_wipe_runs_waits_for_it() {
    let w = World::shared(true);
    // Or the relay would end the folder for it before that entry.
    *w.relay.untold.lock().unwrap() = Some(FOLDER);
    let (away, first) = wiping_while_away(&w);

    // The folder's own log now removes the computer too, at an entry of its own.
    w.remove_member();
    let c = &w.member;
    let read = pull(&c.state, &w.relay, &c.access, FOLDER, &c.keys);
    assert_eq!(read.map(drop), Err(SyncError::Removed));
    assert!(c.state.high_water(FOLDER).unwrap().unwrap().seq > first);

    // Each pass goes on with the wipe that runs, and it ends as the first removal's.
    c.wipe();
    let running = c.state.wipe(FOLDER).unwrap().unwrap();
    assert_eq!((running.removal_seq, running.waiting), (first, 2));
    fs::rename(&away, &c.folder).unwrap();
    c.wipe();
    let made = receipt(&c.state, &c.keys, FOLDER).unwrap().unwrap();
    assert_eq!((made.removal_seq, made.deleted), (first, 2));
    assert!(report(&w));

    // Only then may the second start.
    c.state.start_wipe(FOLDER, first + 1).unwrap();
}

#[test]
fn a_later_grant_waits_for_the_wipe_that_runs() {
    let w = World::shared(true);
    let (away, _) = wiping_while_away(&w);
    // The relay takes the receipt once the folder's own log lists the computer as removed.
    w.remove_member();
    let c = &w.member;
    fs::rename(&away, &c.folder).unwrap();

    // What a grant would bring is not written while the wipe has yet to go over the folder.
    let nothing = Pulled {
        applied: Vec::new(),
        cursor: c.state.cursor(FOLDER).unwrap(),
        skipped: Vec::new(),
        held: false,
    };
    let write = || apply(&c.state, &c.vault, &c.folder, FOLDER, &nothing, &c.here());
    assert!(write().is_err());

    // Nor is the folder taken again before the receipt is, when the wipe has let go of it.
    c.wipe();
    assert_eq!(c.state.folder(FOLDER).unwrap(), None);
    let again = c.vault.root.join("again");
    fs::create_dir(&again).unwrap();
    let taken = brain_sync::team::accept(&c.state, FOLDER, &again);
    assert_eq!(taken, Err(SyncError::Refused(409)));
    assert!(report(&w));
    assert_eq!(c.state.wipe(FOLDER).unwrap(), None);
}

#[test]
fn a_revoked_folder_is_wiped_and_the_team_keeps_the_member() {
    let w = World::shared(true);
    let removal = remove_from_folder(
        &w.owner.state,
        &w.relay,
        &w.owner.access,
        &w.owner.keys,
        Id(MEMBER),
        FOLDER,
    )
    .unwrap();
    assert_eq!((removal.done, removal.waiting), (vec![FOLDER], vec![]));
    assert_eq!(w.member.sync(&w.relay), Err(SyncError::Removed));
    // The team log still lists it.
    assert!(
        pull(
            &w.member.state,
            &w.relay,
            &w.member.access,
            ORG,
            &w.member.keys
        )
        .is_ok()
    );
    w.member.wipe();
    assert!(!w.member.has("a.md") && w.member.has("mine.md"));
    // An owner is never removed from one folder.
    let owner = remove_from_folder(
        &w.owner.state,
        &w.relay,
        &w.owner.access,
        &w.owner.keys,
        Id(OWNER),
        FOLDER,
    );
    assert!(owner.is_err());
}

#[test]
fn a_removal_cut_short_finishes_on_the_next_pass() {
    let w = World::shared(true);
    *w.relay.down.lock().unwrap() = Some(FOLDER);
    let (state, access, keys) = (&w.owner.state, &w.owner.access, &w.owner.keys);
    let first = remove_device(state, &w.relay, access, keys, MEMBER_DEVICE).unwrap();
    assert_eq!((first.done, first.waiting), (vec![ORG], vec![FOLDER]));
    *w.relay.down.lock().unwrap() = None;
    let again = remove_device(state, &w.relay, access, keys, MEMBER_DEVICE).unwrap();
    assert_eq!((again.done, again.waiting), (vec![ORG, FOLDER], vec![]));
    // Once more changes nothing: each log already says it.
    let before = entries(&w, FOLDER).len();
    let third = remove_device(state, &w.relay, access, keys, MEMBER_DEVICE).unwrap();
    assert_eq!(third.done, [ORG, FOLDER]);
    assert_eq!(entries(&w, FOLDER).len(), before);
}

#[test]
fn what_is_written_after_removal_cannot_be_opened_with_any_key_it_held() {
    let w = World::shared(true);
    w.remove_member();
    w.owner.sync(&w.relay).unwrap();
    let late = [put(5, "late.md", "after the removal\n")];
    push(
        &w.owner.state,
        &w.relay,
        &w.owner.access,
        FOLDER,
        &w.owner.keys,
        &late,
    )
    .unwrap();
    let last = entries(&w, FOLDER).pop().unwrap();
    assert_eq!(last.epoch, 2);
    let payload = Payload::from_bytes(&last.payload).unwrap();
    assert!(open_payload(&w.key, &last.header_bytes(), &payload.sealed).is_err());
}

#[test]
fn removing_an_owners_computer_is_refused_and_sends_nothing() {
    let w = World::shared(true);
    let before = entries(&w, ORG).len();
    let (state, access, keys) = (&w.owner.state, &w.owner.access, &w.owner.keys);
    assert!(remove_device(state, &w.relay, access, keys, Id(w.owner.id)).is_err());
    // A member's computer removes nothing.
    let (state, access, keys) = (&w.member.state, &w.member.access, &w.member.keys);
    assert!(remove_device(state, &w.relay, access, keys, MEMBER_DEVICE).is_err());
    assert_eq!(entries(&w, ORG).len(), before);
}

#[test]
fn the_auditor_names_a_folder_behind_the_team_and_a_revoke_with_no_new_epoch() {
    let w = World::new();
    assert!(audit(&w.team, std::slice::from_ref(&w.folder)).is_empty());
    let identity = w.owner.keys.seed.identity(ORG.0);
    let mut team = w.team.clone();
    let position = Position {
        org: ORG.0,
        log: ORG.0,
        // Past a gap, so no hash of the entry before is asked for.
        seq: 4,
        prev: [0; 32],
        epoch: 1,
    };
    let gone = Op::Team(TeamOp::Change(Proposable::RemoveDevice {
        device: MEMBER_DEVICE.0,
    }));
    let op = SignedOp::new(gone, w.owner.id, &identity, &position, &Clear::default());
    team.apply(&op, &position, &Clear::default(), [3; 32])
        .unwrap();
    let found = audit(&team, std::slice::from_ref(&w.folder));
    assert_eq!(
        found,
        [Finding::FolderListsRemoved {
            folder: FOLDER,
            device: MEMBER_DEVICE
        }]
    );

    let mut folder = w.folder.clone();
    let position = Position {
        log: FOLDER.0,
        seq: 3,
        ..position
    };
    let revoke = Op::Folder(FolderOp::Revoke {
        device: MEMBER_DEVICE.0,
    });
    let op = SignedOp::new(revoke, w.owner.id, &identity, &position, &Clear::default());
    folder
        .apply(&op, &position, &Clear::default(), [2; 32])
        .unwrap();
    let found = audit(&team, std::slice::from_ref(&folder));
    assert_eq!(found, [Finding::RevokeWithoutNewEpoch { folder: FOLDER }]);

    let position = Position {
        seq: 4,
        prev: [2; 32],
        epoch: 2,
        ..position
    };
    let new = EpochKey::random();
    let wraps: Vec<_> = folder
        .members()
        .into_iter()
        .filter(|m| !matches!(m.right, Held::Removed { .. }))
        .map(|m| m.wrap)
        .collect();
    let clear = Clear::new(ORG.0, FOLDER.0, 2, &new, Some((1, &w.key)), &wraps).unwrap();
    let rotate = Op::Folder(FolderOp::NewEpoch {
        epoch: 2,
        void_from: None,
    });
    let op = SignedOp::new(rotate, w.owner.id, &identity, &position, &clear);
    folder.apply(&op, &position, &clear, [4; 32]).unwrap();
    assert!(audit(&team, std::slice::from_ref(&folder)).is_empty());
}
