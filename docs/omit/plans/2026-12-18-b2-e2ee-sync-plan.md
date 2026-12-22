# End-to-end encrypted team sync Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
<!-- omit-only -->
>
> Inside an omit run, the run's execute stage picks the skill.
<!-- /omit-only -->

**Goal:** A team shares chosen folders of notes between its computers, and the server only ever holds ciphertext.

**Architecture:** A pure wire crate that both sides use, `brain-seal` that holds all the cryptography and nothing else, a client crate that does the syncing, and a relay Worker (one Durable Object class plus R2) that stores signed, padded ciphertext and checks access by pseudonymous keys. Every log is its own signed, encrypted chain of membership: the team log says who is in the team, and each folder log says who may read that folder. Clients decide who gets a key, the relay only refuses requests.

**Tech Stack:** Rust 2024, `ed25519-dalek` 2 (already in the workspace), `ml-dsa` 0.1.3 (ML-DSA-65), `hpke` 0.15.3 (X-Wing, the X25519 and ML-KEM-768 hybrid KEM, with HKDF-SHA256 and ChaCha20-Poly1305), `chacha20poly1305` 0.11 (XChaCha20-Poly1305), `hkdf` 0.13, `sha2` 0.11, `zeroize` 1, `keyring-core` with `apple-native-keyring-store`, `windows-native-keyring-store` and `zbus-secret-service-keyring-store` (each system's own secret store), `worker` 0.9 with SQLite Durable Objects and R2.

**Spec:** the maintainer's team sync design of 17 December 2026, restated in the Design section below. It is not a file in this repository.

## Checked first: two review findings on the old branch

Branch `feat/sync-core` at a4e03f0d, and `origin/main` at f7ca772a. Checked by reading and grep. No build or test was run: both findings are about code that is not there, and no test settles that.

**A relay can hide a removal from one member (confirmed).** `Entry` carries an epoch number and no membership head (crates/brain-log/src/entry.rs:23-36 on the branch). The relay client parses entries and returns them unchecked (crates/brain-sync/src/relay.rs:301-321). `Members` is used by the relay and by tests only, and the shipped `brain` crate depends on none of the three sync crates. One thing the review did not say: no client on the branch seals a note at all, so this is a hole in the design a client would have been built on, not a leak that happens today. The defence is that a folder's removals sit in the same hash chain as its files, so a relay cannot serve entries written after a removal without serving the removal. Tasks 3, 7 and 14 carry it, and Calls 2 states what is left.

**The branch is not the target design (confirmed).** crates/brain-sync/src/document.rs is an Automerge document layer, `wrangler.toml` binds one Durable Object class and no R2, and no source in the three crates names a folder, a SQLite store or a human or agent kind (the only "actor" is Automerge's). `origin/main` has no sync code: no match for the sync crates, Automerge, epoch keys, X25519, ChaCha or HPKE under `crates/`.

## Design

What the relay sees: random organisation, log and file blob ids, one random public key per computer, the same in every log that lists it, with a right and an expiry, so how many computers each log and the organisation have, which computers share which folders and which are Admin, when access changes, epoch numbers, entry counts and sequence numbers, padded sizes, the number of key wraps in each control entry, request times and addresses. What it never sees: names, paths, folder names, contents, plaintext hashes, client clocks, a person's name or id behind a key (it does see which computers are one owner's, section Two authorities), or any key that decrypts.

What a team member sees of a folder they were not granted: nothing. Not that it exists, not when it is written, not how many there are.

- **One log format, two kinds of log.** Every log is a hash chain of signed entries. The team log (its id is the organisation id) holds people, computers, roles and removals, and every team computer reads it. Each shared folder is a log of its own holding its name, its grants, its key epochs and its files. Nothing about a folder is ever written to the team log.
- **Each log carries its own membership, signed and encrypted.** A control entry is one operation signed by the acting computer's identity key. A folder log starts with `Create`, signed by a team owner's computer, and every later entry is judged by that folder log's own state up to that entry, in log order. A grant carries the whole computer record (name, identity key, wrap key, access key), so a folder log verifies on its own. No entry names a position in another log, so no reader ever waits for one log to catch up with another. The relay cannot add a computer or a key, because no client accepts one a log does not justify.
- **The relay checks access by pseudonym, and a computer makes its own key.** A computer derives one Ed25519 access key per organisation from its seed, and its team log record lists the public half, so an owner can grant it at once and the private key never leaves it. The relay holds only `(public key, right, not_after)` per log. The key is derived with the organisation id, so one computer in two teams shows nothing in common.
- **A partner is a grant with an end date** in one folder log and no entry in the team log (Task 17).
- **Only owners write control entries** and hold Admin on every log. In a team with two or more owners, a change to who owns it or a new computer also needs a second owner's yes (Task 3, Calls 13). Members hold Read on the team log and Write on their folders. Owners hold every folder. A member's folders are those that list any of their current computers: a folder grant or removal for a member is of the person, all their computers in one commit. An owner who is added or promoted, and a member's new computer, get a grant in each of their folder logs in the same pass.
- **Every signature is tied to its place.** Control operations and file payloads are signed over the organisation, log, sequence and previous hash of the entry that carries them, so none can be replayed.
- **Every identity signature is hybrid from the first commit.** Ed25519 and ML-DSA-65 both sign, and both must verify, behind a suite byte: control operations, file payloads, the join challenge and welcome, and removal receipts, each under its own domain string. The relay's access keys, requests, entry framing and tickets stay Ed25519. There is no code to upgrade, rotate or migrate a suite: no team exists yet.
- **A bad entry is skipped.** A bad signature or an author the log's state refuses applies nothing and is named in status. A folder's `Create` by a signer the reader does not know yet holds that log until the team log has been pulled again; every other unknown signer is skipped like a bad entry. A relay takes no entry whose blobs the log does not hold, so one writer cannot leave readers waiting for a blob that was never sent. `Forked` means only that the server changed a history already seen.
- **An entry's payload is a clear part and a sealed part.** The clear part holds anonymous key wraps of the log's key, one for each new recipient, and on a rotation the previous key sealed under the new one. It names no one, and it is empty on a file entry. The sealed part is the signed body, a control operation or a batch of changes, and the signature covers both. So a computer rebuilds every key of a log it was granted from that log and its own seed; a rebuilt key gives no authority, since the chain is replayed from a genesis the reader already trusts.
- **Every key wrap is post-quantum hybrid from the first version.** The KEM is X-Wing (X25519 and ML-KEM-768, KEM id 0x647a), as `XWingRejectNonContrib`, for log keys, the welcome and the join messages. There is no X25519-only wrap and no code path that reads one. A recording made today and read by a later quantum computer is the risk this answers. Wraps and join messages are protected by the public key encryption alone.
- **Log keys are numbered epochs**, each wrapped per computer and to the organisation recovery key, with the previous key sealed under the new one.
- **Each file version is a fresh key, a 32 byte key commitment and a padded blob** in R2 under `o/<org>/b/<sha256 of the ciphertext>`, so one organisation's blobs can be counted and deleted. Payloads and back links carry a key commitment too. Paths, times, the operation, and whether a human or an agent wrote it are inside the entry's sealed payload.
- **A membership change is one commit per log.** The control entries and the new access list go in one request and one storage transaction, so a log is never left with one and not the other. Entries ahead of the `NewEpoch` entry in a commit are sealed under the outgoing epoch, so a removed computer can read its own removal.
- **A folder log starts only with a current owner.** The relay takes its first commit only if the key that signed the request is Admin on the team log now.
- **Changes are pushed, never polled.** The team log's object is the team's object: each computer keeps one hibernating WebSocket to it. A log object tells it its head and which keys may read it. A computer proves its access key by signing the socket's challenge, is told `(log, head)` for every log that lists it, and afterwards is pushed only those. That one exchange is also how a computer coming back catches up. A push is only a hint: nothing is believed until the pulled entries verify.
- **Work goes in batches.** One entry carries up to 200 changes under one signature, and blobs go up and come down many to a request.
- **Conflicts** keep a stable file id and a base version. A conflict becomes a visible copy; edits that do not overlap, and appends, merge in Task 15.

Differences from the 17 December design, each for the maintainer to accept or refuse (see Calls):

1. The design has the server verify a signed roster. Here the server cannot read any membership, because membership must not be in plaintext on the server.
2. The design lets a member's own device add that member's next device. Here an owner does.
3. The design has two Durable Object classes and nine routes. Here there is one class and no revoke route: a team removal is one commit on the team log, and the relay itself cuts that key from every log its readers index names (Task 5). The admin's client then rotates each log.
4. Blobs are keyed under an organisation prefix, not a folder prefix.
5. No streaming AEAD, snapshots or presigned upload URLs: this version syncs Markdown, one AEAD call per file, with a suite byte for later.
6. The design has one signed Org Roster. Here each folder's membership is in that folder's log, so a member learns nothing about other folders.
7. The design puts the 72 hour vetoable delay on passkey recovery. Here it is on the recovery kit, and passkeys are left out (Calls 3).
8. The design has no engine crate. Here all cryptography is in `brain-seal`, which depends on no other part of brain and is meant to be published after the review in Task 19.

## Two authorities

Threat: one stolen owner computer, signed in, with all its keys, running altered software, without the recovery kit. Where this section and a task differ, this section holds. **Task 2c may build:** the fifth cold read found that every shape stands. Its three encoding pins and its rule fixes are folded below.

**What needs two.** Adding an owner; adding an owner's computer; removing or demoting an owner; removing any confirmed owner computer, your own included, in a team of one owner too; changing the recovery key; cancelling a recovery. Two authorities are two owners, or one owner and the kit; all of one owner's computers count as one. Removing a member's computer still takes one. An unconfirmed computer holds no Admin row, so its adder still removes it alone.

**One owner set, on the team log.** `struct OwnerSet { org: Id, number: u64, admins: Vec<(key, owner)>, removed: Vec<key>, recovery: key }`, signed `Endorsed { set, sealed, sealed_epoch, by: Vec<(key, signature)> }`, one or two Ed25519 access signatures, domain `brain owners v1`. `admins` and `removed` are sorted by key, and a set holds at most 32 Admin computers, refused past that by the team object and the roster. A set's hash is the SHA-256 of the `OwnerSet` encoding. It is the whole set, not a change to it. It also carries `not_after_ms`, 24 hours after signing: the team object refuses a later post, so an endorsement nobody used cannot be posted weeks on; an endorser refuses one set more than 24 hours and `FRESH_MS` past its own clock, and a folder object never checks it on a push. The team object takes a new one only when its `number` is one above the set it holds and both signers are authorities of the set it holds. So a statement cannot be replayed or applied out of order, and a thief's other writes cannot make it stale, since nothing else moves the number. `owner` is the SHA-256 of `brain owner v1`, the organisation and the person id, so the relay learns how many owners there are and which computers share one, and no id. The first set comes with the team log's first commit: the creator and the kit sign set 1, access and identity, each checked against set 1 itself, its records are `[first, kit]`, and they equal `Genesis.first` and `Genesis.recovery`. The set names apart the keys it removes, each an Admin of the set before. `by` holds two signatures by two different authorities' keys, or the recovery key's alone for the one set after a release; the team object refuses two by one key, and a set that lists the recovery key as an Admin too. Whoever endorses a set signs it twice: the access signature covers the set alone, since the relay checks it and never holds the records in plain, and the identity signature, domain `brain owners identity v1`, covers the set and its records alone. Both can be made before the other endorser has signed, in any order, and either endorser may post. A set has at least one Admin and no key twice, and a veto's recovery key differs from the one before. `records` is the team `Device` of each `admins` key, in `admins` order, then the kit's `Device`; the bytes are the same in `Genesis`, `SetOwners`, a folder log's set entry, `Create` and the void request, and a reader refuses any other list. `sealed` is the records and identity signatures sealed under the team key of `sealed_epoch`, a field of `Endorsed`, with the organisation and set number bound in (the new epoch in a commit that voids). The team object refuses a `sealed` over 256 KiB (test `an_oversize_sealed_part_is_refused`). Records that differ from the set, in an access key, in their order or in the kit's, are refused by `Team::apply`, by a folder log and by the poster (test `records_that_differ_from_the_set_are_refused`). No access signature covers `sealed`: the AEAD and the identity signatures inside it protect it. The relay stores and serves it unread, and the team object keeps every set it has held and serves any of them by number. The team log takes the set itself, in the operation `SetOwners { set, records, signatures }`, each signature naming its signer: `Team::apply` takes any set one above its own whose two identity signatures are from two authorities of the set it holds, whatever the state of any proposal, and applies what the set says. The one exception is the set after a release, which the released recovery key signs alone. So the relay and the log follow one rule, and `Propose` and `Approve` only carry the request. `Genesis` carries set 1 with its records and signatures. Any owner's pass can write any set into a folder log from these entries. No access signature covers `sealed`, so a poster opens it and checks all four signatures before posting, and `Team::apply` refuses a `Propose` whose own signatures do not verify. Where a posted set's sealed part still gives no valid entry (junk, a bad identity signature, a void key lost in a crash), two authorities sign the same set bytes again and any owner writes `SetOwners` with those (test `a_set_whose_sealed_part_is_junk_is_finished_by_two_authorities`; `docs/limits.md` names the case).

**Folder logs take no owner change from a client.** The team object pushes each new set to every folder object, through the outbox and retried, as it does a `Cut`. A folder object asks for the current set when it is made, and fetches it before it judges a first commit. A client access write that gives `Admin` to a key the set does not list is refused. The team object protects Admin and `Recover` rows from client writes in the same way, cuts and reports follow a key's effective right, and a key the set lists is never cut, whatever a team access write says (test `one_owner_marking_another_removed_cuts_nothing`). A log's Admin rows and its `Recover` row are the set and nothing else: a client's access write neither adds, changes nor drops them (a row left out is kept, the write is not refused), and no first commit sets them. Only the set's recovery key may hold `Recover` or start a recovery, on any log. A veto and a release reach the relay only as a set in a `Commit`. A client write never carries the dropped right (`Removed` with no end), the relay stores no client Admin, and an access write need not list a live Admin, since Admin rows come from the set. The relay keeps two rights for each key, the set's and the client's: a key holds the set's right while the set lists it and the client's otherwise, so a `Write` grant written before a demotion holds afterwards, and no folder `Grant` to a listed key touches its Admin right. A folder object takes sets in order, one above the one it holds, asking the team object for any it missed, so no set's removed keys are passed over.

**The relay stays blind.** It checks no identity signature and reads no entry. It checks two access signatures in one place, the team object.

**Order of an owner change.** The new set goes first, inside a `Commit` or as its own request with no entries, taken whatever access version and epoch the log is at, changing only Admin and `Recover` rows. The set names the keys it removes apart from those that only stop being Admin, so a demotion removes and wipes nothing, and the owner pass writes a demoted computer's `Write` grants before that `Approve`. A removed key writes nothing more at once, and it is listed `Removed` with no end, reading nothing, until an Admin's access write fixes its `until_seq` at or after the head where the set landed, so it can read the commit that removes it. A set that removes no key travels in the same request as its `Approve`, except an owner computer's add: that `Propose` co-signs the set that follows its `Confirm`, and its `Approve` carries no set, so an unconfirmed computer gets no Admin. On either log a set's entry is the first of its commit; where a `Void` leads, the sets ride inline in `Void.sets`. An `Approve` or `Confirm` whose set is already in the log applies only its wraps. Then `Approve` and `NewEpoch` are committed. A thief that is cut cannot move the head. Only a proposer may `Withdraw`, and a proposal lapses when any set but its own lands. Every set has a `SetOwners` entry on the team log, committed with the `Approve`, the `Confirm`, the veto or the kit's post release change that it belongs to, so relay and roster count alike. `Released` is no set and moves no number. A commit that fails is retried by any owner from the set, which already stands. The relay reads no entry, so it cannot pair a set with its entry: `AccessState` and `Conflicted` carry the current endorsed set, a client sees any drift, and any owner writes the missing entry from it. A veto and a release travel as a `Commit` with their team operation.

**Folder rosters have no owner operations.** A folder log's `Create { name, set, records, signatures, members }` carries the current endorsed set with the full record (access, identity and wrap keys) of each owner computer and of the kit, `members` holds computers that are not owners', `Member.right` never holds `Admin` or `Recover` (both come from the set alone), a demoted owner's `Write` row is a `Grant`, the 100 member cap of `Create` is recomputed with 32 owner records in it, and a later set is written by the owner pass as an entry carrying the records and its identity signatures, two authorities' or, for the one set after a release, the recovery key's that the release replaces, so a partner, which holds no team log, follows the chain from the `Create` its invite pins. The folder's set entries are its owner state for every reader. An entry other than a set entry may name only a set already in that log, and a writer that has not seen it there writes the set entry first in its commit. A reader that holds the team log also checks each set entry against it, holding it until the team log reaches that number. The header and `Position` of a control entry, and of no other, carry the owner set number, so both signatures cover it and the relay reads it, the team object on the team log too: a folder object refuses a number below or above its own with a `Code` of its own, the writer pulls the team log and writes again, and a reader refuses a control entry without one, or with a number lower than the one before it. A changes entry carries `owner_set` as `None`, and a reader refuses `Some`, so a member or a partner, who can write no set entry, saves while a folder waits for one. A folder `Grant` cannot make an `Admin` or `Recover` member and a folder `Revoke` cannot touch one (refused). A removed owner computer stops counting in a folder at that folder's own set entry that removes it, so no judgement depends on how far a reader has read the team log, and the owner pass rekeys each folder. A set entry's clear part wraps the log's current key to each computer, and to the kit, that the set lists and the log did not; `Create` wraps to every record and member; the wrap check counts them. Set entries are written in order, each carrying in its header the number the folder object holds and not its own, so a log two or more sets behind catches up one set at a time. A `Void` carries inline, in order, every set the log lacks up to that number, as many as the entry limit holds (test at 32 Admin computers and 400 readers), since a set entry sealed under a bad epoch cannot be written first.

**Roster rules on the team log.** Every change in the first list goes inside `Propose` and takes an `Approve` from another owner or the kit, whatever the number of owners. `Team::apply` refuses a `Propose` whose co-signed set is not the one its operations make from the current state, and the approver computes that set itself before signing. `Propose` carries the proposer's access and identity signatures, so the approver holds both halves and posts. brain-seal carries `OwnerSet` with its own encoder pinned to the brain-wire vector, since neither crate may depend on the other. When a new owner computer is confirmed, the approver signs the set at approval, the adder keeps it in `sync.db` under the request number (the secret store keeps only the request and seed: a Windows credential holds 2560 bytes and one identity signature is 3374), and posts it with `Confirm`. With two owners the second owner's two signatures reach the adder wrapped to its wrap key, in a field of the `Approve`'s clear part of their own, under their own `WrapKind`; a set gone stale is proposed and signed again. A member's computer takes one authority, and no key named in a pending proposal can be listed by another operation (`a_copied_record_cannot_lapse_a_removal`).

**Voiding.** A stolen computer can write a `NewEpoch` wrapped well for one owner and badly for the rest. The cure is an operation of its own, `Void { device, from_seq, commitment, approvals: two identity signatures, sets }`, the first entry of its commit, under a new epoch, with a back link from the last epoch before `from_seq`. It needs no earlier `Propose`, and `from_seq` is above 1, so the first entry of a log is never voided. Its approvals sign, under the domain `brain void v1`, the organisation, log, device, `from_seq`, new epoch and commitment; the request and approval strings carry those same bytes; on a folder log an Admin of the owner set writes it. Each approval names its signer. The two are two authorities, neither made by the voided computer, and a voided epoch is one that computer's `NewEpoch` made from `from_seq` on. It is judged against the replay that already skips that device's control entries from `from_seq`, so both sides of a fork accept it. In that replay no entry under a voided epoch counts for any reader, whether or not it can open it. The voiding computer writes again any team operation that no longer stands, each computer sends again what it wrote in the window, and a file applied from a voided epoch is treated as a conflict, never overwritten. Several voids apply in log order. The `Void` wraps its new key to owner computers and the kit only, never to a computer it voids, and members get a key from the `NewEpoch` that follows. `Team` keeps the adder of every computer, confirmed ones too, to judge "neither made by the voided computer". The honest order is the cut, then the `Void`, then the removal's `Approve` written again, then a `NewEpoch` in a second commit. A log whose last entry to raise the epoch is a `Void` gets a `NewEpoch` from the next owner pass that sees it, on team and folder logs: members hold no key for a `Void`'s epoch and nothing else would write one (test `a_void_with_no_new_epoch_is_finished_by_another_owners_pass`). Where the second approval must come from another owner who cannot be reached through the log, the voider shows a request as one string (each log, `from_seq`, new epoch and commitment, and the owner set that cuts the computer, to be co-signed, so the cut lands first), the other owner pastes it in a window and hands back the approvals as one string: the relay carries neither, so a stolen computer cannot stop them.

**Recovery.** An owner's computer with the current kit outranks the kit alone, which outranks a computer alone. Only the recovery key starts and releases a recovery. A veto is an endorsed set from two authorities, posted by any Admin as a `Commit` with its `SetOwners`, never one computer's word; the team object ends a waiting recovery when it takes a set that changes `recovery`, and `RecoveryAct` stays a unit tag; and every veto names a new recovery key, or a copied kit would start again at once. After a release the team object takes one set signed by the recovery key alone, which must name a new recovery key; release turns no row into Admin by itself. On the team log the release is a kit signed `Released { number, hash }`, and after it the kit's next `Propose`, once, takes effect with no `Approve`. A stolen computer can leave a solo owner's team log under an epoch the kit cannot open. So the released kit first posts its lone set on its own, which cuts the stolen computer and lists the new computer as Admin. The new computer then posts and authors the rest. Where a `Void` is needed, one commit holds the `Void` the released kit signs alone, the lone set inline, then `Released` and the released kit's `Propose`, and a second commit holds an ordinary `NewEpoch` by the new computer. That `Void` wraps to the computers and the new kit the inline set lists, so whichever of them is left after a stop between the two opens it, and the computer finishes without the released kit. With no `Void`, one commit holds `Released`, the lone set's `SetOwners`, the released kit's `Propose` and the new computer's `NewEpoch`. A commit raises the epoch by one at most, so the relay's rule for a commit does not change. Not settled: between the lone set posted alone and the next commit, the new kit is the recovery key and may hold no wrap of the team log. The `Void` and the `Released` after it apply together or not at all, so `Team::apply` and `log_keys` judge the pair as one. Test `a_solo_kit_recovers_past_an_epoch_it_cannot_open` runs through the in process relay, not the roster alone, and stops between the two commits once.

**Bound into signatures.** `IdentityKey::sign` and `verify_identity` put the signer's `IdentityPublic::hash()` in front of the message, with new vectors. `NewEpoch` carries `commitment: [u8; 32]` to its key, the SHA-256 of `brain epoch commitment v1`, the organisation, log, epoch and key; the payload's own commitment already refuses a wrap to another key, so this adds a check and no new detection.

**Removing a stolen computer.** The window lists every computer and partner that computer added or granted and revokes what the owner picks.

**Not covered, and published in `docs/limits.md`.** One authority can remove, and so wipe, every member's computer, since a member's removal takes one. The thief reads until removed, and computers or partners it added, and notes it overwrote, stay until an owner removes or restores them. For a team of one owner, a stolen computer keeps its full access for the 72 hours a recovery waits. A crash after a cut leaves the team log behind the relay until an owner's computer writes the set's entry, and where the kit was the second yes the `Approve` and its wraps wait until the kit is typed again; `status` and `due` say so. No alert is sent on an owner change and no hardware key co-signs one. A team of one owner that loses the kit cannot remove an owner computer or change the kit: the cure is a new team from the surviving copies, as it is for two owners who lose both the kit and a computer. A thief with the kit holds two authorities. A thief can fill a log before it is removed. A reader that cannot open an epoch says so in status. `leave` on an owner computer takes two authorities and its window says so. There is no waiting period for a new owner, which added nothing once adding one took two authorities, and no escape after a number of days and no freeze by one owner, each of which gave one authority a way to act as two.

## Container check

Spec: none in the repository, so the question is asked here. Could something brain already joins carry this: git, a file sync service, the old branch? Git and file sync services give no per-folder keys, no revocation, and show names and structure to the server. The old branch's signed log and relay shape are kept where they fit (each task says which), and its storage and crypto are not. The relay and the client crate are therefore new. No cache or IPC layer is added; `sync.db` is state that cannot be rebuilt (high-water marks and merge bases), not a cache.

## Global Constraints

- The relay never links a decryptor: `brain-relay` has no normal, build or dev dependency, direct or transitive, on `brain-seal`, `brain-sync`, `brain-note`, `brain-index`, `hpke`, `chacha20poly1305`, `chacha20`, `aes`, `aes-gcm`, `aead`, `x25519-dalek`, `ml-kem`, `x-wing`, `crypto_box`, `crypto_secretbox`, `dryoc`, `libsodium-sys`, `openssl`, `age` or `ring`. Guard: test: `the_relay_never_links_a_decryptor` (Task 4).
- All cryptography is in `brain-seal`: sealing, wraps, identity signatures, padding, the membership rules and the join and recovery codes. It does no input or output, opens no database and depends on no `brain` crate; its ids are plain byte arrays. It has its own `README.md`, `DESIGN.md`, published vectors and fuzz targets, and is `publish = false` until the Task 19 review is recorded. It is labelled not independently audited, and nothing says it was audited unless a paid audit exists. Guard: test: `brain_seal_depends_on_no_brain_crate` (Task 2), test: `nothing_claims_an_audit` (Task 20).
- Nothing a relay stores or names holds a file name, path, folder name, note text, plaintext hash, person or computer name, or client time. The design's words: "zero plaintext paths/names/mtimes or convergent hashes on server". Guard: test: `nothing_the_relay_holds_is_readable` (Task 12).
- A member learns nothing about a folder it was not granted: not that it exists, not when it is written, not how many there are. Guard: test: `a_socket_is_told_only_of_logs_its_proven_keys_may_read` (Task 5), test: `a_member_learns_nothing_of_an_ungranted_folder` (Task 11).
- No release carries team sync before the review in Task 19: the tool, the commands, the daemon thread and the crate link sit behind the `team-sync` cargo feature of `brain`, off by default until Task 20. Guard: test: `the_default_build_has_no_team_sync` (Task 7).
- Team sync needs no terminal left open: the installed brain's daemon, which runs it, starts by itself and comes back after a restart or a crash, on every system a team runs on, before anyone outside the project makes a team (ruled 22 December). Guard: Task 19b.
- Every blob and the sealed part of every payload is padded with Padmé and a 4096 byte floor: the padded size is the stored length less the fixed envelope. Guard: test: `a_one_byte_note_and_a_four_thousand_byte_note_store_the_same_size` (Task 2), and Task 12's proof asserts it of every stored blob and sealed part.
- Every public key encryption uses the hybrid KEM. No wrap or join message is ever sealed to X25519 alone, and an unknown suite byte is refused. Guard: test: `an_x_wing_wrap_matches_the_published_vector` (Task 2), test: `an_unknown_wrap_suite_is_refused` (Task 2).
- No secret prints through `Debug` and every key type zeroes on drop. Guard: test: `secrets_do_not_print` (Task 2), test: `join_secrets_do_not_print` (Task 10).
- After setup brain opens no window the person did not ask for: a newly shared folder and every sync problem show in `brain status`. Guard: test: `nothing_opens_a_window_unasked` (Task 11).
- Idle sync costs nothing: with no change anywhere it makes no request and its threads wake on no timer. Guard: test: `an_idle_sync_makes_no_request_and_no_timer_wakeup` (Task 11), which fails the build.
- Sealing, signing and opening run on the sync threads, never on the daemon's loop or a tool call. Guard: test: `a_save_is_not_held_by_a_slow_relay` (Task 11).
- Every identity signature verifies only if its Ed25519 and ML-DSA-65 parts both verify, and an unknown suite byte is refused. Guard: test: `a_signature_with_either_half_broken_is_refused` (Task 2).
- A client accepts a key, a member or a grant only from a control operation signed by a computer that log's state authorises for it; a missing, unknown or unsigned input is refused, never defaulted. Guard: test: `an_operation_the_roster_does_not_authorise_is_refused` (Task 3).
- Nothing leaves the computer until the person says yes in a window that names what leaves: the team on create and join, the computer and its folders on approve, the folder on share. Guard: test: `no_request_is_sent_before_the_yes` (Task 11).
- Never synced, in either direction: anything outside a chosen folder, hidden and `_` files and folders, links, the save folder, the archive and memory folders, anything `brain_note::sharing::named_private` names or `brain_note::disclosure` does not call shared (inbox, private folders, `visibility: private`), and any file that `brain_note::holds_secret` matches. One function decides it for send and receive, and `share` also goes through `share::resolve`. Guard: test: `excluded_files_are_never_sealed` (Task 8), test: `an_excluded_path_is_never_written` (Task 8).
- Sync never deletes a person's file, with one exception: after a verified removal, the removed computer deletes the copies it received (Task 14). A file it first saw on its own disk is an original and is never deleted. A teammate's delete still moves the file into the vault's archive folder. The exception bends `VISION.md` principle 6 accepted by the maintainer (Calls 9). Guard: test: `a_teammates_delete_archives` (Task 8), test: `a_note_this_computer_wrote_is_never_wiped` (Task 14), test: `a_refusal_alone_deletes_nothing` (Task 14).
- A release before this one keeps working on the same data folder: sync state lives in a new file, `sync.db`, and `config.toml` gains no key. Guard: test: `sync_state_is_a_file_of_its_own` (Task 7).
- The recovery kit and join codes never enter a model conversation: they are shown and typed in the system's own window on macOS, Windows and Linux, or, where there is no screen (and on Windows and Linux until their windows exist, Task 9b), at a terminal prompt that refuses to run without a terminal. That refusal stops an ordinary tool call, not a session that uses its shell to make itself a terminal, which could read the kit or answer a question there; `docs/limits.md` says so (see Call 16). Guard: test: `no_tool_reply_holds_a_code_or_the_kit` (Task 11), test: `a_code_prompt_without_a_terminal_is_refused` (Task 9b).
- Secrets live in the system's own store, through one `brain-platform` interface. A release build never falls back to a file: with no store, create and join refuse and status says why. Guard: test: `a_release_build_with_no_secret_store_refuses` (Task 9).
- Every step that tests `brain` runs `scripts/test.sh -p brain --features team-sync`; without the feature the new tests are not compiled.
- A relay ticket is not authority: a removed device may still hold one, and only the access list admits a request. Guard: test: `an_unsigned_or_unlisted_request_reads_nothing` (Task 5).
- Each task is its own pull request of under 800 changed lines, split further if it grows. New behaviour goes in new modules; `mcp.rs`, `cli.rs` and `daemon.rs` gain only the call into them. Guard: `git diff --shortstat` read at each task review.
- No key, ticket key or token is committed. Test fixtures build secrets at run time. Guard: the repository's gitleaks scan.

### Codebase care

- **Layering:** `ARCHITECTURE.md`, section Layers. New order in `crates/brain-repo-rules/tests/source.rs` `LAYERS`: `brain-report`, `brain-seal`, `brain-wire`, `brain-platform`, `brain-note`, `brain-index`, `brain-hours`, `brain-release`, `brain-serve`, `brain-reflex`, `brain-sync`, `brain-relay`, `brain`, `brain-usage`.
- **Patterns to follow:**
  - A Worker is a natively tested library plus a `wasm32` shell: `crates/brain-usage/src/lib.rs`, `crates/brain-usage/src/shell.rs`, `crates/brain-usage/wrangler.toml` (observability off).
  - Only `brain-platform` writes files (`write_atomic`, `replace_unchanged`, `archive`), reads the clock and branches on the operating system.
  - Every SQLite file is opened by `brain_index::db::open` with a `Migrations` namespace; file names live in `crates/brain-index/src/files.rs`.
  - Only `brain` lists an HTTP client. `brain-sync` takes a `Transport`.
  - A window that asks one question: `brain_platform::dialog::ask`, and the request-file hand-off to the daemon in `crates/brain/src/share.rs`.
- **Invariants:**
  - One canonical byte encoding per signed thing, with its own domain string. Prevents: a signature replayed as another kind. Binds: T1, T3, T10, T14, T16.
  - Every request and reply body is a type in `brain-wire`, spelled once. Prevents: a client and relay that each guess the shape. Binds: T1, T5, T7, T10, T14.
  - Every id is 16 bytes written as 32 lowercase hex, in tickets, paths, rows and keys. Prevents: the old branch's two spellings of one id. Binds: T1, T5, T7, T11, T18.
  - A batch is checked whole, then written inside one storage transaction. Prevents: a half written entry. Binds: T5, T6.
  - The relay uses its own clock for freshness and expiry; a client clock never orders anything. Binds: T1, T5, T17.
- **Registry classes:** read `CODING_STANDARDS.md`. "A config or state change is safe while the last released daemon still runs" binds T7 and T11. "A derived copy names every later change of its source" binds T8: the synced copy on a teammate's computer is edited, removed, returned or moved, and each has a test.
- **Docs that move with the code:** `ARCHITECTURE.md` (Layers, Processes), `docs/commands.md`, `docs/features.md`, `docs/limits.md`, `SECURITY.md`, `docs/planned.md`.

## Review Focus

- A relay serves an older head, or a different entry at a sequence already seen: the client keeps what it has, writes nothing and says the server disagrees. Pinned in Task 7.
- The shared folder is missing (disk unmounted, folder renamed): no delete is sent to anyone. Pinned in Task 8.
- The process dies between recording a teammate's note and writing it, or between writing it and marking it written: the next pass makes no conflict copy, sends nothing back and deletes nothing. Pinned in Task 8.
- Two names that differ only in case or Unicode form arrive on a Mac: neither overwrites the other. Pinned in Task 8.
- The computer's clock is more than a minute off: the person is told the clock is wrong, not that they are offline. Pinned in Task 7.

## Second executor

- CI runs the tests on Linux and Windows as well as macOS: the folder tests run there unrouted and check the same facts; only the Keychain path is macOS alone, covered by Task 9's Live check.

## Not Built

- Passkey unlock: the design calls it a convenience; the recovery kit and a second owner cover recovery. Decided (Calls 3).
- Streaming AEAD, attachments, presigned upload URLs, folder snapshots: this version syncs Markdown up to 1 MiB a file; a larger file is left out and named in status.
- MLS, Keyhive, CRDTs: the design says skip them.
- Removing superseded blobs from R2, and pruning a log: every save stores the whole note again, and a log is replayed from its first entry. A first sync skips the old versions (Task 7).
- An inbox workflow: appends by several writers to one note merge (Task 15); there is no separate inbox note or queue (Calls 8).
- More than 200 devices in a team: `AddDevice` refuses the next one (removed computers do not count), which keeps every control entry under the relay's entry limit.
- A relay check of an owner's signature on access writes: the access list only gates ciphertext, and the key and the identity come from one seed, so it would guard little and prevent nothing the relay's operator can do.
- More than one team on one computer.
- Post-quantum relay credentials: access keys, requests, entry framing and tickets stay Ed25519. They admit a request and hide nothing, and forging one needs a quantum computer working at that time.
- ML-KEM-1024 and ML-DSA-87: this version is X-Wing (ML-KEM-768) and ML-DSA-65. CNSA 2.0, the NSA profile for US national security systems, asks for the larger sets, so this version does not claim it.
- Argon2: the recovery kit is 256 random bits, so nothing is stretched. The kit is the ported base32 groups, not words and a QR code. The rule for later: a key derived from a passphrase or password uses Argon2id, never HKDF, which is only for inputs that are already uniformly random.
- Offline sub-delegation tokens (`biscuit-auth`): the design puts them in its second version.
- A server-side AI connector over encrypted folders: it would need the keys. AI access stays on each person's computer.
- A file fallback for secrets on a machine with no secret store.

## Live check

- Task 6: a write that fails halfway inside `storage().transaction` leaves no row on a deployed Durable Object.
- Task 6: an R2 `put` with a wrong `sha256` is refused by a deployed bucket, and the same bytes put twice succeed.
- Task 9: the Keychain stores and returns the device seed from the signed release binary, and after an update, with no prompt, and while the screen is locked. The item is not synchronisable and never appears in iCloud Keychain.
- Task 6: one request doing 500 R2 operations succeeds on a deployed Worker, and a socket left idle for an hour is still open and still hibernating.
- Task 14: a wipe on a real Mac.
- Task 11: in a real session, asking to share a folder with a teammate reaches `team_sync`, and the create, invite and approve windows work on a real screen.
- Task 13: two Macs and a Windows server share a folder through the staging relay, and the Cloudflare dashboard (R2 objects, Durable Object tables, logs) shows nothing readable.

## Demo pass criteria

All five must hold in Task 13 for the demo to pass.

1. A write wakes the computers that may read that log, which pull at once; a computer back online learns what changed in one exchange.
2. An edit on one Mac shows on another within 2 s at the 95th percentile on ordinary broadband.
3. A first sync of 10,000 notes takes under 60 s.
4. Idle, sync uses near no CPU and adds no timer of its own; a CI test with an injected clock and a wake counter fails the build if it does. The daemon keeps its one second wake, and nothing in sync makes it answer more slowly than that.
5. No window after setup unless asked for, conflict copies only when two computers changed the same version, status in `brain status`, cryptography off the daemon's loop.

## Requirement: one door to the notes

Set by the maintainer on 19 December: an organisation's default becomes cloud sync with end-to-end encryption, and in that default a session reaches notes only through the `brain` binary, never the files.

**This plan does not meet it yet.** Encryption hides the notes from the relay and does nothing on the person's own computer: a synced folder holds ordinary Markdown files (Task 8), and any session running as that person can read and write them. What the plan gives towards it: sync itself reads and writes only through `brain`, what arrives from a teammate reaches a search inside the note fence, and an agent's write made through `brain` is labelled (Task 11). None of that stops a direct file read or write.

**What meeting it takes, none of it in the tasks or dates below:**
1. A `brain` tool or command for every read and write a session does by hand today.
2. A hook in each harness that refuses a direct read or write under a synced folder and names the `brain` call to use. The write half is being built outside this plan; reads need the same.
3. The words used for it. A hook stops a session that goes through the harness's file tools. It does not stop a shell command, another harness or other software running as the person, so nothing may say the files cannot be reached. A boundary that holds against those means notes encrypted on disk or owned by another system user, which changes how the person opens their own notes, and is not designed here.

`VISION.md` principle 5 is local first. This requirement keeps a full copy on each computer, but a default that syncs, and notes a person's own tools are steered away from, are for the maintainer to reconcile with it. `VISION.md` is not edited.

## Hosted brain

**On hold since 19 December.** The maintainer's later leaning, not yet a decision: a person brain is set up for runs it on a Mac mini they own, at their site, which is an ordinary computer in this protocol and needs none of the tasks below. The operator's machines would receive only what that person sends with a share action, which is not designed. Keeping sensitive processing unreadable even by the operator stays the attested enclave on server hardware (H7), with no date, and nothing published says otherwise. No hosted design starts until the maintainer decides. What follows is the hosted shape as first answered.

Decided by the maintainer on 19 December: a person who cannot run brain locally gets a hosted one. It is one more computer in the same protocol, run by the operator, with a zip export of the whole brain. Brains people run themselves are unchanged and stay end-to-end encrypted. This section is an outline: nothing in it is designed or read by a second reader, so nothing is built from it yet.

**What may be said.** A hosted brain is not end-to-end encrypted from its operator. Data at rest, backups included, is to be unreadable without a key the person holds. While it runs, the notes are plaintext in memory, and an operator with root on the server can read them and can avoid any access log. The product says this. Nothing says the operator cannot read a hosted brain until an attested enclave is built and reviewed.

**Vision.** It bends principle 5 (local first): the person's notes live on a server, on their say. It bends principle 1: brain holds a store for a person who may have notes elsewhere. It serves principle 3 (no local install, no command). Principle 8 binds the words above. `VISION.md` is not edited.

| New task | What it is | Lane days (weak) |
|---|---|---|
| H1 | brain runs headless on a Linux server, one isolated instance for each person | 1 |
| H2 | the whole data folder, keys and indexes included, on an encrypted volume opened by the person's key; a restart locks it | 2 |
| H3 | sign in, and the tools served to sessions over HTTPS (brain has no network server today) | 2 |
| H4 | join, share and removal approved on a signed in page, in place of windows | 1.5 |
| H5 | zip export of the whole brain | 0.5 |
| H6 | a log of operator access the person can read, with what it does not catch | 1 |
| H7, later | an attested enclave, so the operator cannot read memory either | not estimated |

Changes to the tasks above: 4 and 12 say what the operator reads on a hosted brain; 9 gains a key store for a server; 10 and 11 take an approval that is not a window. Open design question for H2: a locked brain neither syncs nor answers, so who unlocks it after a restart.

## Handoffs

- Maintainer: the staging deploy in Task 6 is agreed (18 December). It still needs a route, an R2 bucket and a ticket signing key held outside the repository.
- Maintainer: tickets for real teams come from an account service that is not in this repository (Task 18). Until it exists a ticket is minted by hand.
- Maintainer: two Macs and a Windows server for Task 13, and the answer if Task 9's Keychain probe is refused.
- Maintainer: ask people outside the project to read the cryptography (Task 19). No release carries team sync before that is recorded. A paid audit is not a condition of release.

## Library contract

`worker` 0.9.0, `hpke` 0.15.3, `apple-native-keyring-store` 1.0.3 and `windows-native-keyring-store` 1.1.0, read from their sources.

| question | answer | library file:line |
|---|---|---|
| Is there a synchronous storage transaction? | No binding. `Storage::transaction` hands its closure a `Transaction` with key and value methods only, and Cloudflare documents `transactionSync` for SQL rollback. Task 6 binds `transactionSync` itself over `as_raw()` | worker-0.9.0/src/durable.rs:673 |
| How does SQL take values and report failure? | `exec(query, bindings)` returns `Result<SqlCursor>` | worker-0.9.0/src/sql.rs:201 |
| Can R2 check the content against the key? | `put(..).sha256(bytes)`; no conditional put is needed because equal keys mean equal bytes | worker-0.9.0/src/r2/builder.rs:210 |
| What does a conditional put return on a miss? | `Ok(None)`, not an error | worker-0.9.0/src/r2/builder.rs:234 |
| Does X-Wing reject an all zero X25519 secret? | Only as `XWingRejectNonContrib`, which this plan uses; plain `XWing` accepts it | hpke-0.15.3/src/kem/xwing.rs:297-370 |
| Is X-Wing in the pinned `hpke`? | Yes: `XWing` and `XWingRejectNonContrib`, KEM id 0x647a, behind the `mlkem` and `x25519` features | hpke-0.15.3/src/kem/xwing.rs:153, 168, 297, 300; src/kem.rs:35 |
| What sizes does X-Wing have? | Private key 32 bytes (a seed), public key 1216, encapsulated key 1120 | hpke-0.15.3/src/kem/xwing.rs, the `OutputSize` impls |
| Is the X-Wing code audited? | No. `x-wing` 0.1.1 and `ml-kem` 0.3 say they were never independently audited; `hpke` has had no paid audit. No advisory is listed for the three on osv.dev (18 December 2026) | x-wing-0.1.1/README.md:30-34; ml-kem-0.3.4/README.md:44-48 |
| Is there a published vector for our exact suite? | Yes: base mode, KEM 0x647a, KDF 1, AEAD 3 | rust-hpke repository, test-vectors/pq-6433c8f.json (not in the crate package) |
| Is `ml-dsa` audited? | No. Its advisories on osv.dev are fixed in releases before 0.1.0. ML-DSA-65 has a 1952 byte public key and a 3309 byte signature (FIPS 204) | ml-dsa-0.1.2/README.md:27-31; its build beside `ed25519-dalek` 2 is not compiled yet |
| Does HPKE's one shot seal need our randomness? | No; it panics if the system source fails | hpke-0.15.3/src/single_shot.rs:106 |
| Does `ml-dsa` zero its keys by default? | No: it needs the `zeroize` feature, which this plan turns on. Read in 0.1.2; 0.1.3 is to be read when it is added | ml-dsa-0.1.2/Cargo.toml |
| What does a refused request mean to the client? | 413 halves the batch and, at one change, leaves that file out and names it; 429 arms one retry; the same refusal 5 times stops and shows in status | this plan, Task 7 |
| Do ML-DSA or X-Wing have a paid audit? | No, and this plan claims none | rows above |
| Which store reaches the macOS data protection keychain? | `apple-native-keyring-store` with `protected`, which calls `use_protected_keychain` and takes the access policy as a modifier | apple-native-keyring-store-1.0.3/src/protected.rs |
| Does a Windows credential stay on its machine by default? | No: the default persistence is `Enterprise` | windows-native-keyring-store-1.1.0/src/store.rs:121 |

`hpke` brings `x25519-dalek` 3, `sha2` 0.11, `x-wing`, `ml-kem` and the SHA-3 crates. All keys are used through `hpke`'s own types, so no second direct dependency is added. X-Wing follows IETF drafts that are not yet an RFC: the version stays pinned in the lockfile, the vector test fails if the bytes change, and a change ships as a new suite byte.

**What the larger keys cost.** A wrap is 1169 bytes (suite byte, 1120 byte encapsulated key, 32 byte key, 16 byte tag), where X25519 alone was 81. So each computer costs 1169 bytes per log per epoch. A computer record in a log is about 5.3 KB: the X-Wing key adds 1184 bytes and the ML-DSA key 1952. Each entry of up to 200 changes carries one 3374 byte signature inside its padded payload. A team is capped at 200 computers, well under the roughly 435 wraps one entry holds within the 524288 byte entry limit. A grant of a whole folder to many computers at once is split over entries so that none passes that limit. Entries are padded to at least 4096 bytes. File blobs do not change.

## Calls for the maintainer

Decided on 18 December:

1. The pseudonym design (differences 1 to 3): accepted. One access key per computer, on the per-log access lists. The relay can therefore link a computer across folders, also in a dump of its storage; it sees no names, paths or contents.
2. A relay that colludes with a removed device and hides every newer entry can keep one member sealing under the old key. A removed owner with the relay could also make folder logs, add devices and rotate keys for that member, a removed writer could put files into that member's folder, and a removed owner could make that member's computer believe it was removed and wipe. No client-only fix exists. No roster checkpoint expires: the limit is published.
3. No passkeys, streaming encryption or `argon2` in this version.
4. Files holding a secret are not synced to teammates.
5. A write is labelled `Agent` when a brain hook or `capture` recorded it, and `Unrecorded` otherwise. Nothing says a person typed it.
6. Only owners add devices.
7. The relay's access lists show, in plain view, one random public key per computer with its right and expiry in each log, so the dashboard shows how many computers and admins each log has and which logs share a computer, though no name. Task 13 records what they show.
8. Appends merge into one note, with no separate inbox queue. Edits to different lines merge too (Task 15). The note sits in a folder the person put in sync.
9. Wipe on removal deletes only the copies received that still match what sync last wrote; originals, and files changed or added since, are left. The `accept` window says so in plain words, that yes is the consent, and the receipt cites it. The archived copy of a note a teammate deleted is kept (Task 14 names it); whether the wipe should delete the unchanged ones too is asked, and they are kept until it is ruled. This bends `VISION.md` principle 6, accepted on the record: keeping a company's data safe outranks keeping company data on an employee's computer. `VISION.md` is not edited.
10. The daemon's one second wake is the slowest it may answer. Sync adds no timer of its own.
11. A team removal is one step: the relay cuts the key from every log (Task 5). No second access table. Slots and the folder cap are gone.
12. Partner access is in this version, as an end date on a grant to one folder (Task 17).

Also decided: the relay checks no identity signature on access writes (it checks access key co-signatures, Calls 15); the published claim is that a forged grant opens nothing and a forged removal never wipes. Owner level changes need a second owner's yes when the team has two or more owners. The staging deploy of Task 6 is a yes.

13. With exactly two owners, the recovery kit, typed in a window, gives the second yes when one removes or demotes the other. A new kit needs it too. Whoever holds the kit decides between two owners: the window that adds a second owner says to hand them a copy, and `docs/limits.md` says so.
14. The second yes covers the team log only. A folder log is judged by itself, so one stolen owner computer can take a folder for good, the recovery kit included; the cure is a new folder from a surviving copy, and `docs/limits.md` says so. An owner's computer is never wiped on a folder `Revoke`. Condition: a stolen owner computer's keys must be revocable safely (Calls 15).

15. Revoking a stolen owner computer: every owner level change takes two distinct authorities, on the team log and on every folder log (the section Two authorities). An authority is an owner (all of one owner's computers together) or the recovery kit. It replaces the second yes rules of 13 and 14 where they differ.

Decided on 22 December. These replace the kit window of Tasks 10 and 11 and the separate `accept` press of Task 11 where they differ. Neither is built.

- The recovery kit is never shown on screen. One window offers two ways to keep it: copy it into a password manager and paste it back, or print it and type the check characters printed at its foot. brain clears the clipboard before it asks for the paste. It is still never written to a file.
- Joining keeps both codes. The `join` press also accepts the folders already shared, so its window says where they are kept and that removal deletes the received copies; that press is the consent of 9. A folder shared later arrives in the same place without another press.
- Two authorities (15) is to be built. Restore on two authorities, removing a computer and a computer that was off through a change are each tried in a throwaway build before the dates are set again.

Open:

16. One door to the notes (see the Requirement section). Is a refusal by the harness enough, or must the files be out of a session's reach on the computer itself? Recommended: the refusal first, said as exactly that; the harder boundary as its own design.

## Estimates and order

ESTIMATE, with a weak basis: the old branch's 7,700 lines were written in about a day, and review and live checks have cost more than writing since. A lane day is one lane's build day with its review rounds, counted here as 8 hours of running time. With lanes running 24 hours a day, 8 hours of work is 8 hours on the clock. That conversion has not been measured.

Each task's pull request gets one review read by the model that did not write it and one by a second vendor's model, checked by the plan owner before it merges; a whole branch review happens at the demo and at landing.

**Freeze first, then fan out.** Tasks 1, 2 and 2b run in one lane, in order. After them every body type, every public signature, every encoding and every vector is on `main` (the join and kit layouts excepted, Task 10), so the other lanes build against stubs and fakes. A change to a frozen interface is its own small pull request that every open lane rebases on. Lanes run as cloud sessions, each with its whole brief in its prompt, and report by pull request. Task 14 changes the daemon module Task 11 creates, so it starts after it, and Task 12 does too.

| Stage | Lane | Tasks | Days | Hours on the clock |
|---|---|---|---|---|
| Freeze | one | 1, 2, 2b | 4 | 32 |
| Fan out | relay | 5, 6, 4 | 3.75 | 30 |
| | members | 3 | 2 | 16 |
| | folders | 8, then 15 | 1.5 + 0.4 | 15 |
| | key stores and windows | 9, 9b | 2.75 | 22 |
| | join | 10 | 1.5 | 12 |
| | client sync | 7 | 1.75 | 14 |
| | daemon | 11 | 3 | 24 |
| After the daemon | removal | 14 | 2.5 | 20 |
| | proof | 12 | 0.75 | 6 |
| Join up | one | the `brain` tests that need client and relay together | 1 | 8 |
| Live | one | 13 | 1.6 | 13 |

The critical path to the demo is freeze (32), daemon (24), removal (20), join up (8) and the live proof (10): **97 hours**. All demo work is about 26 lane days; Tasks 15 to 20 add 5.4, so about 31 in all.

**Demo on Tue 22 December, with no margin** (decided 18 December). Three computers, two Macs and a Windows server, sync through staging, each with its key in the system's own store. 97 hours from Friday evening ends on Tuesday afternoon. The terminal prompt half of Task 9b is part of the demo; the PowerShell and zenity windows follow it. It needs, from the maintainer: by Sun 20 December `Brain.app`; by Mon 21 December at 10:00 the second Mac logged in to a desktop session and a first remote desktop login to the Windows server; on Tue 22 December about an hour with all three. Done on 18 December: the staging bucket, the ticket key and the Windows server; the route comes with the Task 6 deploy. Credential Manager is probed on the Windows server on Mon 21 (Task 9, Step 3c): if it fails, the demo is two Macs on Tue 22 and Windows joins on Wed 23. The other decisions of 18 December are not repriced in the table: slots leave, the relay's cut and the second yes arrive, and only the second yes (Tasks 3 and 16, perhaps half a day) is thought to be more than it saves.

**One public release, with Two authorities, about Friday 8 January** (ruled 19 December). Team sync, Tasks 1 to 17 with the Two authorities rules, is built by Monday 28 December behind the off by default `team-sync` feature (ruled 19 December), and reaches `main` as its pull requests clear, not in one merge at the end. The readers outside the project review one protocol, the one with the rules of that section.

**Two authorities (Calls 15), estimate with a weak basis: 30 to 50 lane hours.** Task 2c 5, owner set and push in the relay 9, roster and void 12, windows and removal flows 8, tests and documents 6, at the middle. None of it goes into the demo build. Task 2c waits for a cold read that finds no hole.

After the demo, Tasks 15, 16, 17, 19 and 20 are about 4.7 lane days, and the release does not wait for Task 18 (tickets minted by hand until the account service's contract is written).

The demo shows both proofs, three computers syncing, a folder a member cannot learn of, and a removal: the removed computer is refused, deletes the copies it received and reports it. The deletion is best effort: a computer that never connects, or runs other software, keeps what it had. Do not promise a client more than that.

---

### Task 1: The wire crate

**Files:**
- Create: `crates/brain-wire/Cargo.toml`, `crates/brain-wire/src/lib.rs`, `crates/brain-wire/src/entry.rs`, `crates/brain-wire/src/request.rs`, `crates/brain-wire/src/ticket.rs`, `crates/brain-wire/src/body.rs`
- Create: `crates/brain-wire/tests/it/main.rs`
- Modify: `crates/brain-repo-rules/tests/source.rs`, `Cargo.toml`, `ARCHITECTURE.md`

Ports the branch's `brain-log` framing, signing, strict verification, signed request and ticket, with the edits below.

**Interfaces:**
- Produces:
  - `struct Id(pub [u8; 16])` with `Id::hex(&self) -> String` and `Id::parse(&str) -> Result<Id, Refused>` (exactly 32 lowercase hex).
  - `struct Entry { suite: u8, org: Id, log: Id, seq: u64, prev: [u8; 32], epoch: u32, author: [u8; 32], blobs: Vec<[u8; 32]>, payload: Vec<u8>, signature: [u8; 64] }` with `header_bytes` (which includes `blobs`), `to_bytes`, `from_bytes`, `sign(&SigningKey)`, `verify()`, `hash() -> [u8; 32]`.
  - `Entry.signature` is 64 bytes, made with the access key. The identity signature types are in `brain-seal` (Task 2); the relay never reads one.
  - `struct Head { seq: u64, hash: [u8; 32] }` and `Head::extend(&mut self, &Entry) -> Result<(), Refused>`.
  - `struct Request { method: Method, path: String, headers: Vec<(String, String)>, body: Vec<u8> }`, `struct Response { status: u16, body: Vec<u8> }`.
  - `fn sign_request(&SigningKey, &Request, ts_ms: u64, nonce: [u8; 16]) -> String` and `fn verify_request(&Request, now_ms: u64) -> Result<([u8; 32], [u8; 16]), Refused>` (window 60000 ms).
  - `struct Ticket { org: Id, not_after_ms: u64 }` with `Ticket::sign(&SigningKey) -> String`, `Ticket::verify(&str, &VerifyingKey) -> Result<Ticket, Refused>` (the signature only), `Ticket::ended(&self, now_ms) -> bool` (an ended ticket still reads the team log, so the caller decides) and `Ticket::org_unverified(&str) -> Result<Id, Refused>` for a client, which holds no ticket key.
  - `enum Refused` with `fn status(&self) -> u16`.
  - `enum Right { Read, Write, Admin, Recover, Removed { until_seq: u64, hash: [u8; 32] } }` (the hash of the entry at `until_seq`, so a removed key can be told a capped head), `const FRESH_MS: u64 = 60000`, and the body of every refusal, `enum Code { Clock, Ticket, Unlisted, Conflict, TooLarge, Rate, Bad, Gone, NotFound }`, so a client can tell them apart. `POST /entries` answers 200 with an empty body and 409 with `Conflicted`; every other refusal is a `Code`.
  - In `body.rs`, one type and one encoding for every body: `struct Listed { key: [u8; 32], right: Right, not_after: Option<u64> }`; `struct AccessWrite { replaces: u64, epoch: u32, keys: Vec<Listed> }`; `struct Commit { entries: Vec<Entry>, access: Option<AccessWrite> }`; `struct AccessState { version: u64, epoch: u32, keys: Vec<Listed> }`; `struct Page { entries: Vec<Entry>, more: bool }`; `struct Conflicted { head: Head, version: u64 }` (the 409 body); `struct Blobs { blobs: Vec<Vec<u8>> }`; `struct Want { hashes: Vec<[u8; 32]> }`; `struct Got { blobs: Vec<Vec<u8>>, omitted: Vec<[u8; 32]> }`; `enum ServerMsg { Challenge([u8; 32]), Heads(Vec<(Id, Head)>), Head(Id, Head) }`; `struct Prove { key: [u8; 32], signature: [u8; 64] }`; `struct Report { log: Id, head: Head, access_version: u64, readers: Vec<Listed> }` and `struct Cut { key: [u8; 32], restore: bool, version: u64 }` (both between objects; `version` is the team log's `access_version`); `struct ReceiptBody { sealed: Vec<u8> }` (at most 8192 bytes). `struct JoinOpened { n: u64 }` (the reply to `POST /join`); `struct Stored { hashes: Vec<[u8; 32]> }` (the reply to `POST /b`); `struct Receipts { receipts: Vec<(u64, ReceiptBody)>, removed: Vec<KeyAt>, first_refused: Vec<KeyAt> }` with `struct KeyAt { key: [u8; 32], until_seq: u64, at_ms: u64 }` (the reply to `GET /removed`: each receipt with when it arrived, and for each removal the key, its `until_seq` and a time, all times in milliseconds on the relay's clock); the join bodies of Task 10 (request, challenge, reveal, welcome, done, refuse, hold, and `Joins`, the list an Admin reads), sealed parts opaque here; and the recovery bodies of Task 16, `RecoveryAct` (started, veto, release) and `RecoveryState`, with `ServerMsg::Recovery(RecoveryState)`, pushed to every member's socket because a started recovery moves no head; it names no log, being the team log's recovery. `RecoveryState { release_ms: Option<u64> }` is when the relay will first take a release, none when no recovery waits; `RecoveryAct` tags are Started 0, Veto 1, Release 2. The join state a joiner reads carries `expires_ms` (relay clock) and `refused`, with the challenge, its time and the challenger's key as one optional struct; `JoinDone { proof: Vec<u8> }` is opaque here (Task 10 says what it signs, and an empty or unchecked proof is not finished); `JoinRefuse` and `JoinHold` are empty, the request number being in the path. Each with a vector.

- [ ] **Step 1: Write the failing tests**
  - `an_entry_round_trips_and_verifies`: `from_bytes(to_bytes(e)) == e`; flipping any one byte fails `verify` or `from_bytes`.
  - `a_length_that_would_wrap_is_refused`: a length prefix of `u32::MAX` gives `Err`, no panic.
  - `a_head_takes_only_the_next_entry`: wrong `seq`, wrong `prev` and a repeat are `Err`.
  - `a_request_is_bound_to_method_path_body_time_and_nonce`: changing any one fails; `ts` 61 s from `now` is `Refused::Stale`.
  - `an_id_has_one_spelling`: uppercase hex, base64url and 31 characters are refused.
  - `a_ticket_for_another_key_or_past_its_end_is_refused`.
  - `every_refusal_has_its_code`.
  - `every_body_has_one_encoding`: each type in `body.rs` round trips, a trailing byte is refused, and its bytes match a vector written in the test.
- [ ] **Step 2:** `scripts/test.sh -p brain-wire` fails to compile.
- [ ] **Step 3:** Implement. `from_bytes` uses `checked_add`. Domain strings: `brain entry v1`, `brain request v1`, `brain ticket v1`, `brain socket v1`. No clock and no kind in the header. No `getrandom` and no clock reads: callers pass both.
- [ ] **Step 4:** `scripts/test.sh -p brain-wire -p brain-repo-rules` passes; `cargo clippy -p brain-wire --target wasm32-unknown-unknown -- -D warnings` passes.
- [ ] **Step 5:** Commit `feat: signed wire records for team sync`.

### Task 2: Sealing

**Files:**
- Create: `crates/brain-seal/Cargo.toml` (`publish = false`), `crates/brain-seal/README.md` (says it is not yet audited), `crates/brain-seal/DESIGN.md`, `crates/brain-seal/src/lib.rs`, `crates/brain-seal/src/seal.rs`, `crates/brain-seal/src/keys.rs`, `crates/brain-seal/src/pad.rs`, `crates/brain-seal/fuzz/` (targets for `open_file`, `open_payload`, `unpad` and `unwrap`)
- Create: `crates/brain-seal/tests/it/main.rs`, `crates/brain-seal/tests/it/seal.rs`
- Modify: `Cargo.toml`, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`)

Ports only `random()` from the branch's `crypto.rs`. Nothing else from that file.

**Interfaces:**
- Consumes: nothing from brain.
- Produces:
  - `struct IdentitySignature { suite: u8, ed25519: [u8; 64], ml_dsa: Box<[u8; 3309]> }` (3374 bytes encoded) and `struct IdentityPublic { ed25519: [u8; 32], ml_dsa: Box<[u8; 1952]> }` (1984 bytes), with their one encoding, and `IdentityPublic::hash()`, the SHA-256 of that encoding alone, which every inviter and joiner hash is. Each half signs the same domain and message: Ed25519 over the domain's length, the domain and the message; ML-DSA-65 over the message with the domain as its FIPS 204 context string.
  - `struct DeviceSeed([u8; 32])` with `random`, `from_bytes` and `to_bytes` (zeroizing, for the secret store and the kit), and `IdentityKey::public()`; sealing takes its nonces through a `testing` seam so a vector can be driven; the vectors live in `crates/brain-seal/DESIGN.md`; `DeviceSeed::identity(org) -> IdentityKey` (an Ed25519 key and an ML-DSA-65 key, from distinct HKDF outputs; `ml-dsa` with its `zeroize` feature), with `IdentityKey::sign(domain, msg) -> IdentitySignature` and `fn verify_identity(&IdentityPublic, domain, msg, &IdentitySignature) -> Result<()>`; `DeviceSeed::access(org) -> SigningKey`; `DeviceSeed::wrap_key(org) -> (WrapSecret, WrapPublic)` (all derived with HKDF over the org id and distinct info strings; `WrapSecret` is the 32 byte X-Wing seed, `WrapPublic` its 1216 byte public key, so the stored device seed does not grow).
  - `struct EpochKey([u8; 32])`, `EpochKey::random()`, `to_bytes(&self) -> Zeroizing<[u8; 32]>`, `EpochKey::from_bytes(&[u8; 32])` and `TryFrom<&[u8]>` (`Malformed` unless 32 bytes), all public, since a log key is wrapped and unwrapped as bytes.
  - `fn wrap(to: &WrapPublic, ctx: &WrapCtx { kind: WrapKind, org: Id, log: Id, epoch: u32 }, secret: &[u8]) -> Result<Vec<u8>>` with `enum WrapKind { LogKey, Challenge, Reveal, Welcome }` and `fn unwrap(&WrapSecret, &WrapCtx, &[u8]) -> Result<Zeroizing<Vec<u8>>>`. Layout: suite byte `1` (X-Wing), 1120 byte encapsulated key, ciphertext with its tag; the suite byte and context are bound into the HPKE info.
  - `fn seal_back_link(new: &EpochKey, ctx: &BackCtx { org: Id, log: Id, epoch: u32 }, from_epoch: u32, old: &EpochKey) -> Vec<u8>` and `open_back_link(new, ctx, link)`, which returns `Result<(u32, EpochKey)>`, `from_epoch` first. Layout: suite byte `1`, `from_epoch` in 4 bytes (the epoch of the old key, part of the context), a random 24 byte nonce, a 32 byte commitment, ciphertext with its tag. The key is 32 bytes of HKDF-SHA256 (salt the nonce, input the new epoch key, info `brain/v1/back`, the suite byte and the context), the commitment the same under `brain/v1/commit` then `brain/v1/back`; the cipher is XChaCha20-Poly1305 with the stored nonce; the suite byte and context are the associated data; the old key is not padded. Every context is its fields in declaration order, integers big endian; `from_epoch` follows `epoch` as the last field of a back link's context.
  - `fn seal_file(&EpochKey, &FileCtx { org, log, epoch, file_id: Id }, plain: &[u8]) -> Vec<u8>` and `fn open_file(.., expected: [u8; 32]) -> Result<Vec<u8>>`, which checks the blob's SHA-256 against the hash in the signed payload before anything else. Layout: suite byte `1`, 32 byte file nonce, 32 byte commitment, ciphertext. The file key and AEAD nonce are 56 bytes of HKDF-SHA256 (salt the file nonce, input the epoch key, info `brain/v1/file`, the suite byte and the context), and the commitment 32 bytes of the same under `brain/v1/commit` then `brain/v1/file`; `seal_file` pads and `open_file` unpads; the commitment is checked in constant time before decrypting; the associated data is the suite byte, file nonce and context. No id is stored in the blob.
  - `fn seal_payload(&EpochKey, header: &[u8], plain: &[u8]) -> Vec<u8>` and `fn open_payload(..)`; layout: suite byte `1`, a fresh random 24 byte nonce, never derived from the header, a 32 byte commitment, ciphertext with its tag. The key is 32 bytes of HKDF-SHA256 (salt the nonce, input the epoch key, info `brain/v1/meta`, the suite byte and the header bytes), the commitment the same under `brain/v1/commit` then `brain/v1/meta`; the cipher is XChaCha20-Poly1305 with the stored nonce; the suite byte, nonce and header are the associated data. `seal_payload` pads and `open_payload` unpads. The commitment of a payload or a back link is checked in constant time before decrypting; an unknown suite byte is refused.
  - `fn padded_len(n: u64) -> u64` (saturating at `u64::MAX`); `fn pad(&[u8]) -> Vec<u8>` (a 4 byte big endian length, the bytes, then zeros to `padded_len`); `fn unpad(&[u8]) -> Result<Vec<u8>>`.

- [ ] **Step 1: Write the failing tests**
  - `padding_follows_padme_with_a_floor`: `padded_len(1) == 4096`, `padded_len(4096) == 4096`, `padded_len(4097) == 4352`, `padded_len(1_000_000) == 1_015_808`.
  - `a_one_byte_note_and_a_four_thousand_byte_note_store_the_same_size`.
  - `a_blob_opens_only_in_its_place`: another org, log, epoch, file id or key, or one flipped byte anywhere, is `Err`.
  - `the_same_note_sealed_twice_differs_everywhere`: the two blobs share no 16 byte run after the suite byte.
  - `a_wrap_opens_only_for_its_device_and_context`.
  - `a_wrapped_key_is_1169_bytes`.
  - `an_unknown_wrap_suite_is_refused`: suite byte 0 or 2 is `Err`.
  - `a_wrap_whose_x25519_part_is_a_low_order_point_is_refused`: the last 32 bytes of the encapsulated key replaced; the error asserted is the decapsulation one, so plain `XWing` fails this test.
  - `a_relay_that_serves_another_version_is_refused`: an earlier blob of the same file does not open against the newer hash.
  - `one_payload_sealed_twice_under_one_header_differs`.
  - `two_organisations_share_no_public_key`.
  - `a_signature_with_either_half_broken_is_refused`: one byte changed in each half in turn, the halves of two keys mixed, and suite byte 2.
  - `ml_dsa_65_matches_a_published_vector`: one NIST ACVP FIPS 204 signature verification case, copied with its source cited.
  - `a_seed_gives_the_same_identity_every_time`: a fixed seed and organisation give the public keys written in the test, so a changed key generation fails here and does not change every identity silently.
  - `keys_zero_on_drop`: each key type is `ZeroizeOnDrop`, asserted at compile time by a generic bound.
  - `secrets_do_not_print`: `format!("{:?}", ..)` of `DeviceSeed`, `IdentityKey`, `EpochKey` and `WrapSecret` holds none of their bytes in hex or decimal.
  - `the_published_vectors_open`: fixed key, nonce and plaintext give the exact bytes written in `crates/brain-seal/DESIGN.md`, for a blob, a payload and a back link.
  - `an_x_wing_wrap_matches_the_published_vector`: from `test-vectors/pq-6433c8f.json` of the rust-hpke repository, the base mode entry with KEM 0x647a, KDF 1, AEAD 3: the recipient key opens the encapsulated key and first ciphertext to the given plaintext. Copy that one entry into the test and cite the file.
  - `the_primitives_match_published_vectors`: the XChaCha20-Poly1305 vector from its CFRG draft, so the pinned bytes are not only our own output.
  - `an_identity_signature_has_one_encoding`: it round trips at 3374 bytes; a short, long or suite 0 form is refused.
  - `a_payload_or_back_link_opens_under_one_key_only`: a changed commitment or suite byte is refused.
  - `brain_seal_depends_on_no_brain_crate`, in `brain-repo-rules`.
- [ ] **Step 2:** `scripts/test.sh -p brain-seal` fails to compile.
- [ ] **Step 3:** Implement with `chacha20poly1305::XChaCha20Poly1305`, `hpke::single_shot_seal::<ChaCha20Poly1305, HkdfSha256, XWingRejectNonContrib>` in base mode, `hpke` features `alloc`, `x25519`, `mlkem`, `chacha`, `getrandom`, default features off. Info strings `brain/v1/wrap`, `brain/v1/file`, `brain/v1/commit`, `brain/v1/meta`, `brain/v1/back`. `crates/brain-seal/DESIGN.md` records the layouts and the signature rule above as they are written.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: sealing for team sync`.

### Task 2b: Freeze every interface

**Files:**
- Create: every module file named by Tasks 3 to 14 under `crates/brain-seal/src`, `crates/brain-sync/src`, `crates/brain-relay/src` (with its `Cargo.toml` and `lib.rs`), `crates/brain-platform/src` (`secret.rs`, the `dialog` additions, `remove_unchanged`, `replace_unchanged_batch`), `crates/brain-seal/src/changes.rs` and the `sync*.rs` modules of `brain`, holding public types and signatures with `todo!()` bodies
- Create: `crates/brain-sync/src/state.rs` and `crates/brain-sync/migrations/0001_sync.sql`, written in full here, because the folder, daemon and removal work all call `State`
- Create: `crates/brain-relay/src/testing.rs`, `crates/brain-sync/src/testing.rs` (a fake `Transport`, a fake `Pushes`, an injected `Waiter` and in memory secrets, behind the `testing` feature)
- Modify: `Cargo.toml`, `crates/brain/Cargo.toml` (the `team-sync` feature, off by default), every `lib.rs` and `mod` line, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `.github/workflows/ci.yml` (lint and test also with `--features team-sync`)

**Interfaces:**
- Produces: the signatures in the Interfaces sections of Tasks 3 to 14, as compiling code, and every dependency they name in its `Cargo.toml`, so the lanes add no manifest lines and do not collide. It starts after a rebase onto `main`, with the `daemon.rs` call sites rechecked. Also frozen here: `State`'s methods, `intend` and `written` among them; `Conflict`, `Excluded`, `FolderError`, `Removal` and `Finding`; `trait Pushes { fn prove(&self, Prove) -> Result<(), Offline>; fn next(&self) -> Result<ServerMsg, Offline>; fn close(&self); }` (`close` wakes a blocked `next`, which then returns `Offline`); `trait Waiter`, the only way a sync thread waits; and the `brain changes v1` domain with a vector for `Changes` and `Change`.

Split by concern so no file passes 500 lines and lanes do not collide: `roster/{team,folder,keys}.rs` and `handle/{entries,access,cut,removed}.rs`.

- [ ] **Step 1:** Write the signatures and encodings, with an encoding vector for `Op`, `SignedOp`, `SignedChanges`, both tags of `Sealed` and `Payload`.
- [ ] **Step 2:** `cargo clippy --workspace --all-targets --features team-sync -- -D warnings` passes and the default build is unchanged.
- [ ] **Step 3:** Commit `feat: the team sync interfaces`.

### Task 2c: The two authority shapes

Its own small pull request, after a cold read of the section Two authorities finds nothing that changes a shape. Nothing is released, so no format is carried. Each open lane rebases on it and regenerates its signed vectors.

- [ ] **Step 1:** In `brain-wire`: `OwnerSet` (with `removed` and `not_after_ms`, lists sorted), `Endorsed` with `sealed`, `sealed_epoch` and one or two signatures, the push between objects, the team object's history of sets, a set carried in a `Commit` and alone, the set in `AccessState` and `Conflicted`, the set number in a control entry's header and `Position` with its refusal `Code`, and the dropped right (`Removed` with no end) as a `Right` variant of its own. `RecoveryAct` is unchanged; a changes entry carries `owner_set` `None`. In `brain-seal`: the pinned twin of `OwnerSet`; the `SetOwners` operation, its signatures naming their signers; `Genesis` carrying set 1 with records and signatures; the proposer's two signatures on `Propose`; the `Released` operation; the folder log's set entry and `Create { name, set, records, signatures, members }`; identity signatures over the set and records; the second owner's signatures in their own clear field and `WrapKind`; `Void` with its approvals naming their signers (one for a released kit) and its inline sets; the void request and approval strings with the owner set in the request; `NewEpoch { epoch, commitment }`; and the signer hash in `sign` and `verify_identity`. Every domain and derivation is the one the section names. `Pending` version 2 keeps the request number, seed and proposal hash; the endorsement goes in a `sync.db` table added by a new migration step. Vectors in both crates and `DESIGN.md`, by the program apart from the crate. Over 800 changed lines splits into a wire pull request and a seal one.
- [ ] **Step 2:** Existing tests pass on the new shapes.
- [ ] **Step 3:** Commit `feat: owner changes can carry two signatures`.

The rules land in Task 3 (roster: `one_owner_replaces_no_kit_alone`, `an_owner_removes_no_owner_computer_alone`, `a_folder_log_changes_no_owner`, `a_proposal_with_another_set_is_refused`, `a_forked_owner_rejoins_on_a_void`, `both_sides_of_a_fork_accept_one_void`), Task 5 (relay: `one_authority_changes_no_owner_set`, `two_computers_of_one_owner_are_one_authority`, `an_old_set_is_refused`, `a_folder_write_changes_no_admin_row`, `a_new_folder_takes_the_teams_set`, `a_dropped_key_reads_its_own_removal`, `only_the_set_recovery_key_recovers`) and Task 16 (`one_computer_vetoes_nothing`, `a_veto_changes_the_kit`, `a_released_kit_is_two_authorities`). The windows of Tasks 10, 14 and 16 ask for the kit where no second owner is there to say yes. Two tests come with these: `a_copied_record_cannot_lapse_a_removal` (Task 3) and `one_owner_marking_another_removed_cuts_nothing` (Task 5).

### Task 3: Members of a log

Tests from Two authorities, besides the list below: `one_owner_replaces_no_kit_alone`, `an_owner_removes_no_owner_computer_alone`, `a_folder_log_changes_no_owner`, `a_proposal_with_another_set_is_refused`, `a_forked_owner_rejoins_on_a_void`, `both_sides_of_a_fork_accept_one_void`, `a_void_wraps_to_no_voided_computer`, `one_computer_signing_twice_voids_nothing`, `a_solo_kit_recovers_past_an_epoch_it_cannot_open`, `a_log_two_sets_behind_catches_up`, `a_void_brings_the_missing_sets`, `a_partner_follows_a_new_set`, `an_entry_naming_a_set_not_in_its_log_is_refused`, `a_member_saves_while_a_folder_waits_for_its_set_entry`, `the_first_entry_is_never_voided`, `a_released_kit_adds_one_computer_alone_once`.

**Calls 15 changes this task** (section Two authorities): owner changes need two authorities; folder `Grant`/`Revoke` cannot touch Admin or Recover; folder entries name an owner set number; `Void`; only the proposer withdraws; the kit no longer adds an owner computer alone.

**Files:**
- Create: `crates/brain-seal/src/roster/{team,folder,keys}.rs`, `crates/brain-seal/fuzz/` targets for `Team::apply` and `Folder::apply`
- Create: `crates/brain-seal/tests/it/roster.rs`

Ports the rules of the branch's `Members::apply`, `check` and `check_removal` (a key is listed once, the recovery key cannot be removed, head chaining, epoch checked). Not its `Membership` or `Op` shape.

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces:
  - `SignedChanges::new(changes: Changes, &IdentityKey, &Position, &Clear)` and `Folder::verify_changes(&self, &SignedChanges, &Position, &Clear) -> Result<(), Refused>` (the signer `changes.device` may write in that state). `Refused` is `brain-seal`'s own error and has a `NotYet` variant.
  - `enum Role { Owner, Member }`, `enum Held { Read, Write, Admin, Recover, Removed { until_seq: u64 } }` (`brain-sync` maps it to the wire `Right`), `enum ActorKind { Agent, Unrecorded }`, and ids as `[u8; 16]`.
  - Team log: `struct Device { id: Id, computer: String, identity: IdentityPublic, wrap: WrapPublic, access: [u8; 32] }` and `enum Proposable { AddDevice { person: Id, name: String, device: Device }, RemoveDevice { device: Id }, SetRole { person: Id, role: Role }, ReplaceRecovery { device: Device } }` and `enum TeamOp { Genesis { person: Id, name: String, recovery: Device, first: Device }, Change(Proposable), Propose { ops: Vec<Proposable> }, Approve { proposals: Vec<[u8; 32]> }, Withdraw { proposals: Vec<[u8; 32]> }, NewEpoch { epoch: u32 }, Confirm { device: Id } }`. No variant holds a `TeamOp`, so decoding one never recurses. In a team with two or more owners, `AddDevice`, `ReplaceRecovery`, a `SetRole` to or from `Owner` and a `RemoveDevice` of another owner's computer are written only inside `Propose`, and do nothing until an `Approve` naming the entry's hash is signed by an owner who is neither the proposer nor the subject of any of its ops, or by the recovery kit (Calls 13, Two authorities). Changes that must land together are one `Propose`, approved or withdrawn whole. A proposal carries no wraps: the `Approve` entry carries them in its clear part, so a rotation cannot stale it. An owner is a person with role `Owner` and a live computer. An operation the kit itself signs needs no `Approve`. The proposer, or an owner who is not a subject, drops a proposal with `TeamOp::Withdraw`; otherwise it is dropped only when one of its ops can no longer apply. Removing a member's computer needs no second yes. Removing your own confirmed owner computer does, and so does every change in the section Two authorities, in a team of one owner too. The genesis computer and one the kit adds are born confirmed. Any other is unconfirmed until a `Confirm` signed by a confirmed owner computer other than itself, which its adder writes after a good `done` (Task 10): while unconfirmed it approves nothing, and its adder may remove it with no second yes and no new kit. One left unconfirmed (the adder died after `done`) shows in `due` on every owner computer, which may confirm it from a window (`approve_change`). The access list is written with the `Approve` commit, not with the proposal. Where the kit approves, it signs the operation and the proposer's computer commits the entry.
    An unconfirmed computer writes no team operation at all, or a new one could remove its adder and replace the kit of a one owner team; if its adder is lost, recovery with the kit is the way on. Until then `access_list` gives an unconfirmed owner computer `Read`, not `Admin`, so a hijacked join cannot overwrite the team log's access list before `done`, and it starts no folder: only a computer ever confirmed as an owner's counts as a folder's creator, and a `Create` by any other is `NotYet`. A proposal lapses when its proposer is no longer an owner computer. A proposal holds at most 32 changes, a computer has at most 8 pending, and a folder lists at most 400 computers that are not revoked, so a `NewEpoch` still fits one entry. A folder always keeps an admin or recovery key, and the last owner is neither demoted nor left with no computer.
  - Folder log: `struct Member { device: Id, computer: String, identity: IdentityPublic, wrap: WrapPublic, access: [u8; 32], right: Held, not_after: Option<u64> }` and `enum FolderOp { Create { name: String, members: Vec<Member> }, Grant { member: Member }, Revoke { device: Id }, NewEpoch { epoch: u32 } }`. Wraps and back links are in the entry's clear part, in both kinds of log. A new folder is at epoch 1. `Create` holds at most 100 members, and `Folder::create` refuses more: each member is about 4.5 KB of the entry (the record, and its wrap in the clear part), so one entry passes the relay's 524288 byte limit somewhere past 110. It lists the creating computer, the recovery kit and the other owner computers up to that number, and the owner pass grants the rest, one `Grant` an entry, as it does for an owner computer added later.
  - `struct Clear { wraps: Vec<Vec<u8>>, back: Option<Vec<u8>> }` (`back` is there on a `NewEpoch`, which is refused without one, and on no other entry) with `Clear::new(org: Id, log: Id, epoch: u32, key: &EpochKey, previous: Option<(u32, &EpochKey)>, to: &[WrapPublic]) -> Result<Clear>`, so a caller making an entry handles no key bytes; `struct Payload { clear: Clear, sealed: Vec<u8> }`, where the sealed part opens to `enum Sealed { Op(SignedOp), Changes(SignedChanges) }`. `Changes`, `Change` (Task 7) and `struct SignedChanges { changes: Changes, signature: IdentitySignature }` (domain `brain changes v1`) live in `brain-seal`, since `Sealed` holds them. `struct Logged<'a> { position: Position, hash: [u8; 32], header: &'a [u8], payload: &'a Payload }` is how an entry reaches `brain-seal`, which has no entry type; `fn log_keys(entries: &[Logged], seed: &DeviceSeed, org: Id, anchor: &Anchor) -> Result<Vec<(u32, EpochKey)>>` (a team log's anchor is `Pinned` on its genesis hash) replays in order what the client keeps, a log's control entries from entry 1: `seq` rises, a gap is a run of file entries, and `prev` is checked between neighbouring `seq`s. The caller passes every control entry, taken from a chain it has checked whole as it arrived, or a gap could hide a removal (test: `keys_replay_over_the_control_entries_of_a_log_with_files_between`). First every clear wrap and back link gives candidate keys, then the log is verified forward; a key stays a candidate until it opens that entry's `SignedOp` and the operation verifies and is authorised, and only then counts. A `NewEpoch`'s `from_epoch` is the log's epoch before it, and a client that holds that key refuses a link that does not open to it. A `NewEpoch` is accepted only when its number is its entry's `position.epoch` and higher than the log's; it may skip numbers. Every other entry is refused unless its `position.epoch` is the log's epoch, which is 1 for `Genesis` and `Create`. An owner whose relay is ahead pulls to the head and writes the catch up `NewEpoch` before any other operation, removal included. The relay raises its epoch by one a write and takes no entry under another, so one `NewEpoch` catches up any number of bumps; the relay alone stops a jump to the last number.
  - `Op`, `SignedOp` and `Payload` have one canonical encoding: fields in declaration order; a u32 big endian length or count before a variable field only; ids, hashes, keys and signatures raw; an `Option` is 0, or 1 and the value; an enum is one tag byte in declaration order, a nested enum keeping its own tag. What is signed is `Position`, `Clear`, `by` and `Op` under `brain op v1`, and `Position`, `Clear` and `Changes` under `brain changes v1`; nothing signs a `Payload`, so it has no domain. Written in Task 2b and published in Task 4's document. `Refused` is `enum Refused { NotYet, Rule(&'static str) }`: a caller only tells a held entry from a skipped one, and a test names the rule that refused.
  - `struct Position { org: Id, log: Id, seq: u64, prev: [u8; 32], epoch: u32 }`, `epoch` being the entry header's, which wraps and back links are bound to; `struct SignedOp { op: Op, by: Id, signature: IdentitySignature }` with `enum Op { Team(TeamOp), Folder(FolderOp) }` and `SignedOp::new(op, by, &IdentityKey, &Position, &Clear)`; the signature covers the clear part.
  - Each of `from_genesis`, `create` and `apply` also takes the entry's hash beside `Position`, outside the signature, which `Anchor::Pinned` and `Approve` name, as `apply(&mut self, &SignedOp, &Position, &Clear, hash: [u8; 32])`. `Team` also reads out its people, computers, roles, removed computers, the kit and pending proposals. `struct Team`; `Team::from_genesis(&SignedOp, &Position, &Clear, hash: [u8; 32]) -> Result<Team, Refused>`; `apply` returns `Result<(), Refused>`; `Team::org()` and `Folder::log()` name the team and the log; `access_list() -> Vec<Listing { key: [u8; 32], right: Held, not_after: Option<u64> }>`; `epoch() -> u32`.
  - `struct Folder`; `enum Anchor<'a> { Team(&'a Team), Pinned([u8; 32]) }`, the second for a partner, which holds no team log and trusts the folder's first entry by its hash (Task 17); `Folder::create(&SignedOp, &Position, &Clear, hash: [u8; 32], &Anchor) -> Result<Folder, Refused>`, whose signer, under `Anchor::Team`, is one the team log has ever held confirmed as an owner's computer (the relay stops a removed owner making logs, and Calls 2 covers a relay that lets one); a signer that is not yet such a computer is `NotYet`, a known member included, since the reader's team log may be behind; `apply(..)`, where `Grant` or `NewEpoch` is taken from an admin or the recovery key, `Grant` replaces the right of a listed computer and may follow a `Revoke` of it (it takes no view of the team log, so every reader judges one folder log alike; not granting a computer removed from the team is the owner pass's rule and the relay's cut), `access_list()`, `epoch()`, `members()`.

- [ ] **Step 1: Write the failing tests**
  - `an_operation_the_roster_does_not_authorise_is_refused`, one case per row: a member writes any operation; an operation signed for another position; an unlisted signer; a removed or revoked computer signs; a wrong signature; each half of the signature broken; a second genesis or second `Create`; a `Create` by a computer that was never an owner's (held, `NotYet`); a team operation in a folder log and the reverse; removing the recovery key; a member or a removed computer replacing the recovery key; re-adding a removed id; adding to the team an id or a key already listed; an epoch that differs from its entry's or is not higher than the log's; a `from_epoch` that is not the log's; any other operation under an entry epoch that is not the log's; an epoch whose wraps are fewer or more than its recipients; a device whose access key is already listed; with two owners, a new computer, a new kit, a change of owner or the removal of another owner's computer written outside a `Propose`, or approved by its own proposer or subject; a `Confirm` by the device itself, by an unconfirmed computer or by a member's; a confirmed computer removed by its adder with no second yes; a demoted owner's earlier `SetRole` replayed.
  - `the_kit_alone_reads_a_team_never_rotated_and_one_rotated_twice`.
  - `a_wrap_changed_after_signing_is_refused`, and a missing or extra one. A wrap swapped for another is seen only by its recipient, because wraps are anonymous.
  - `the_two_hundred_and_first_device_is_refused`.
  - `a_create_of_a_hundred_and_one_members_is_refused`, and `a_create_of_a_hundred_members_fits_one_entry`: its payload, with real keys and wraps, is under 524288 bytes.
  - `one_owner_alone_needs_the_kit_for_an_owner_change`; `two_owners_need_one_and_a_members_removal_does_not`; `a_proposal_is_dropped_only_when_an_op_can_no_longer_apply`; `the_subject_cannot_drop_it_by_rotating`; `the_subject_cannot_withdraw_a_new_kit_that_travels_with_their_removal`; `an_adder_removes_only_an_unconfirmed_computer_alone`; `the_creator_approves_a_second_owners_change`; `another_owner_confirms_a_computer_its_adder_left`; `the_kit_approves_a_removal_and_a_new_kit_together_with_two_owners`.
  - `an_entry_after_the_revoke_in_log_order_is_refused_and_one_before_it_stands`.
  - `an_epoch_cannot_overflow`: epoch `u32::MAX` has no next epoch and errors.
  - `a_writers_junk_wrap_or_back_link_changes_no_key`.
  - `a_new_epoch_whose_back_link_does_not_open_is_refused` by a holder of the previous key.
  - `a_computer_revoked_from_a_folder_can_be_granted_again`; `a_grant_raises_and_lowers_a_right`.
  - `a_demoted_owners_folder_still_opens_on_a_new_computer`; `an_unknown_signer_holds_the_log_until_the_team_is_read`.
- [ ] **Step 2:** `scripts/test.sh -p brain-seal roster` fails.
Ruled at the owner check (19 December), as built: an unconfirmed computer writes nothing, so it cannot remove its adder or replace the kit before it is vouched for; the last owner is neither demoted nor left without a computer; a proposal holds at most 32 changes and a computer at most 8 pending proposals; a proposal lapses when its proposer is no longer an owner computer.

- [ ] **Step 3:** Implement as one `match` over `Op` with one authorisation function in front of it: owners may do everything, members nothing, the recovery key may `Approve`, add an owner computer and replace itself, and in a folder log `Grant` and `NewEpoch`.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: signed membership of a log`.

### Task 4: The published design and the decryptor guard

**Calls 15 changes this task** (section Two authorities): the limits it publishes are that section's.

**Files:**
- Create: `docs/team-sync-design.md`, `crates/brain-repo-rules/tests/relay.rs`
- Modify: `crates/brain-relay/Cargo.toml`, `crates/brain-relay/src/lib.rs`, `SECURITY.md`, `docs/limits.md`, `docs/planned.md`

- [ ] **Step 1: Write the failing test** `the_relay_never_links_a_decryptor`: run `cargo tree -p brain-relay -e normal,build,dev --target all --all-features` and fail on any name in the Global Constraint's ban list, which also holds `poly1305`, `aws-lc-rs`, `sodiumoxide`, `orion` and `hpke-rs`. A second case scans the source of `brain-wire` and `brain-relay` for `decrypt` and fails on a match. Plant cases: a direct dependency, a transitive one, a dev dependency, an optional one.
- [ ] **Step 2:** The planted cases fail it. `brain-relay`, made in Task 2b, depends on `brain-wire` only.
- [ ] **Step 3:** Write `docs/team-sync-design.md`: the byte layouts of the entry, blob, payload and wrap with the Task 2 vectors; the table of what the relay sees and never sees from the Design section; how to check it yourself; and the limits, stated plainly: key wraps and identity signatures are post-quantum hybrid and the relay's access keys are not; the post-quantum crates have had no independent audit, and the X25519 and Ed25519 halves are what remain if ML-KEM or ML-DSA is broken; removal asks the removed computer to delete the copies it received, which it may never do, and nothing reaches copies made elsewhere; a removed member's ticket stays valid until it expires and can fill join requests, so that anyone holding a team ticket can keep all five open and stop every join until their ticket expires (the address limit slows this and does not stop it), but stores no blob and makes no log; a malicious client update reads everything; a relay can withhold or delete; the withheld removal case in Calls 2; counts, padded sizes, times and addresses are visible to the relay, and so is which computers share which folders; a forged grant on the relay opens nothing and a forged removal never wipes; a dishonest relay working with a stolen owner key can use up a log's epoch numbers, which only a new team cures; a member sees every person and computer in the team, and nothing of folders they were not granted; the limits of the section Two authorities; a computer that leaves while offline keeps its copies; a removal takes effect log by log; the 72 hour recovery delay is enforced by the relay alone. Every line says planned until a release ships it, and every bullet added to `docs/limits.md` ends with the name of a test that exists (`every_limit_names_a_test_that_exists`), here and in Task 9.
- [ ] **Step 4:** `scripts/test.sh -p brain-repo-rules` and `sh scripts/no-dashes.sh` pass.
- [ ] **Step 5:** Commit `docs: team sync design, and a guard that the relay cannot decrypt`.

### Task 5: The relay core

Tests from Two authorities, besides the list below: `one_authority_changes_no_owner_set`, `two_computers_of_one_owner_are_one_authority` (two signatures by one key and a recovery key listed as Admin too are refused), `an_old_set_is_refused`, `a_set_number_behind_or_ahead_is_refused`, `a_set_sent_alone_is_served_back`, `a_folder_write_changes_no_admin_row`, `a_demoted_computer_keeps_its_client_right`, `a_new_folder_takes_the_teams_set`, `a_dropped_key_reads_its_own_removal`, `only_the_set_recovery_key_recovers`, `a_folder_takes_every_set_it_missed`, `a_set_with_no_admin_or_a_key_twice_is_refused`.

**Calls 15 changes this task** (section Two authorities): the team object holds the owner set and pushes it to folder objects; client writes never add, change or drop Admin or Recover rows.

**Files:**
- Create: `crates/brain-relay/src/sql.rs`, `crates/brain-relay/src/handle/{mod,entries,access,cut}.rs`, `crates/brain-relay/src/testing.rs` (a rusqlite `Sql` over a connection the caller passes in, and an in memory blob map, behind the `testing` feature, used by `brain`'s tests)
- Modify: `crates/brain-relay/src/lib.rs` (made in Task 2b), `crates/brain-relay/Cargo.toml` (`rusqlite` behind a `testing` feature)
- Create: `crates/brain-relay/tests/it/main.rs`

Ports the branch's `Sql` trait over native SQLite, and from its `post_entries` the pattern only: check the whole batch, then write; a byte identical resend is accepted. Not its schema.

**Interfaces:**
- Consumes: Task 1.
- Produces:
  - `trait Sql { fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>>; }`
  - `fn route(&Request) -> Result<Route, Refused>` with `struct Route { org: Id, log: Id, what: What }`.
  - `fn object_name(org: Id, log: Id) -> String` (hex of SHA-256 over both).
  - `fn handle(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request, creator_is_team_admin: bool) -> Result<Then, StoreError>` (`is_admin`, `cut`, `take_report`, `pending`, `acked` and `visible` each return a `Result` with `StoreError`, so no store failure reads as an answer; the shell asks the team object, through `fn is_admin(db, now_ms, key) -> bool`, before a log's first commit; for the team log itself the flag is true and only "the signer is Admin in the commit's own list" applies) where `enum Then { Reply(Response), PutBlobs(Vec<Blob>), GetBlobs(Vec<String>), Socket }`, and `fn record_blobs(db, &[[u8; 32]])`.
  - `fn prove(challenge: [u8; 32], &Prove) -> Option<[u8; 32]>`, `fn cut(db, now_ms: u64, &Cut)`, `fn take_report(db, &Report)` (a log that lists a key already cut is owed its `Cut`, in `outbox`), `fn pending(db) -> Vec<(u64, Id, Vec<u8>)>`, `fn acked(db, u64)` and `fn visible(db, now_ms: u64, proven: [u8; 32]) -> Vec<(Id, Head)>`, the team object's side of the socket.
  - Paths, all under `/v1/o/{org}/l/{log}`: `POST /entries` (a `Commit`), `GET /entries?after={seq}` (a `Page`), `GET /access` (Admin), `POST /b` and `POST /b/get`, each at most 500 blobs and 2097152 bytes, with a reply that names what it left out; `POST /removed` and `GET /removed` (Task 14); on the team log also `GET /socket` (WebSocket upgrade, Read). `POST /b` needs Write on the log and `POST /b/get` Read. `GET /removed` needs Admin, and `POST /removed` is taken only from a key that log lists as `Removed`.

Rights are `brain_wire::Right`; a `Recover` key may call nothing but the socket until Task 16. An `Entry.epoch` other than the log's current one is refused, older or newer; the entries of a commit that raises the epoch carry the new one. A commit's entries and its access write are one transaction, and so is the report it owes the team object. Entries ahead of the `NewEpoch` carry the outgoing epoch and the rest the new one, never descending. Blobs are kept under `o/{org}/b/{sha}`. A first commit of a folder log is taken only if the key that signed the request is Admin on the team log now. Every report and `Cut` a commit owes goes into `outbox` in that commit's transaction and leaves it when acknowledged. A `Recover` key may open the socket and is told the logs that list it. The access write carries the whole list, built from the log's `access_list`, and the list version it replaces; it replaces what was there, so no key outlives a write that leaves it out. A stale version gets 409, and repeating the current epoch is accepted. The first commit to a log makes it, and its signer must be listed as Admin in it. An entry is taken only if the log holds every blob its header lists. The freshness window is one constant in `brain-wire`, and nonces are kept for twice it.

A team removal is one step. When an access write on the team log makes a key `Removed`, the team object sends `Cut` to every log its readers index lists that key on, and to any log whose later report still lists it. A log that holds a `Cut` treats the key as `Removed` at the head it had then, whatever its access list says, so a stale owner's write cannot bring it back. Delivery is at once; a failed one is retried on the alarm, first after 1 s and then at most 60 s apart, until the log acknowledges. The claim is: refused within seconds when the relay is healthy. Owners still commit `Revoke` and `NewEpoch` per log. A `Recover` key is never cut. A later team access write that lists a cut key again sends an uncut the same way, so a wrong removal can be undone (`restore`; a log ignores a `Cut` whose `version` is older than one it has applied for that key, so a late retry cannot undo a restore); team access writes are version checked, so a stale one cannot do it. A team-removed key is told the team log's head, capped at `until_seq`, on the socket it holds and again on every later proof (a push into a sleeping computer's socket is lost), and nothing of any other log: a team removal wipes every folder from the team log alone.

Tables: `log(epoch, access_version, head_seq, head_hash)`, `entries(seq primary key, bytes)`, `access(key primary key, rights, not_after)`, `blobs(id primary key)`, `nonces(nonce primary key, at)`, `removed(key, until_seq, at)` (written when an access write or a `Cut` makes a key `Removed`), `refused(key, until_seq, at)`, both keyed by key and `until_seq` so a key granted again starts clean, `cut(key primary key, head_seq, version, restored, at)`, `outbox(id primary key, dest, body)`, and on the team object `seen(log, head_seq, head_hash, access_version)` and `readers(log, key, right, not_after)`.

- [ ] **Step 1: Write the failing tests** over an in memory SQLite:
  - `an_unsigned_or_unlisted_request_reads_nothing`: every route answers 401 or 403 and no table gains a row.
  - `the_first_commit_makes_the_log_and_its_signer_the_admin`; `only_an_admin_changes_access`; `a_recover_key_reads_nothing`; `the_last_admin_cannot_be_removed`; `the_first_commit_of_the_team_log_needs_only_a_ticket`.
  - `an_entry_on_a_stale_head_gets_409_with_the_head`; `a_commit_with_one_bad_entry_writes_nothing`, access list included; `the_same_bytes_again_are_accepted`.
  - `an_entry_under_an_old_epoch_is_refused`.
  - `an_entry_naming_a_blob_the_log_does_not_hold_is_refused`.
  - `a_stale_access_write_gets_409`; `a_failed_second_write_leaves_no_row`, with an `Sql` that fails on the second write.
  - `a_replayed_nonce_is_refused`; nonces older than 120000 ms are cleared.
  - `an_access_write_replaces_the_whole_list`: a key left out of the write, whoever added it, is refused at once.
  - `an_expired_or_removed_key_is_refused_at_once`: `not_after == now` is already expired.
  - `a_blob_is_read_only_through_a_log_that_holds_it`.
  - `a_removed_key_stores_and_reads_no_blob`; `only_an_admin_reads_receipts_and_only_a_removed_key_posts_one`.
  - `an_entry_over_524288_bytes_or_a_batch_over_2097152_is_413`; `entries_come_in_pages`.
  - `a_socket_is_told_only_of_logs_its_proven_keys_may_read`: an unproven key, a wrong signature, a signature over another challenge and a key the log does not list get nothing.
  - `an_access_write_that_drops_a_key_stops_its_pushes`, on a socket already open; a key made `Removed` is told that log's head, capped at `until_seq`, once on an open socket and again at each proof, and nothing for a later write.
  - `a_first_commit_without_a_current_owners_proof_is_refused`: a removed person's ticket and key make no log.
  - `a_removal_entry_under_the_outgoing_epoch_is_taken_and_a_descending_epoch_is_refused`.
  - `an_expired_key_is_pushed_nothing`; `a_recover_key_is_told_the_logs_that_list_it`.
  - `a_late_older_report_never_lowers_a_head_or_restores_a_reader`.
  - `one_team_removal_cuts_every_log_that_lists_the_key`, before any folder commit; `a_cut_that_fails_is_retried_until_acknowledged`; `a_stale_access_write_does_not_bring_a_cut_key_back`; `a_log_reported_after_the_removal_is_cut_too`; `a_cut_key_is_told_nothing_of_a_folder`; `a_removed_computer_learns_of_its_removal_on_an_open_socket`; `a_removed_computer_that_missed_the_push_is_told_on_reconnect`; `a_recover_key_is_never_cut`; `a_key_listed_again_on_the_team_log_is_uncut`; `an_unacknowledged_cut_survives_a_restart`; `a_late_cut_does_not_undo_a_restore`; `a_removed_owner_makes_no_log`.
- [ ] **Step 2:** `scripts/test.sh -p brain-relay` fails.
- [ ] **Step 3:** Implement. The author of an entry must be a listed key with write. The access write also sets the log's epoch, unchanged or upward by one. Who is pushed is computed from `readers` at the moment of each push.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: the team sync relay core`.

### Task 6: The Worker and its probes

**Files:**
- Create: `crates/brain-relay/src/shell.rs`, `crates/brain-relay/wrangler.toml`, `crates/brain-wire/examples/mint_ticket.rs` (reads the signing key, the 32 byte Ed25519 seed in unpadded base64url, from standard input and prints a ticket)
- Modify: `crates/brain-relay/src/lib.rs`, `crates/brain-relay/Cargo.toml` (`worker` under the wasm32 target), `.github/workflows/ci.yml` (the `wasm` job)

**Interfaces:**
- Consumes: `route`, `object_name`, `handle`, `Then`, `pending`, `Ticket::verify`, `Ticket::ended`.
- Produces: class `Log`, bindings `LOG` (Durable Object) and `BLOBS` (R2), variable `TICKET_KEY` (the ticket signer's Ed25519 public key, 32 bytes in unpadded base64url). On staging the Worker and the bucket are both named `brain-relay-staging`.

- [ ] **Step 1:** Front Worker order: rate limit by address, verify the ticket header against `TICKET_KEY` and that its org equals the path's, then `id_from_name(object_name(..))`. No object is created for a request that fails any of these. `POST /join` has its own tighter limit by address, 5 in 60 seconds: a ticket names only the organisation, so the relay cannot count by holder. A genuine ticket past its end still reads the team log, opens the socket and posts a receipt, so a computer whose tickets stopped can still learn it was removed; the access list is what admits it. These checks are a library function, with a refusal test each, and so is the rule that a report is accepted only from the Worker's own objects.
- [ ] **Step 2:** Bind `transactionSync` with a `wasm_bindgen` extern over `storage().as_raw()`, run `handle` inside it and throw on a `StoreError` so the write rolls back, then performs `PutBlobs` (`put(key, body).sha256(..)` for each, six at a time, then `record_blobs`), `GetBlobs` or `Socket`, and sends what `pending` holds. A report or a `Cut` that has not been acknowledged is kept and retried on a Durable Object alarm, so a restart loses none; both are accepted only from the Worker's own objects. Sockets are taken with `accept_web_socket`, so the object hibernates; each socket's challenge and its one proven key (a later `Prove` replaces it) are kept in its serialized attachment, never only in memory, and pings are answered by `set_websocket_auto_response` without waking it. A head report is accepted only from the Worker's own objects. The address rate limit leaves room for a first sync of 10,000 notes.
- [ ] **Step 2b (ruled 19 December, measured on staging):** the front Worker carries the blob bytes and the object judges and records. Eight parallel requests of 500 puts took 130 s with R2 called inside one object and 25 s from the front Worker. The front Worker stores or returns no blob until the object has approved the signed request (listing, rights, limits, each blob's hash), the object records a blob only after its put succeeded, no caller outside the Worker reaches the internal calls, and no interface changes. A test holds each. A key cut between the approval and the transfer finishes that one request.
- [ ] **Step 3:** `wrangler.toml`: the R2 bucket binding, the rate limit binding, `TICKET_KEY` set as a secret and never in the file, the Worker name and bucket above, `[observability] enabled = false`, `workers_dev = false`, `preview_urls = false`, no route, `new_sqlite_classes = ["Log"]`.
- [ ] **Step 4:** Add `cargo clippy -p brain-relay --target wasm32-unknown-unknown --locked -- -D warnings` and a `worker-build --release` of the crate to the `wasm` job. Run both locally.
- [ ] **Step 5:** Commit `feat: the team sync relay Worker`.
- [ ] **Step 6:** After the staging yes (Handoffs): deploy, giving the custom domain `relay-staging.brain.omit.nz` on the deploy command and not in the file, and run the two Task 6 Live check items with a throwaway route that is removed in the same session. Ledger both.

### Task 7: The client's log sync

**Files:**
- Create: `crates/brain-sync/src/log.rs`
- Modify: `crates/brain-sync/src/state.rs` and `crates/brain-sync/migrations/0001_sync.sql` (written in Task 2b), `crates/brain-index/src/files.rs` (`pub const SYNC: &str = "sync.db";`), `crates/brain-repo-rules/tests/rules.rs`, `crates/brain/tests/it/main.rs`, `crates/brain-sync/Cargo.toml`. Every later task that adds a test file to `brain` also adds its `mod` line there
- Create: `crates/brain-sync/tests/it/log.rs`, `crates/brain/tests/it/sync_log.rs`

**Interfaces:**
- Consumes: Tasks 1, 2, 3, 5.
- Produces:
  - `trait Transport: Sync { fn send(&self, req: Request) -> Result<Response, Offline>; }` (`Sync`, so `push` can upload on eight threads); `push` returns `struct Pushed { seqs: Vec<u64>, left_out: Vec<Id> }`, the second the files whose one change the relay answered 413, which the caller names from the changes it passed in: nothing about them is stored, since the next pass meets the same answer
  - In `brain-seal/src/changes.rs`: `struct Changes { device: Id, at_ms: u64, changes: Vec<Change> }`, `struct Change { actor: ActorKind, act: Act }`, `enum Act { Put { file: Id, base: Option<u64>, blob: [u8; 32], path: String }, Move { file: Id, base: u64, path: String }, Delete { file: Id, base: u64 }, Canary { file: Id, blob: [u8; 32] } }`, signed by the computer's identity over the body and its `Position`.
  - `struct Local { file: Id, base: Option<u64>, path: String, body: Option<Vec<u8>>, moved: bool, actor: ActorKind }`: what the folder says, in plaintext. `push` seals each body under the log's current epoch, uploads the blobs in batches on up to twenty parallel requests, and `pull` fetches on as many (10,000 blobs on staging, 19 December: up in 23 to 42 s and down in about 20 s at twenty, against 66 to 70 s and 41 s at eight, no 429), then commits entries of up to 200 changes, as many entries in one `Commit` as the 2097152 byte limit holds. An owner whose `GET /access` shows a later epoch than its roster writes one `NewEpoch` at that epoch.
  - `changes` holds 1 to 200. `struct Applied { seq: u64, device: Id, at_ms: u64, change: Change, body: Option<Vec<u8>> }` (the opened file; `at_ms` is its payload's, which `pull` fills); `struct Access { key: SigningKey, ticket: String }`; `struct Offline;`.
  - `struct State` over `sync.db` (`Durability::Full`): high-water `Head` and applied cursor per log, control entries, `folders(log, path)`, file records `(log, file, path, version, body_hash, replaces_hash, body, origin, written)` where `origin` is `Local`, `Received` or `Edited` (Task 8) and `written` is false from the intent record until the file is on disk (an unwritten row is never read as a delete), and the agent write marks of Task 11; also the consent recorded per folder (Task 14), the wipe record per log (counts and deleted paths, kept until the receipt is posted), whether sync is `off`, and a log stopped after five refusals with its count.
  - `struct Keys { seed: DeviceSeed, org: Id, genesis: [u8; 32], inviter: [u8; 32], machine: [u8; 32], relay: String }` (for a partner, `genesis` is the hash of its folder's first entry; on the computer that made the team, `inviter` is its own identity's hash), kept together in the secret store (Task 9; an empty `relay` is refused). This computer's device id is never stored: one helper finds the computer whose `IdentityPublic::hash()` is this seed's in `Team::computers()` and `removed()`, or `Folder::members()` in that field order, fixed fields raw and `relay` after a u32 big endian length, so losing `sync.db` loses no trust anchor; `fn pull(&State, &dyn Transport, &Access, &Keys, log: Id) -> Result<Pulled, SyncError>` (`log` before `keys`, as in `push`) with `struct Pulled { applied: Vec<Applied>, cursor, skipped, held }` returns everything after the applied cursor, where to move it to, and the entries skipped or held, and does not move it; it reads every page first applies the control entries, returns `Removed` with no blob fetched if the state they leave has no grant for this computer, and otherwise fetches a blob only for the last `Put` of each file, so superseded versions are never downloaded (only when that one does not open does it fetch the one before); `fn push(.., &Keys, changes: &[Local]) -> Result<Vec<u64>, SyncError>` returns `Conflict` on 409 or a new epoch, never resealing by itself, and the caller pulls, applies, recomputes its changes and tries again, at most 5 times. `push` records what each commit the relay accepts made, as it is accepted, so a later refusal loses none of it: for a put or a move the file's row at the entry's sequence with the body sent, written (`intend`, then `written` with no cursor), keeping the origin of a row already held and `Local` otherwise, with `replaces_hash` equal to `body_hash` so a death between the two calls still settles on the next pull; for a delete the row is forgotten. A change left out gets no row. Test: `a_push_records_what_it_committed` (a second pass with no edit sends nothing).
  - `enum SyncError { Conflict, Offline, ClockWrong, TicketExpired, Forked, Removed, Refused(u16) }`.

- [ ] **Step 1: Write the failing tests**, with a `Transport` that calls `brain_relay::handle` in process (dev dependency of `brain`, so these tests live in the sync_log test of `brain`; pure chain cases stay in `brain-sync`):
  - `two_clients_converge_and_a_race_is_rebased`.
  - `ten_thousand_changes_go_in_at_most_two_hundred_requests`.
  - `an_older_head_or_a_changed_entry_at_a_seen_sequence_is_forked_and_writes_nothing`.
  - `an_entry_that_does_not_open_or_is_not_authorised_applies_nothing_and_later_entries_still_apply`: junk from a writer, an unlisted signer, a payload replayed at a new position, an `Entry.author` that is not the signer's own access key for that log, the kit's included (only a kit-signed `Approve`, and the kit-signed `Void`, `Released` and `Propose` of the commit that follows a release, may carry another computer's), a change naming a blob the header does not list.
  - `one_change_that_does_not_open_is_named_and_the_others_apply`.
  - `a_blob_the_relay_will_not_serve_is_retried_and_moves_no_cursor`.
  - `a_413_leaves_one_file_out_and_names_it`; `a_429_arms_one_retry`; `the_same_refusal_five_times_stops`.
  - `a_first_sync_fetches_only_each_files_last_version`, and the one before when the last does not open.
  - `a_death_between_pull_and_apply_loses_nothing`; the 409 carried through to the disk is Task 11's, which owns the retry and the folder pass.
  - `the_default_build_has_no_team_sync`, in `brain-repo-rules`: the feature is not among `brain`'s default features and `brain-sync` is an optional dependency behind it.
  - `a_clock_two_minutes_off_says_clock_wrong`.
  - `a_computer_removed_while_saves_went_on_still_learns_it_and_wipes`.
  - `an_epoch_the_relay_raised_alone_is_caught_up_by_an_owner` in one entry, raised five times first.
  - `sync_state_is_a_file_of_its_own`: after a sync, `brain.db` and `cache.db` gain no table and `config.toml` no key.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. Pull reads the team log, where the computer has one, before any folder log.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: client side of the team sync log`.

### Task 8: Applying to a folder

**Files:**
- Create: `crates/brain-sync/src/folder.rs`
- Create: `crates/brain-sync/tests/it/folder.rs`
- Modify: `crates/brain-platform/src/fs.rs` (`replace_unchanged_batch`, with its test: one result a file, a refused file untouched)

**Interfaces:**
- Consumes: `State`, `Change`, `Applied`; `brain_note::Vault`; `brain_platform::fs::{replace_unchanged_batch, create_new, archive, rename_within}`.
- Produces:
  - `struct Here { save: PathBuf, computer: String }`, what a folder pass knows that no log holds: the save folder for `excluded`, and this computer's name for a conflict copy, which the caller takes from the folder's members.
  - `fn local_changes(&State, &Vault, folder: &Path, &Here) -> Result<Changed, FolderError>` with `struct Changed { changes: Vec<Local>, left_out: Vec<LeftOut> }`, `struct LeftOut { path: PathBuf, why: Why }` and `enum Why { Excluded(Excluded), Unreadable, CannotWrite }`, which is what status names, from the last pass, with no new table; `FolderError::Away` when the folder is not there.
  - `fn apply(&State, &Vault, folder: &Path, log: Id, &Pulled, &Here) -> Result<Arrived, FolderError>` with `struct Arrived { conflicts: Vec<Conflict>, left_out: Vec<LeftOut> }`, which folds each file's changes into one (the path or delete of the last, the body of the last `Put`, so a put then moved in one pull keeps its body; test: `a_file_put_then_moved_in_one_pull_keeps_its_body`), skips one at or below the version of its written row (this computer's own change coming back after `push` recorded it, whatever the file has been edited to since), and writes a batch in three steps, so a first sync does not flush the whole disk once per note: `State::intend` records every row, unwritten, in one transaction; `replace_unchanged_batch` writes the files; `State::written(log, files, cursor: Option<u64>)` marks the rows it wrote in one transaction, and moves the applied cursor only when none was refused. A row's `body_hash` is what is being written and `replaces_hash` is what the file holds when the intent is recorded, none when there is no file. `brain_platform::fs::replace_unchanged_batch(root, writes, privacy) -> Vec<io::Result<()>>` is `replace_unchanged` over many files, with one result each. Every file it reports written is durable under its name when it returns: on macOS each file gets a plain `fsync` before its rename and each touched folder after the last, then one full flush; on Linux each file is flushed before its rename and each touched folder after the last; on Windows each file is flushed and renamed write through. An unwritten row's file is never sent as a change. The next pass applies again, under one rule: a file that is absent, empty, or holds the row's `body_hash` or `replaces_hash` is written, and its hash becomes the new `replaces_hash`; anything else is first copied to a conflict copy, durably, before its intent is recorded. A refused file stays unwritten and takes the same path on the next pass. A name this system cannot write is not a refusal: it gets no row, is named in status and does not hold the cursor. `sync.db` holds a plaintext merge base of each synced note: it follows the derived copy rule in `CODING_STANDARDS.md`, and after a loss files are matched to the log by path and body before anything counts as new.
  - `fn safe_path(&str) -> Result<PathBuf, Refused>`: relative, normal components only, ends `.md`, no control characters.
  - `fn excluded(&Vault, save: &Path, rel, body) -> Option<Excluded>`, the one rule of the Global Constraint, used on what is sent and on what arrives; the save folder is config, so it is passed in. It refuses whatever the vault walk skips, so nothing is written that the next pass cannot see and would send back as deleted.
  - A file row's `origin` is `Received` only when sync itself created the file on this disk, and `apply` records that, with the hash it is about to write and `written` false, before it creates the file, so a crash between the two never leaves a teammate's note marked `Local` or read as deleted; a file found on disk and adopted is `Local`, after a lost `sync.db` or a rejoin too (`a_rejoined_computer_never_wipes_what_it_already_had`). A conflict copy, and an edited file left behind by a move or a delete, holds bytes this computer wrote, so it is `Local`: `apply` records its row at version 0, which no log entry has, and `local_changes` sends a version 0 row as a new file under that id (test: `a_conflict_copy_is_local`). A third origin, `Edited`, is a received file whose text on disk this computer wrote: `push` records it when it sends a new body for a `Received` row (a move alone keeps the origin), and `apply` makes it `Received` again only when sync writes new bytes over it, not when the arriving text is already there. A wipe deletes `Received` rows only (tests: `a_received_note_edited_and_sent_is_edited`, `an_edited_note_sync_writes_over_is_received_again`).
  - `local_changes` sends nothing while the log's applied cursor is 0, so a lost `sync.db` sends no note as new, and a newly shared folder still sends all of its notes. A folder that is completely empty with two or more written rows gone is `Away`, as an unmounted disk leaves its mount point; status says so, and `docs/limits.md` says that emptying a shared folder by hand sends no delete.
  - A conflict copy is this computer's text, so it is named with `Here::computer` and the `at_ms` of the change that kept the name. The computer name is reduced before it reaches a path (no separator, no control character, none of `<>:"|?*`, at most 40 characters, `computer` if nothing is left), a time no date can spell reads as 1970, and a name already taken gets ` (2)`: a copy is never written over.

- [ ] **Step 1: Write the failing tests**
  - `excluded_files_are_never_sealed`: hidden, `_` folder, link, save folder, inbox, private folder at any depth, `visibility: private`, memory, archive, a secret, a file over 1 MiB, a file outside the folder.
  - `an_excluded_path_is_never_written`: the same cases arriving from a teammate. A folder floor file stays behind and `docs/limits.md` says so.
  - `a_path_from_a_teammate_cannot_leave_the_folder`: a parent step, a root path, a path under .git, a hidden file in a folder, a parent that is a link.
  - `a_missing_folder_is_away_and_sends_no_delete`.
  - `edits_made_one_after_the_other_never_leave_a_conflict_copy`, the writer's own change pushed back to it included.
  - `a_synced_note_that_becomes_excluded_sends_nothing`: it gains a secret, passes 1 MiB, becomes a link or cannot be read; no `Delete` leaves and status names it.
  - `a_teammates_delete_archives`.
  - `a_rename_is_one_move`: same body gone and appeared gives `Move` only when exactly one file of that body went and one appeared; otherwise a delete and new files.
  - `an_adopted_file_and_a_conflict_copy_have_the_right_origin`.
  - `two_edits_of_one_version_keep_both`: the accepted one keeps the name, the other becomes `Note (conflict, <the losing computer's name>, <YYYY-MM-DD HHMM>).md`, the time taken from the winning payload's `at_ms` in UTC; the copy is made once, on the losing computer, and reaches the others as a new file under that name.
  - `names_that_fold_together_both_survive`: `Plan.md` and `plan.md`, and composed against decomposed forms (compare on NFC and case folded; the second gets ` (2)`). The second is the one the log named later, never the one that arrived later here, so every computer gives a name to the same note; this holds for a note this computer wrote itself (`a_name_is_the_same_note_on_every_computer`). No row ever takes a file another row holds, on a disk that keeps both cases too (`a_note_is_not_written_over_by_one_whose_name_differs_in_case`).
  - `a_death_between_the_intent_record_and_the_write_sends_no_delete`; `a_death_between_the_write_and_marking_it_written_changes_nothing_on_the_next_pass` (the file is still `Received`).
  - `a_death_after_a_batch_and_before_the_mark_makes_no_conflict_copy`; `a_newer_version_over_an_unwritten_row_sends_no_old_text`; `a_file_edited_under_a_batch_stays_unwritten_and_moves_no_cursor`.
  - `a_name_this_system_cannot_write_is_named_and_holds_nothing_back`; `a_death_between_the_conflict_copy_and_the_intent_loses_no_edit`.
  - `a_death_before_an_updates_write_sends_the_old_text_to_nobody`; `an_empty_file_left_by_a_power_cut_is_written_again_and_never_sent`.
  - `a_lost_sync_db_overwrites_nothing`: a fresh pull over an existing folder keeps every differing file as a conflict copy and sends no delete.
  - `a_canary_entry_writes_no_file`.
  - The unreadable `sync.db` is Task 11's: the daemon opens it and can say so in `status`.
  - `removing_or_archiving_a_note_clears_its_merge_base_from_sync_db`.
  - One test each for a synced copy that is then edited, removed, restored and moved on the receiving computer.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement with `unicode-normalization` 0.1 (added to `brain-sync`; `brain` already has it). Writes go through `replace_unchanged_batch` against the recorded body hash; a refused replace is a conflict, never an overwrite.
- [ ] **Step 4:** Tests pass on macOS; CI covers Linux and Windows. Time an apply of 10,000 generated notes on a Mac and ledger the number against demo pass criterion 3.
- [ ] **Step 5:** Commit `feat: sync writes a shared folder safely`.

### Task 9: Where the device seed lives

**Depends on:** brain shipping on macOS as `Brain.app`, with the command line tool linked into it. That bundle is a separate task outside this plan, and it gives the entitlements the data protection keychain needs.

**Files:**
- Modify: `crates/brain-platform/src/secret.rs`, `crates/brain-platform/src/lib.rs`, `crates/brain-platform/Cargo.toml`, `docs/limits.md`

**Interfaces:**
- Produces: `fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()>`, `fn load(dirs, name) -> io::Result<Option<Zeroizing<Vec<u8>>>>`, `fn forget(dirs, name) -> io::Result<()>`, `fn machine_hash() -> [u8; 32]`. Service `nz.omit.brain.sync`, the account name carrying a hash of the data folder so a scratch `BRAIN_HOME` never reads the real seed. One item holds the seed with the organisation id, genesis hash, relay address, inviter hash and a hash of the machine id; the ticket is a second. If the machine hash does not match, the seed was copied: sync pauses and status says to join again.

| System | Backend (`keyring-core` with one store crate) | Settings |
|---|---|---|
| macOS | `apple-native-keyring-store`, feature `protected` | `access-policy` `after-first-unlock-this-device-only`, `cloud-sync` false |
| Windows | `windows-native-keyring-store` | `persistence` `Local`; its default, `Enterprise`, roams with a domain profile |
| Linux | `zbus-secret-service-keyring-store` | none; with no Secret Service, refuse |

Not the `keyring` crate: its default feature uses the old macOS file keychain (keyring-4.2.0/src/v1.rs:111), which has no access policy. After first unlock, not when unlocked, because the daemon syncs while the screen is locked.

On macOS a binary without the entitlement is refused on store and delete, but its read answers "no entry", so a plain load would say this computer never joined. The macOS store turns that answer into a refusal, and so does any other reader of the protected store.

- [ ] **Step 1: Write the failing tests** `a_secret_comes_back_and_is_forgotten`, `two_data_folders_never_share_a_secret`, `a_release_build_with_no_secret_store_refuses`, `a_copied_seed_pauses_sync`. An owner-only file backs them only in debug builds with `BRAIN_TEST_SECRETS=1`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 3b, first on the day the bundle lands:** probe the protected store from the signed `Brain.app`, and from the command line link into it. Only if it is still refused, stop and ask the maintainer about the login keychain. Answered 19 December: a signed `Brain.app` stores, reads and forgets with no prompt, a second build reads the first's item, and an unsigned build is refused. A copy of the bundle's binary outside `Brain.app` is killed at launch, so packaging, `init` and `update` link to it and never copy it out. A locked screen passes too: one minute after locking, the item was read, stored and forgotten. The second device check passes: the item does not show in Passwords there.
- [ ] **Step 3c:** Live check: the item does not appear in Passwords on a second device with iCloud Keychain on. On a Windows server over SSH the Credential Manager may refuse a network logon (not yet tried): probe it. A Linux machine without a desktop needs a Secret Service started for the session.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: the sync device key stays in the system's secret store`.

### Task 9b: Question windows on Windows and Linux

**Files:**
- Modify: `crates/brain-platform/src/dialog.rs`, `crates/brain-platform/Cargo.toml`

**Interfaces:**
Two parts. The terminal prompt, for Windows and Linux, comes first and is part of the demo; until the windows exist, those two systems ask there. The PowerShell and `zenity` windows follow the demo.

- Produces: `dialog::Ask::{Show, Type}` and the existing yes or no question on all three systems: `osascript` on macOS, a PowerShell window on Windows, `zenity` on a Linux desktop, and with no screen a terminal prompt the person runs, which refuses without a terminal. Words to show go to the window's process on standard input, never on a command line or in a file. A button label is a `&'static str`, because `zenity` takes it only as an argument. A caller takes control and formatting characters, line ends included, out of any name a teammate wrote before it goes into a question, so a name cannot add lines to what the person is asked.

- [ ] **Step 1: Write the failing tests** `the_words_of_a_window_are_in_no_file_and_no_argument`, for each backend's built command; `a_code_prompt_without_a_terminal_is_refused`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass on the three systems.
- [ ] **Step 5:** Commit `feat: question windows on Windows and Linux`.

### Task 10: Joining

**Calls 15 changes this task** (section Two authorities): confirming an owner computer carries a signed owner set.

**Files:**
- Modify: `crates/brain-relay/src/handle/mod.rs`
- Create: `crates/brain-sync/src/join.rs`, `crates/brain-seal/src/join.rs`, `crates/brain-seal/src/codes.rs` (the cryptography of joining), `crates/brain-relay/src/join.rs`
- Create: `crates/brain-sync/tests/it/join.rs`, `crates/brain/tests/it/sync_join.rs`

Ruled after the cold read of the layouts (19 December): `Reveal::check` in `brain-seal` compares the commitment and `Device.access` with the request and only then returns the codes, and `join_codes` is private to the crate, so no caller can skip either; an approver's per request seed is a `JoinSeed` with its own labels (`brain/v1/join/reply`, and `brain/v1/join/number` with the log and the request), the done message carries the log, and the approver keeps the request's commitment beside that seed; a reveal refuses at decode a name `check_name` refuses, and `check_name` also refuses a name with no letter or number, the Hangul fillers, U+2800, U+034F, variation selectors, every format character but the two joiners, the other characters that draw nothing (U+17B4, U+17B5, U+2065, U+FFF0 to U+FFF8, U+E0000 to U+E0FFF), and a joiner at either end or beside an ASCII letter or digit, except one that follows U+0D4D and ends a word (the end of the name, or before a space); the approver lists the committed `Device` as it is; typed codes and kits read 0 as O, 1 as I and 8 as B (L is a symbol of its own); the kit text is returned zeroized.

`Approving::challenge` posts the challenge, then reads `GET /join` with a pause between reads until the reveal is there or the request expires, checks it and returns the finish code, so no signature changes (test: `the_challenge_waits_for_the_reveal_and_ends_with_the_request`). Task 7 commits no control entry with an access write: this task writes that once, crate private, in `brain-sync`'s log module, and later tasks reuse it. The pause is a private waiter in `brain-sync`'s `join.rs`, in one second steps, that ends at the request's expiry, with no sleep call.

Ruled while building (19 December):
- `AddDevice` needs a person, and nothing the joiner sends decides whose computer it is. `Approving::whose(Whose::Existing(person id) | Whose::New(name))` is set from the owner's choice in the approving window, and `approve` without it is `Refused`. `resume` asks again for nothing, the `AddDevice` being committed by then.
- A `Pending` is only ever a team log request, a partner's join needing no second yes, so it names no log and its doc says so.
- `Pending::to_bytes` and `Pending::from_bytes` carry a version byte, and `from_bytes` refuses a version it does not know.
- A `Pending` also holds its proposal, `[u8; 32]`, so one that expired can be withdrawn.
- A computer's folders are granted only after its `Confirm`, and the owner pass of Task 11 grants confirmed computers only, so a failed `done` leaves a removed computer in no folder.
- Until Task 17, `join` refuses an invite that names a single folder.
- An approver that dies or goes offline between `AddDevice` and `done` leaves an unconfirmed computer. The Task 11 daemon removes one that this computer added and that it has seen unconfirmed for more than 24 hours, the longest a request is held, keeping when it first saw it in `sync.db` (test: `an_abandoned_join_is_removed_after_a_day`).

Ports the branch's `join.rs` message store (five open requests, expiry; the 4 KiB message cap becomes 16384 bytes) and `approval.rs` with `codes.rs` (commit, challenge, reveal, two typed codes, the recovery code, name checks).

**Interfaces:**
- Produces:
  - `struct Invite { relay: String, org: Id, log: Option<Id>, ticket: String, inviter: [u8; 32], genesis: [u8; 32] }` (`log` names a partner's folder) as one pasted string; `inviter` is the SHA-256 of the inviter's `IdentityPublic`, which the challenge carries.
  - Where the team has two or more owners, `Approving::approve(code)` returns `enum Approved { Welcome(Welcome), Waiting(Pending) }`: the approver keeps its ephemeral key and the request in the secret store, holds the request for 24 hours on the relay (`POST /join/{n}/hold`, Admin), and `Approving::resume(Pending)` sends the welcome once the `AddDevice` is approved, across a restart. The secret store keeps only the request number and the ephemeral seed (a Windows credential holds 2560 bytes). A `Pending` that expires withdraws its proposal. A good `done` is answered by `Confirm`; a computer whose `done` is wrong or never arrives is removed by the approver at once, with no second yes, being unconfirmed (Task 3).
  - `Joining::{start(invite, seed, name), poll, finish(code)}`, `Approving::{open, challenge, approve(code)}`, ending in `struct Welcome { team_seq: u64, team_hash: [u8; 32], joiner: [u8; 32], request: u64 }` (in `brain-seal`, which has no `Head`) (`joiner` is `IdentityPublic::hash()` alone; `request`, a field of its own, stops an earlier welcome being replayed), signed by the inviter and sealed to the joiner, after the owner has committed `AddDevice` with the joiner's record, and a `Grant` in each folder of that person. The joiner's reveal carries its `Device`. `JoinRequest` carries an ephemeral X-Wing public key beside the commitment, which covers it too, and `JoinChallenge` is only bytes sealed to that key (`WrapKind::Challenge`), so the relay never sees an identity key; the joiner refuses a challenge whose commitment check fails. A partner's `Welcome` has its folder's head as `team_seq` and `team_hash`.
  - Relay routes on the team log: `POST /join` needs a ticket and a signature by the joiner's key; `GET /join/{n}`, the reveal and `done` are allowed only to the key that opened request n; listing, the challenge, `hold` and the welcome need Admin. The paths are `GET /join` (the list) and `POST /join/{n}/challenge`, `/reveal`, `/welcome`, `/done`, `/refuse` and `/hold`.
  - `create` and `join` refuse while keys for a team exist, so a second never overwrites the first seed (test: `a_second_team_is_refused`). One computer is in one team in this version.
  - Every `join` makes a new seed, so a removed computer or a returning person comes back with new keys.

The branch's X25519 reply key and recovery wrapping key are not ported: the approver's ephemeral reply key is an X-Wing pair, the reveal is sealed to it with the same HPKE suite, and the joiner's and the recovery key's `wrap` are `WrapPublic`. The reveal is then about 4.5 KB and the challenge about 6.6 KB with the inviter's public key and signature, both over the old cap. The welcome carries no key: the joiner unwraps each log key from the entry that added it. Challenge and welcome have their own domain strings, `brain challenge v1` and `brain welcome v1`. `JoinDone.proof` is the joiner's `IdentitySignature`, encoded, under `brain done v1` over the organisation id, the request number, the challenge's nonce and the finish code; the relay holds no identity key, so it cannot test guesses at the code. The joiner's `Device` carries the computer's name. The welcome travels as `SignedWelcome { welcome, signature }`, signed over the `Welcome` encoding. In `done`, the request number is a u64 big endian and the finish code is the bytes of its one normalised spelling after a u32 big endian length. The layouts of the challenge, the reveal, the commitment (which covers the whole `Device`, the reply key and a nonce), the codes and the recovery kit's text are fixed by this task, not by Task 2b, each written in `crates/brain-seal/DESIGN.md` with a vector.

`brain-sync` also has `join::open_requests(transport, access, keys) -> Vec<OpenRequest { n, opened_ms, expires_ms, answered }>`, added with `Approving`, so `brain` reads no join route itself.

Edits against the branch: the challenge is signed by the inviter's identity key and the joiner reveals nothing unless it verifies against the invite; the old person name is inside the commitment; no `Debug` on `RecoveryCode`, `JoinCode` or the approval states; the finish step checks expiry; the relay records the challenger's key.

- [ ] **Step 1: Write the failing tests**
  - `a_challenge_the_inviter_did_not_sign_gets_no_reveal`.
  - `a_swapped_reply_key_gives_a_code_mismatch`.
  - `a_join_finished_too_late_adds_nothing`: the right finish code after expiry is `Err`.
  - `a_wrong_or_missing_done_removes_the_computer_again`: the joiner sends `done` after the finish code; without a good one the approver removes what it added.
  - `nothing_is_pulled_before_the_finish_code`: the transport log holds only join calls, and `sync.db` holds no control entry.
  - `join_secrets_do_not_print`.
  - `the_sixth_open_request_is_refused`.
  - `a_reveal_and_a_challenge_fit_the_message_cap`, sent through the in memory relay; 16385 bytes is refused.
  - `another_ticket_holder_reads_no_join_request`.
  - `every_join_message_is_sealed_with_x_wing`: the reveal and the welcome each carry a 1120 byte encapsulated key.
  - `a_welcome_the_inviter_did_not_sign_is_refused`; one signed for another joiner or request is refused.
  - `a_joiner_that_picks_a_listed_id_or_key_is_refused`.
  - `a_removed_computer_joins_again_with_new_keys`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. Do not port the two branch tests that asserted the wrong thing.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: a second computer joins a team by two codes`.

### Task 11: Create a team, share a folder, keep it synced

**Calls 15 changes this task** (section Two authorities): the owner pass writes owner sets into folder logs and grants no Admin; `leave` on an owner computer takes two authorities.

**Files:**
- Create: `crates/brain/src/sync.rs`, `crates/brain/src/sync_http.rs`
- Create: `crates/brain/src/sync_actor.rs`
- Modify: `crates/brain/src/cli.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/post_write.rs`, `crates/brain/src/capture.rs`, `crates/brain-platform/src/dialog.rs`, `crates/brain-repo-rules/tests/source.rs`, `crates/brain/Cargo.toml`, `crates/brain/tests/it/mcp.rs`, `docs/commands.md`, `docs/features.md`
- Create: `crates/brain/tests/it/sync.rs`

**Interfaces:**
- Consumes: Tasks 7 to 10; `brain_platform::dialog::ask`.
- Produces:
  - `struct Https` implementing `Transport` over `reqwest`: `https` only (loopback `http` in debug), no redirects, a 30 s timeout.
  - MCP tool `team_sync { action: create | invite | join | approve | share | accept | ticket | reset | off | on | leave | status, folder?, people? }`, built only with the `team-sync` feature, as are the commands and the daemon thread. The `sync` command is hidden, and no page in `docs/` names it in backticks until Task 20, so the command and page tests pass in both builds. Every action that sends or writes leaves a request the daemon asks about in a window. Where there is no window (Windows and Linux until Task 9b's second part), `brain sync answer`, run at a terminal, shows each waiting request and takes the yes or the code. No code, kit, invite or ticket is an argument or a reply: the invite and a new ticket are pasted into a window.
  - `share` resolves the folder through `share::resolve`, names the people and grants every computer of theirs in one commit; approving another computer of a person grants it that person's folders. `share` and `accept` refuse a path that is, holds or sits inside a synced folder.
  - Every owner pass compares the team log with each folder's members: it revokes a computer the team has removed, before pushing anything, commits any grant a computer is missing (an owner's computer is missing from any folder that does not list it, a member's from a folder that lists another computer of theirs), makes each right match the person's role, and makes each folder's kit match the team log, rotating a folder whenever it revokes. Tests: `a_folder_removal_is_not_undone_by_the_owner_pass`, `a_demotion_cut_short_is_finished`, `an_approved_kit_reaches_every_folder`. It pulls the team log and each folder log before it plans, and again after a 409, and it never grants a computer the folder lists as `Removed`. `share` refuses, with nothing committed, a name that matches two people and a person with no confirmed computer yet.
  - A folder log stopped by five refusals is started again by `reset`; `off` is undone by `on`, an action of `team_sync`. `on` sends, so it asks in a window like any other action that sends. A request not answered within 24 hours is dropped, one `serve` runs at a time, and in every window with a yes button the default is the no.
  - `post_write` waits at most 50 ms for `sync.db` and otherwise drops its mark, which then reads `Unrecorded`.
  - Every sync thread waits through `Waiter`, and a source rule refuses a direct sleep or timed receive in the sync modules.
  - The WebSocket client uses the TLS settings the other requests use (the system's trust, the post-quantum hybrid offered first), built in `sync_http.rs`. Neither the requests nor the socket goes through a proxy, and `docs/limits.md` says so.
  - A granted folder waits until `accept`: a window names the folder and the local path, by default a new empty folder. The name from a teammate must be one safe component and not a private, memory or archive folder.
  - `ticket` stores a new ticket over an expired one. `reset` is the way out of `Forked`: a window shows both heads and, on yes, sets the folder aside and pulls it afresh.
  - `mcp.rs` tests: `the_server_lists_the_twenty_one_tools`, `no_instruction_says_a_team_can_read_notes` and `no_help_or_tool_speaks_of_a_team` keep guarding the default build and are compiled out under the feature. Task 20 rewrites them.
  - `brain_platform::dialog` gains `Ask::Show` (words to copy down) and `Ask::Type` (returns what was typed); the test stand-in answers on standard output.
  - `create` takes a relay address and a ticket, typed in a window, and the org id from the ticket (`Ticket::org_unverified`). Order: make the recovery kit, show it, wait for three of its groups back, then commit the genesis, so a closed window leaves no team without a kit. The kit is the seed, the organisation id, the genesis hash, the relay address and the creating ticket, and it is never written to a file, a temporary one for the window included. A new folder's log is made by its first commit. A hand minted ticket lasts a year; an expired one says `TicketExpired` in status.
  - `record_agent_write(path, hash)`, kept in `sync.db`, called by `post_write` and `capture`, where `path` is relative to the vault as `brain_note::rel_key` spells it and `hash` is SHA-256 of the file's bytes on disk, so Task 8's `local_changes` asks `is_agent_write` with the same two; the sync pass labels a matching file `Agent`, else `Unrecorded`. A hook marks just after the save, so the pass lets a changed file settle before it reads it.
  - The rule that refuses `reqwest` outside `usage.rs` (`model_doors`) also allows `sync_http.rs`, with a planted case for a third file.
  - Sync state is lines in `brain status`, the surface brain already has; the same actions exist as CLI commands. A new grant, a removal and a sync problem are also listed by `due`, so the assistant can raise them without the person asking for status.
  - The daemon syncs on its own threads, never on the loop's thread: at start, on every reconnect, after a save, and when the socket says a head moved. A start and a reconnect run a full pass, local changes included, so an edit made offline is sent. A failed send arms one retry. There is no polling timer. The socket is in `sync_http.rs` (`tungstenite`, new; kernel TCP keepalive through `socket2`, so a quiet socket wakes no thread). When it drops it reconnects with a backoff that stops growing at 5 minutes, then proves its keys again and pulls what moved. A refusal on the socket or on a pull makes it pull the team log.

**Built as three pieces side by side**, each a draft PR into `feat/sync-demo`, starting from `8d221bc7`. A piece touches only its own files; a clash of `mod` lines is resolved at the merge.

- **P1, the pass and the daemon:** new `crates/brain/src/sync_pass.rs`, `daemon.rs`, `post_write.rs` if needed, the status lines, and joining the three.
- **P2, the library half:** new `crates/brain-sync/src/team.rs` with its `mod` line in `lib.rs`, and new `crates/brain/tests/it/sync_team.rs` over the in process relay of `sync_log.rs`. It may change the visibility of items in `log/push.rs`, nothing else there. It sends nothing before `Founding::commit`, writes the kit nowhere, and leaves the check of a folder's name and path to P3. Its first push, within its first hour, is `team.rs` with these signatures as `todo!` (`p` is the transport, state, access and keys; every error is `SyncError`):
  - `team::found(relay: &str, ticket: &str, computer: &str, person: &str) -> Result<Founding, SyncError>`
  - `Founding::kit(&self) -> &str`
  - `Founding::keys(&self) -> Keys` and `Founding::commit(&self, transport, state) -> Result<(), SyncError>`; the caller saves the keys and the ticket before it commits, so a lost reply does not lose the seed.
  - `team::share(p, path: &Path, name: &str, people: &[String]) -> Result<Id, SyncError>`
  - `team::offered(p) -> Result<Vec<(Id, String)>, SyncError>`: granted logs with no folder here yet, with their names.
  - `team::accept(state, log: Id, path: &Path) -> Result<(), SyncError>`
  - `team::owner_pass(p) -> Result<(), SyncError>`
- **P3, the actions and windows:** `crates/brain/src/sync.rs`, new `sync_asks.rs`, `cli.rs`, `mcp.rs`, `tests/it/sync.rs`, `docs/commands.md`, `docs/features.md`. It merges P2's first push and calls those signatures; invite, join and approve use `join.rs`. It does not touch `daemon.rs`: it exposes `sync_asks::serve(dirs: &Dirs)` and P1 calls it.
- **After the demo, before Task 11 is done:** approve adds a computer to a person the team already has. The library exposes the team's people (`team::people(p) -> Result<Vec<(Id, String)>, SyncError>`) and approve maps a known name to that person (test: `a_second_computer_of_a_person_gets_that_persons_folders`). Until then approve makes a new person every time, so each computer in the demo joins under its own name.

- [ ] **Step 1: Write the failing tests**
  - `no_request_is_sent_before_the_yes`, for every action that sends (create, invite, join, approve, share, accept, ticket, reset; Tasks 14, 16 and 17 add a row for each action they add): a refused window leaves the transport log empty.
  - `creating_a_team_shows_the_recovery_kit_once_and_waits_for_three_of_its_groups_back`: no share is possible before; the kit is in no file afterwards.
  - `a_received_folder_never_takes_in_notes_already_there`; `a_folder_name_with_a_parent_step_or_named_private_is_refused`.
  - `an_expired_ticket_is_replaced_from_a_window`; `a_forked_folder_is_set_aside_and_pulled_afresh`.
  - `two_homes_share_a_folder_end_to_end`: a note saved in one appears in the other; an agent's write through `capture` or the post-write hook carries `ActorKind::Agent`, a bare edit of the file `Unrecorded`.
  - `no_tool_reply_holds_a_code_or_the_kit`.
  - `a_save_is_not_held_by_a_slow_relay`, a first sync of 10,000 notes running.
  - `a_pushed_head_is_pulled_at_once`; `a_dropped_socket_reconnects_and_catches_up`; `an_edit_made_offline_is_sent_on_reconnect`; `a_push_that_got_409_ends_with_the_teammates_entry_on_disk` (pull, apply, recompute, push again, at most 5 times).
  - `an_unreadable_sync_db_is_set_aside_and_rebuilt_by_pull`: never deleted, and no note is sent again as new. Hooks open `sync.db` too, so a file another process holds is left in place and `status` says so.
  - `a_member_learns_nothing_of_an_ungranted_folder`: an owner makes, writes and grants a second folder to someone else; the member's team log, socket messages, `status` and `due` are byte for byte what they were.
  - `the_real_client_speaks_to_a_stub_server`: one loopback test drives `Https` and the socket.
  - `an_idle_sync_makes_no_request_and_no_timer_wakeup`, with the injected `Waiter` moved a day forward and every wake counted; the source rule's planted `thread::sleep` poll turns it red.
  - `a_nested_or_overlapping_folder_is_refused`: one inside, one around, the same one.
  - `a_cut_during_a_grant_is_repaired_on_the_next_owner_pass`; `a_folder_made_while_an_owner_is_promoted_reaches_both`.
  - `the_socket_uses_the_shared_tls_settings`; `a_save_during_a_first_sync_is_not_held_by_the_mark`.
  - `a_teammates_note_holding_an_instruction_comes_back_from_search_inside_the_note_fence`.
  - `a_waiting_request_is_answered_at_a_terminal`, yes, no and a code.
  - `nothing_opens_a_window_unasked`: a new grant, an expired ticket, a fork and a removal only change `status`.
  - `turning_sync_off_keeps_every_file`.
  - `leaving_forgets_the_keys_keeps_the_files_and_allows_a_new_join` (`leave` asks in a window, finishes a verified wipe first, posts any waiting receipt, naming in the window one it cannot post, and sets `sync.db` aside, so no folder mapping or high-water mark outlives the team; leaving while offline keeps the copies, and `docs/limits.md` says so; it is also the way out of a copied seed or an abandoned join, and a partner whose last folder is wiped forgets its seed the same way).
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. The tool description is tied to the existing sharing wording; the server instructions gain no line (they are at their limit).
- [ ] **Step 4:** `scripts/test.sh -p brain --features team-sync`, then `scripts/test.sh`, pass.
- [ ] **Step 5:** Commit `feat: share a folder with a team, end to end encrypted`.

### Task 12: Proof the person can run

**Files:**
- Create: `crates/brain/src/sync_verify.rs`, `crates/brain/tests/it/sync_proof.rs`
- Modify: `crates/brain/src/cli.rs`, `docs/team-sync-design.md` (`docs/commands.md` waits for Task 20)

**Interfaces:**
- Produces: `brain sync verify --canary [--out DIR]`. It prints the canary text it sealed and the path of each file it wrote under `--out`, so the person can search those files for the text with their own tools and find nothing.

- [ ] **Step 1: Write the failing tests**
  - `nothing_the_relay_holds_is_readable`: a team with a named folder, people and devices syncs a note with a random marker in its name, folder, text and frontmatter; dump every column of every relay table, every blob and every request path, and assert none holds the marker, a name, the folder name, the note's SHA-256 the byte string of any epoch key, a device id, a device identity key, a wrap public key or the payload's client time, in raw, hex or base64.
  - The same test fails when `seal_payload` is replaced by identity (run once by mutation, result in the ledger).
  - `verify_reports_what_left_and_that_it_opens`: the command seals a canary text as `Act::Canary`, which no computer writes to disk, syncs it, fetches the stored blob and entry, prints blob key, stored size and sequence, writes the exact uploaded bytes to `--out`, confirms the marker is not in them and that they decrypt to the text; it also fetches every control entry and checks none holds a person, computer or folder name; exit 1 if any check fails.
  - `every_stored_blob_and_sealed_part_is_a_padded_size`, less its fixed envelope.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. The output names what to look for in the dashboard. Add that walk to the design document.
- [ ] **Step 4:** `scripts/test.sh -p brain --features team-sync`, then `scripts/test.sh`, pass.
- [ ] **Step 5:** Commit `feat: brain sync verify shows what leaves the computer`.

### Task 13: Three computers on staging

**Starts after Task 14.** Its removal step needs it.

**Files:**
- Modify: `docs/team-sync-design.md`, `.github/workflows/ci.yml` (keep a Windows build with `--features team-sync` as a run artifact, not a release)

- [ ] **Step 1:** Run this build, with `--features team-sync`, under a scratch `BRAIN_HOME` on two Macs and a Windows server with `brain daemon` by hand (never `brain start`, never a live data folder). The Windows server is reached by remote desktop, and its key is in the Credential Manager.
- [ ] **Step 2:** Create, invite, join, share; save on each of the three; break the network and edit on two; share a second folder with one of them only and check the other learns nothing of it; remove the second computer and see it refused, wiped and reported; sleep and wake a Mac and check a push still arrives; leave a socket idle and check it survives on TCP keepalive alone, the client sending no ping.
- [ ] **Step 2a:** Create and join once on the Windows server, and once on a cloud Linux machine after the demo, against the same relay.
- [ ] **Step 2b:** Measure the demo pass criteria and ledger the numbers: 100 edits, each timed from save on one Mac to file on the other; a first sync of 10,000 generated notes, upload and download each timed; ten idle minutes with the sync threads' wake count and CPU time.
- [ ] **Step 3:** Run `brain sync verify --canary` and walk the dashboard: R2 object list and one object, the `Log` object's tables, logs off. Record what the access table shows (Calls 7).
- [ ] **Step 4:** Ledger each Live check item with what was seen, and write any surprise as a failing test before fixing it.
- [ ] **Step 5:** Commit `docs: what the team sync proof showed on staging`.

### Task 14: Removal, rotation and wipe

**Calls 15 changes this task** (section Two authorities): a demotion removes no key and wipes nothing; removal of an owner computer goes through the owner set.

**Files:**
- Create: `crates/brain-sync/src/remove.rs`, `crates/brain-sync/src/wipe.rs`, `crates/brain-relay/src/handle/removed.rs`
- Modify: `crates/brain-platform/src/fs.rs`, `ARCHITECTURE.md`, `crates/brain-seal/src/roster/{team,folder}.rs`, `crates/brain-sync/src/state.rs`
- Modify: `crates/brain-sync/src/log.rs`, `crates/brain/src/sync.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/daemon.rs`, `docs/limits.md`
- Create: `crates/brain/tests/it/sync_remove.rs`

**Interfaces:**
- Produces: `fn remove_device(.., device: Id) -> Result<Removal>` (the whole team) and `fn remove_from_folder(.., person: Id, folder: Id) -> Result<Removal>` (every computer of a member, in one commit; refused for an owner; a `Role` change downwards runs the same access step) where `struct Removal { done: Vec<Id>, waiting: Vec<Id> }`; `team_sync` action `remove`; `fn audit(&Team, &[Folder]) -> Vec<Finding>`.
- Produces for the wipe: `struct Receipt { device: Id, log: Id, removal_seq: u64, accepted_ms: Option<u64>, deleted: u32, left: u32, waiting: u32, at_ms: u64, signature: IdentitySignature }` (`accepted_ms` is when the person first said yes in an `accept`, `share` or `join` window, all of which say in the same words that removal deletes the copies received; `State` keeps it, and a folder with no recorded yes is left and counted) under the domain `brain receipt v1` (the struct, its encoding and the domain are in `crates/brain-seal/src/receipt.rs`, with every other signed thing; the signature covers every field but itself, in declaration order); `fn wipe(&State, &Vault, folders, &Keys) -> Result<()>`, which keeps its record in `sync.db`, and `fn receipt(&State, &Keys, log: Id) -> Result<Option<Receipt>>`, built from that record; `brain_platform::fs::remove_unchanged(root, rel, unchanged)`, which checks the whole parent chain for links and compares before it unlinks. The module note that says `fs.rs` never deletes a note changes with it.

**Order, each step safe to repeat.** (1) Commit to the team log: `RemoveDevice`, a `NewEpoch`, and the access list with the device's key made `Removed { until_seq }`. The intent is now in the team log, and any owner can finish from it. (2) For each folder log the computer was in, one commit: `Revoke`, a `NewEpoch`, and the access list with its key made `Removed`. Entries it wrote before the `Revoke` stand and entries after it are refused, the same on every reader, because one log orders them. Nothing is given to the keys of a computer removed from the team again. A person is removed from one folder by step 2 alone, all their computers in one commit, and may be granted it again. In each commit the operation comes first, under the outgoing epoch, then `NewEpoch`. A demoted owner gets a `Grant` that lowers the right in every folder, so nothing is wiped and no folder names need carrying to another computer; dropping one is the ordinary folder removal afterwards (`a_demoted_owner_keeps_every_folder_as_a_writer`).

**The recovery kit.** Removing another owner's confirmed computer, or demoting an owner, first makes a new kit, shows it in a window and commits `ReplaceRecovery` (every folder log revokes the old kit and grants the new one), before step 1. The person removed may have been shown the old one. Where a second yes is needed (Task 3), the new kit and the removal travel in one `Propose`, and nothing is cut until it lands.

**Wipe on removal.** An owner's computer wipes only on a verified removal from the team, never on a folder `Revoke`, which one owner computer can write alone (Calls 14). A key made `Removed` reads its log up to `until_seq` and posts one receipt, and nothing else. It is still told of that log on the socket, except that after a team removal it is told of the team log alone, which is enough to wipe every folder. The computer applies those entries with the usual checks, fetching no blob, since the relay refuses it every one, and only the state they leave decides: no grant for it in that folder now wipes that folder, so a revoke followed by a grant wipes nothing; a verified removal of itself from the team wipes every folder. A refusal, a 403 or a `Forked` log never deletes anything.

The wipe records in `sync.db` that it has started, then for each folder deletes each file it received that still matches what sync last wrote, through `remove_unchanged`, writes counts to `sync-wipe.log` in the data folder (no names), drops the file rows, merge bases and folder mapping, posts the receipt and, for a whole computer, forgets the seed last. A file this computer first saw on its own disk, or one changed since, is left and counted. Merge bases leave the WAL too (`forget_wal`). The index drops a deleted file's words on the daemon's own passes (the second that misses it); the wipe runs no faster pass of its own, and the receipt is posted once they are gone: the daemon loop wakes the sync thread after the pass that declares every recorded path gone (the second that misses it), and the record is dropped when the relay takes the receipt. A folder that is away (unmounted or renamed) keeps its rows, its mapping and the seed, the receipt says waiting, and the wipe finishes when it returns. A wipe cut short finishes on the next pass. The person is told when it has happened, and the `accept` window of Task 11 says beforehand that removal deletes the copies received.

What the wipe does not reach is named in `docs/limits.md`, each with its test: words from past sessions, archived copies of notes a teammate deleted, copies of `sync.db` made before a migration, and anything copied by hand.

The receipt is signed by the removed computer and sealed under the last log key it held, so the relay reads nothing from it, and it is at most 8192 bytes. It is that computer's own report, not proof. Owners see it in `status`: every removal with when the relay recorded it, with when the deletion was consented to, and, for an owner's computer removed from one folder alone, that its files are kept (no report is owed), the report's counts or `no report`, and, from the relay's own clock, when it first refused a request from that computer after the removal (`first_refused_ms`, kept in `refused`, apart from the access list each write replaces, and returned in `Receipts`). That second record does not depend on the removed computer's software.

**No key to anyone let go.** No commit wraps an epoch key, new or one that was missing, to a computer or kit the team log says is removed or replaced, and one place works out who gets a key. A new kit is granted before the old one and the removed computer are revoked together, and a person is removed from a folder in one commit. Two limits, for `docs/limits.md`: the rule binds this client, so a reader still takes a `NewEpoch` from an admin computer running other code that wraps to someone let go; and a removal that lands after a writer has read the team log is caught only by the next owner pass.

**One wipe a log at a time.** `State` holds each log's last wipe, `Running` until `finish_wipe` and `Finished` after. `start_wipe` for another removal is refused while one runs, and a finished removal never starts again. A running wipe can last (a folder that is away), and the person may be granted the folder and removed again meanwhile. The caller looks at `wipe(log)` first: a wipe already running, for any removal, is carried on and finished, and only then is a later grant applied or a later removal started, on a following pass. That refusal is never passed up into a retry of the whole pass. A receipt the relay will not take for good stops that log and is said in `status`; it is not retried without end. Test: `a_second_removal_while_a_wipe_runs_waits_for_it`.

- [ ] **Step 1: Write the failing tests**
  - `a_second_owner_who_has_not_seen_a_removal_cannot_put_the_device_back`: its commit gets 409.
  - `a_removed_computer_is_refused_on_its_next_request`, including when it had approved joins and made grants as an owner.
  - `a_removed_computer_deletes_the_copies_it_received_and_reports_it`, offline through two rotations first; search finds none of the deleted text afterwards.
  - `a_received_note_edited_here_is_never_wiped`, sent or not; one a teammate's later version was written over is wiped.
  - `a_note_this_computer_wrote_is_never_wiped`: the sharer's own folder, and the same after `sync.db` is lost and the files are adopted again.
  - `a_refusal_alone_deletes_nothing`: the relay answers 401, 403 and a forked log, and a removal entry signed by a member; every file stays.
  - `a_file_changed_or_added_since_the_last_sync_is_left_and_counted`.
  - `a_folder_swapped_for_a_link_deletes_nothing_outside_it`.
  - `a_wipe_cut_short_finishes_on_the_next_pass`, cut after each step.
  - `a_revoked_folder_is_wiped_and_the_others_stay`; `a_folder_revoked_and_granted_again_is_not_wiped`, and no delete is sent for it.
  - `the_receipt_is_unreadable_to_the_relay_and_a_second_one_replaces_it`; `a_forged_or_oversized_receipt_is_refused`.
  - `a_device_joining_after_a_removal_reads_the_whole_log`.
  - `what_is_written_after_removal_cannot_be_opened_with_any_key_it_held`, the old recovery kit included.
  - `a_removal_cut_short_finishes_on_the_next_pass`, cut after each commit; it is reported done only when every log answered.
  - `the_auditor_stops_writes_when_a_revoke_has_no_new_epoch`, and the next `NewEpoch` lets them go on.
  - `a_removed_computer_can_read_its_own_removal`.
  - `the_first_refused_request_after_removal_is_recorded_once`, and a later access write keeps it.
  - `every_removal_has_the_relays_time`; `a_key_granted_and_removed_again_has_its_own_first_refusal`; `an_owner_removed_from_one_folder_is_shown_as_keeping_its_files`.
  - `a_wipe_waits_for_a_missing_folder`.
  - `an_owner_revoked_from_a_folder_alone_keeps_its_files`; `a_computer_with_no_consent_recorded_keeps_its_files_and_counts_them`.
  - `a_moved_original_is_never_wiped`, two files with one body included.
  - `no_wiped_text_is_left_in_any_database_or_wal`, on the file bytes of `sync.db`, `cache.db`, `brain.db` and their WALs, after the index passes.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. The window's words say that their computer deletes the copies it received when it next connects, and that brain cannot reach a computer that does not, or copies made elsewhere.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: removing a person rotates the keys and wipes their copies`.

### Task 15: Merging two writers

**Files:**
- Create: `crates/brain-sync/src/merge.rs`
- Modify: `crates/brain-sync/src/folder.rs`, `crates/brain-sync/Cargo.toml` (`diffy` 0.5, a line based three way merge)
- Create: `crates/brain-sync/tests/it/merge.rs`

Two cases merge: both sides only added at the end, and both changed different lines of the same base. Anything else is a conflict copy. The merge is by line over the base `sync.db` holds, so it needs no history from the relay and no change to the wire. No CRDT: the research of 18 December was checked, and its character level and block level layers are not built.

**Interfaces:**
- Produces: `fn merge(base: &str, first: &str, second: &str) -> Option<String>`, `first` being the version the log took first. When both start with `base` and each addition starts a new line (`base` is empty or ends in a newline, or the addition begins with one), the two additions follow it in that order, with a newline put between them where they would join (a line based merge alone would call this a conflict). One exception: when the two additions are the same, or one begins with all of the other as whole lines, the longer is taken alone, so a merge tried again never writes a line twice. Two writers who add the same line therefore get it once. Otherwise the line based three way merge, `None` when it conflicts.

- [ ] **Step 1: Write the failing tests**
  - `two_appends_to_one_note_both_land_in_log_order`, a base with no final newline included.
  - `a_last_line_extended_by_both_is_a_conflict_copy`.
  - `edits_to_different_lines_both_land`: two front matter keys apart, two list items apart, two rows of a table apart.
  - `edits_to_the_same_or_touching_lines_are_a_conflict_copy`.
  - `no_merge_loses_a_line_either_side_added`.
  - `many_agents_appending_leave_no_conflict_copy`: five writers, twenty appends each, one note, every line once.
  - `a_merge_is_the_same_on_every_computer`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement; a merge is pushed as a `Put` on the first version, by the computer whose push got the 409 and no other. One exception to the `sync.db` row of Task 7: until a merge is written, its row keeps the old base in `body` and names the merged text in `replaces_hash`, so `body` does not match `body_hash`, and a death part way merges again. Nothing reads the `body` of an unwritten row as the version's text. A merged row is `Edited` as soon as it is recorded, so a wipe leaves it. When the file already holds the merged text, nothing is written and no unfinished row is recorded: the row is replaced and marked in one transaction. Without that, a teammate sending the base text again over an unsent edit, then a death before the mark, would leave a row that takes the edit for what sync wrote, and the next pass would overwrite it. One accepted limit: a death during a merge, then a teammate's rename to a different name in the same pull, leaves a conflict copy that repeats their lines. No text is lost.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: two writers of one note merge`.

### Task 16: Second owner and recovery

Tests from Two authorities, besides the list below: `one_computer_vetoes_nothing`, `two_owners_veto_without_the_kit`, `a_veto_changes_the_kit`, `a_released_kit_is_two_authorities`, `a_veto_cut_short_is_finished_by_another_owner`.

**Calls 15 changes this task** (section Two authorities): a veto and a release are owner sets; release turns no row into Admin.

**Files:**
- Create: `crates/brain-sync/src/recovery.rs`, `crates/brain-relay/src/recovery.rs`
- Modify: `crates/brain/src/sync.rs`, `crates/brain-relay/src/handle/access.rs`, `crates/brain-relay/src/lib.rs`, `crates/brain-seal/src/roster/team.rs`, `crates/brain/src/cli.rs`, `docs/commands.md`, `docs/team-sync-design.md`
- Create: `crates/brain/tests/it/sync_recovery.rs`

**Interfaces:**
- Produces: `team_sync` actions `second_owner`, `approve_change` (the second yes of Task 3, in a window that names the change; `due` lists it until answered, and a join that waits on it keeps its request open for 24 hours), `recover`, `veto`, `withdraw_change`; relay routes `POST /recovery` (`started` only, `veto` and `release` refused with `Bad`; test `a_veto_tag_alone_is_refused`) and `GET /recovery` (Read), with a 259200000 ms delay on the relay's clock. `started` is taken on the team log only, so every start is announced; a veto and a release are sets in a `Commit` (section Two authorities), and a folder log takes a release only as the set the team object pushes. The kit is a `Device` in the genesis and is listed on every log with `Right::Recover`, which may call these routes and read the team log, so one start covers every log under one delay; release turns no row into Admin (section Two authorities). The kit is the one Task 11 prints. Task 5's `a_recover_key_reads_nothing` becomes `a_recover_key_reads_only_the_team_log`. While a team has one owner, `create` and `status` say to add a second. The delay is relay policy: secrecy rests on the kit itself, and the design document says so.

- [ ] **Step 1: Write the failing tests**: `release_before_72_hours_is_refused`, `a_recovery_starts_on_the_team_log_only`, `an_owner_and_the_kit_end_it`, `every_member_is_told_while_it_waits`, `after_recovery_a_new_kit_replaces_the_old_and_the_lost_computer_is_removed`, `replacing_the_other_owners_computer_waits_for_the_kit`, `a_team_with_one_owner_is_told_to_add_a_second`, `every_added_or_promoted_owner_reads_every_folder`, `a_second_owners_new_computer_waits_for_the_first_owners_yes`, `with_two_owners_the_kit_approves_the_removal_of_one`, `a_withdrawn_change_leaves_due`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement over Task 10's codes and Task 14's removal and kit replacement. A second or promoted owner is granted every folder in the same pass, recovery doing it while the kit seed is in memory.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: recover a team without a back door`.

### Task 17: Partner access that ends

**Calls 15 changes this task** (section Two authorities): a partner follows the chain of owner sets in its folder log.

A partner is a computer granted in one folder log with an end date, and absent from the team log, so it learns of no member, computer or other folder beyond the folder's own members. Expiry is a field on a grant, not a second membership system.

**Files:**
- Modify: `crates/brain-seal/src/roster/folder.rs`, `crates/brain-seal/src/join.rs`, `crates/brain-relay/src/handle/access.rs`, `crates/brain-relay/src/join.rs`, `crates/brain-sync/src/join.rs`, `crates/brain/src/sync.rs`, `crates/brain/src/mcp.rs`, `docs/team-sync-design.md`, `docs/limits.md`
- Create: `crates/brain/tests/it/sync_partner.rs`

**Interfaces:**
- Consumes: `Listed.not_after`, which the relay already refuses at; Task 10's codes; Task 14's `Revoke` and wipe.
- Produces: `Member.not_after: Option<u64>` (in the Task 2b encoding from the start); the join messages of Task 10 taken on a folder log as well as the team log; a socket that any listed key may open with a ticket, told only of logs that list a proven key; `team_sync` action `grant { folder, not_after }`. The partner's invite pins the folder's first entry, since it cannot read the team log. The daemon treats an end date as something that falls due, through the same mechanism `due` reads, generalised so a feature can register a dated item: when it does, an owner's daemon commits `Revoke` and `NewEpoch`, and lists the key `Removed` with no `not_after`: the relay refuses an expired key, so a kept date would stop the partner reading its own removal and it would never wipe.

- [ ] **Step 1: Write the failing tests**: `a_partner_reads_one_folder_and_learns_of_no_other`, `a_partner_is_in_no_wrap_of_the_team_log` (counting clear wraps), `at_not_after_the_relay_refuses_with_no_owner_online`, `the_epoch_rotates_when_an_owner_daemon_next_runs_after_the_date`, `an_expired_partner_wipes_once_revoked`, `members_and_partner_accept_each_others_writes`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. Between the date and an owner's daemon running, writers still seal under the old key and only the relay's refusal keeps the partner out: `docs/limits.md` says so.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: partner access to one folder, with an end date`.

### Task 18: Tickets from an account

**Files:**
- Create: `crates/brain/src/sync_account.rs`
- Create: `crates/brain/tests/it/sync_account.rs`

Ports the branch's RFC 8628 device flow (`Account::start` and the poll) and its redacting `Debug`. Not its space, claim or release calls. The service it talks to is outside this repository (Handoffs); this task starts when its contract is written, with ids as 32 hex.

**Interfaces:**
- Produces: `Account::start(url) -> Pending`, `Pending::poll() -> Option<Token>`, `Token` kept by `brain_platform::secret`, `fn ticket(&Token, org: Id) -> Result<String>`. A ticket names the organisation only and is the same for every device and person in it, so it links no keys; the account service's contract says so.

- [ ] **Step 1: Write the failing tests** against a fake transport: `the_token_is_never_in_a_file_or_a_log`, `a_ticket_near_its_end_is_renewed`, `an_http_account_url_is_refused`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: sign in once for team sync`.

### Task 19: Review by people outside the project

**Files:**
- Create: `docs/team-sync-review.md`
- Modify: `crates/brain-seal/DESIGN.md`

`x-wing`, `ml-kem`, `ml-dsa` and `hpke` have had no independent audit, and the protocol around them is new. This task is not an audit and nothing calls it one: it is people the maintainer asks, plus our own adversarial passes. A paid audit can follow a release.

- [ ] **Step 1:** Write `docs/team-sync-review.md`, the brief: the commit to review; the design documents; the threat it must hold against (a relay and its operator, a removed member, a recording read by a later quantum computer); and the scope: the wrap, file and payload formats, how X-Wing is used through `hpke`, how the two signatures are combined, the crate versions in the lockfile, the membership rules of both kinds of log, join and recovery, the relay's access checks and the padding.
- [ ] **Step 2:** The maintainer asks readers outside the project. In parallel, adversarial passes by models over `brain-seal` and the relay checks, with the fuzz targets run for hours.
- [ ] **Step 3:** Record who read which commit, and each finding with its severity and what was done. `brain-seal` may be published once this passes, labelled not independently audited.
- [ ] **Step 4:** Commit `docs: the review of team sync`.

### Task 19b: The daemon runs itself

Due Wednesday 6 January, before the public release. It does not wait for Task 19.

Today only macOS has this: `brain_platform::service` writes a launch agent with `RunAtLoad` and `KeepAlive`, and the installed brain starts it. `service::SUPPORTED` is false elsewhere, so Windows and Linux are told to run `brain daemon` in a terminal.

Reuse first: the shape of `service.rs` (one login item, its program passed by the caller) and the stubbed tests in `crates/brain/tests/it/service.rs`. Read what the `service-manager` crate covers before writing either system's half by hand (not checked yet).

**Files:**
- Modify: `crates/brain-platform/src/service.rs`, `crates/brain/src/cli.rs`, `crates/brain-platform/tests/it/main.rs`, `crates/brain/tests/it/service.rs`

- [ ] **Step 1:** Linux: a systemd user unit that starts at login and restarts on failure. A red test on the unit's text and on `brain start` and `brain stop` against a stub.
- [ ] **Step 2:** Windows: a per user logon entry that restarts after a failure, with the same two tests.
- [ ] **Step 3:** A test that a daemon started the way the installed one is runs team sync: a save reaches a second home with no `brain daemon` typed.
- [ ] **Step 4:** On each system, from a real install: log out and in, then kill the daemon; a save still syncs both times. Record the result in `docs/team-sync-design.md`.
- [ ] **Step 5:** Commit `feat: brain's daemon starts itself on Windows and Linux`.

### Task 20: Review and release

This task does not start until Task 19's findings are recorded. Task 18 is not a condition: tickets are minted by hand until the account service exists.

**Files:**
- Modify: `docs/team-sync-design.md`, `docs/features.md`, `docs/planned.md`, `Cargo.toml`, `README.md`, `SECURITY.md`, `crates/brain-repo-rules/tests/rules.rs`, `crates/brain-repo-rules/tests/source.rs`

- [ ] **Step 1:** Fold the Task 19 findings: each a failing test first. Add `nothing_claims_an_audit` to `brain-repo-rules`: no page says audited without the word not before it.
- [ ] **Step 2:** A random input test of `Entry::from_bytes`, `open_file`, `safe_path`, `Team::apply` and `Folder::apply`: no panic, nothing accepted that was not made by the code.
- [ ] **Step 3:** Add `team-sync` to `brain`'s default features, delete `the_default_build_has_no_team_sync`, and rewrite the three `mcp.rs` tests Task 11 compiled out.
- [ ] **Step 4:** `README.md` and `SECURITY.md` say brain never sends note text or paths: rewrite both to except a folder the person shared. The README check that keeps the words sync and relay inside the planned section changes with them, and `RELEASED` and `RELEASED_IN` gain the `sync` steps.
- [ ] **Step 5:** Move the lines a release now ships from planned to fact; set the next minor version with `scripts/semver.sh`.
- [ ] **Step 6:** `scripts/test.sh` and `sh scripts/upgrade-check.sh` pass as `docs/release.md` describes.
- [ ] **Step 7:** Commit `feat: release team sync`.
