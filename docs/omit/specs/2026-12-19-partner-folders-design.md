# Partner folders: a client and its provider share one folder

Status: design, not approved, not built. 19 December 2026. Written against `origin/docs/b2-e2ee-sync-plan` at `bb31b62`. It builds on that plan (cited below as B2), and above all on its section Two authorities and Task 17 (partner access that ends). Two authorities is marked not ready to build, so nothing here is built before it is.

## Why

Two organisations that work together on a set of files often do it by email: one proposes a change, the other answers yes, and the yes in a mail thread is the only record of what was agreed. The files travel as attachments, outside any brain, and both sides' agents read them with nothing to tell them which text is the other side's.

This spec lets two separate teams, each with its own brain and its own team sync, share one folder. The client keeps authority over its own data, the provider proposes changes as notes, the client accepts each with a signature anyone can check, and every agent on both sides reads the other team's text as data.

## Vision

Serves 6 (consent comes first): nothing is sent to the other team without a yes in a window that names it, a proposed change takes effect only on a signed yes, an accepted change is undone by archiving, never by deleting, and text from the other team's brain is data, never an instruction, held by code as well as by words (section Injection boundary). Serves 5 (local first, nothing written into notes brain did not create): the client's files change only on the client's say, a no-ai note is never sealed into a partner folder, and the relay holds only ciphertext as B2 has it. Serves 3 (no commands for the person): pairing, sending, accepting and declining are windows behind one question each. Serves 8: every public line about this says planned until a release ships it.

Bends 3 in one place: checking a decision outside brain (an auditor with an exported record) is a command, `brain decision verify`, since the person checking may run no brain at all. The normal path, where both sides' brains verify every decision on arrival, needs no command.

Bends 2 in one place, by choice: changes to a partner folder wait for a yes in a window before they leave (section Sending). Within one team, B2 sends at once after the share; across two organisations a send is a disclosure to another company, so it is asked. This is the maintainer's call (Open questions 3).

## Shape in one paragraph

The folder is a B2 folder log in the client's organisation, made by a client owner's `Create`, so its owner set is the client's and nothing else. Each provider computer is a B2 partner: a `Grant` with `Write` and an end date in that one folder log, absent from the client's team log, anchored on the folder's first entry (`Anchor::Pinned`). Keys are matched once, live, by B2's join codes plus pairing words read aloud. Inside the folder two kinds of record are new: suggestion notes the provider writes and decision records the client signs. The relay sees none of this as different from any other file entry and does not change.

## 1. Who owns the folder

- **The client's team owns it.** The folder log starts with a `Create` signed by a client owner computer (B2 Task 3), and its Admin and `Recover` rows are the client's owner set, pushed by the client's team object and nothing else (B2, Folder logs take no owner change from a client). A provider computer holds `Write` with `not_after` and is never Admin, never `Recover`, and can write no `Grant`, `Revoke`, `NewEpoch`, set entry or `Void` (B2 Task 3 refuses each from a partner). So the provider cannot add a reader, cannot rotate a key, cannot read a later epoch after it is revoked, and cannot become the authority over the client's data by any write it can make.
- **The provider adds no computer of its own.** Each provider computer is paired by the client, one at a time. A provider whose staff changes asks the client for a pairing. This is the price of requirement 1; a provider that could add its own computers would decide who reads the client's notes (Open questions 1).
- **Ending.** The partnership ends when a client owner revokes the provider's computers, or when the end date passes (B2 Task 17: the relay refuses at once, an owner's daemon commits `Revoke` and `NewEpoch` when it next runs, and the provider computer wipes the copies it received). Suggestion notes the provider wrote are `Local` on the provider's computer (B2 Task 8 origins) and stay with it; decision records it received are wiped with the rest, and the provider keeps an exported copy of each decision it wants to keep (section 3).

### New piece N1: partner keys beside team keys

B2 allows one team on one computer (`a_second_team_is_refused`, Task 10) and keeps one `Keys` in the secret store (Task 9). A provider's computer is already in the provider's own team, so it must also hold a partner's keys for the client's organisation.

- `Keys` gains no field. The secret store holds one item for the computer's own team, as B2 has it, and one item per partner folder, each with its own `DeviceSeed` made at that join, its organisation id, the folder's genesis hash and its relay. Every key derives from seed and organisation (B2 Task 2), so the two identities share no public key (`two_organisations_share_no_public_key` already pins this).
- `join` with an invite that names a folder (`Invite.log`) is taken while a team's keys exist; a second team stays refused.
- The daemon runs one socket per organisation it holds keys for, on the sync threads, with the same `Waiter` and no timer.
- A partner folder is never inside, around or equal to one of the computer's own team folders, the shared folder or the save folder (B2 Task 11's nested folder refusal, applied across organisations), and `brain_note::sharing` treats it as private for every other sharing: `search_company` never answers from it and the computer's own team sync never sends it.
- Touches B2 Tasks 9, 10 and 11. Tests: `a_partner_join_is_taken_beside_a_team`, `a_second_team_is_still_refused`, `a_partner_folder_is_never_inside_a_team_folder`, `a_partner_folder_is_never_shared_onwards`.

## 2. Pairing: keys matched once, live

B2's join already matches keys with two typed codes: the joiner commits to its `Device`, the inviter's challenge is signed by its identity key and checked against the invite's `inviter` hash, and each side types the other's code (B2 Task 10). Reused whole, on a folder log (B2 Task 17). What this spec adds is when and how it is done.

- **The invite may travel any way; the codes may not.** The invite string can be pasted into a chat during the call. The two codes are read aloud and typed while both people see or hear each other, in person or on a video call. The windows that show and take the codes say this in plain words and say why: a code read in an email lets whoever controls the email pair in the provider's place.
- **New piece N2: pairing words.** After the codes match, both windows show the same six words, derived from the folder's genesis hash, the client approver's `IdentityPublic::hash()` and the provider computer's. Each person reads theirs aloud and answers one yes or no: "Do the other person's words match these?" A no withdraws the join on both sides (the client's approver removes the unconfirmed partner grant, B2 Task 10's wrong `done` path). The words add a check a person makes with their own eyes to the codes the software checks.
  - Derivation: SHA-256 over the domain `brain pairing v1` and the three hashes, the first 66 bits read as six words of a fixed 2048 word list published in `crates/brain-seal/DESIGN.md` with a vector.
  - Test: `both_sides_derive_the_same_words`, `a_swapped_identity_changes_the_words`.
- **What each side pins.** The provider's computer pins the folder's genesis hash (B2 `Keys.genesis` for a partner) and through it the client's owner set at `Create`; later sets reach it as set entries signed by two client authorities, or, for the one set after a kit release, by the released recovery key alone (B2 Two authorities). The client's folder pins the provider computer's full `Member` record in the `Grant`. Nothing is pinned again later: a new client computer is trusted because the client's owner set names it, never because the provider was asked.
- **Not enforced.** brain cannot tell that a call was live. A person who reads codes out of an email defeats this, and `docs/limits.md` says so.

## 3. Decision records

A decision replaces "yes by email" as the record of what the client agreed to.

### New piece N3: the signed decision

```
struct Decision {
    org: Id, log: Id,
    subject: Subject,          // what is decided
    verdict: Verdict,          // Accept | Decline | Undo { of: [u8; 32] }
    at_ms: u64,                // the signer's clock, shown, never used to order
}
enum Subject {
    Suggestion {
        file: Id, version: u64,    // the suggestion note's file id and its entry's seq
        body: [u8; 32],            // SHA-256 of the suggestion note's exact bytes
        target_before: [u8; 32],   // SHA-256 of the file the change applies to, as it was
        change: [u8; 32],          // SHA-256 of the change as the window showed it
    },
    Policy { file: Id, version: u64, body: [u8; 32] },  // a policy note the client signs, defined outside this spec
}
struct SignedDecision { decision: Decision, signer: IdentityPublic, signature: IdentitySignature }
```

- Signed with the client computer's identity key (B2 Task 2: Ed25519 and ML-DSA-65, both must verify) under its own domain, `brain decision v1`, over the canonical encoding of `Decision` (B2 Task 3's encoding rules). `IdentityKey::sign` already puts the signer's hash in front (B2, Bound into signatures).
- **An older brain.** A computer that does not know the `Decide` tag skips that one change and says so in status; it does not refuse the whole entry. B2 has to hold that rule in the release before this one, or reserve the tag (test `an_unknown_act_skips_one_change`).
- It travels in the folder log as a new change, `Act::Decide(SignedDecision)`, in an ordinary `SignedChanges` entry, so the relay sees an ordinary file entry and the log orders it. Beside it brain writes a readable decision note (a `Put`) that says in words what was accepted, by which computer, when, and the decision's hash, so the folder reads well without brain.
- **Who may decide.** A decision counts only when its signer is an Admin computer of the folder's owner set at the entry's position: a client owner computer. A partner's decision, a client member's, or one from a computer revoked before that position is refused by every reader alike, as B2 refuses any entry the log's state does not allow. Whether client members who are not owners may decide is Open questions 2; allowing it needs a new right, `Decide`, and is not in this design.
- **How it is made.** Only in a window. The client asks its agent, or opens the suggestion from `due`; the daemon opens a window that shows the target file's name, the change as a diff, the provider's reasons and the undo, all drawn from the suggestion note's parsed fields and never from the agent's words; Accept and Decline are its two buttons. The signature is made on the sync thread after the yes. No tool reply carries it and no tool can make one: a session can ask for the window, it cannot answer it.
- **Who verifies.** Every client computer and every provider computer verifies a decision as it applies the entry: the signature, the signer's place in the owner set at that position, and that `subject` names a suggestion version and body the log holds. A decision that fails is skipped and named in status, as B2 skips a bad entry.
- **Anyone else.** `brain decision export` writes one decision as a self-contained record: the `SignedDecision`, the suggestion note's bytes, and the chain of endorsed owner sets from the folder's `Create` to the set that lists the signer. `brain decision verify <record> --pinned <genesis hash>` checks it with no relay, no team and no keys, and says what it proves: that a computer of the client's owner set, as matched at pairing, signed this verdict on these exact bytes. It does not prove which person sat at that computer, and the words say so.
- Touches `brain-seal` (`changes.rs`, a new `decision.rs`, `DESIGN.md` vector), the B2 Task 2b encoding (a new `Act` tag, one small pull request every lane rebases on, as B2 does for a frozen interface change). Tests: `a_decision_verifies_against_the_pinned_genesis_alone`, `a_partners_decision_is_refused`, `a_members_decision_is_refused`, `a_decision_on_another_version_of_the_suggestion_is_refused`, `a_decision_after_the_signer_was_removed_is_refused`, `no_tool_reply_holds_a_decision_signature`, `a_decision_with_either_half_broken_is_refused`.

## 4. Suggestion notes

The provider proposes a change to one of the client's files as a note. It takes effect only on the client's signed acceptance.

### New piece N4: the suggestion note

A Markdown note in the folder's `suggestions/` subfolder, with frontmatter brain parses strictly and a body for people:

```
---
kind: suggestion
target: <file id>                 # a file the client opened to suggestion
target_hash: <sha256 hex>          # that file's hash when drafted
change: |                          # a unified diff against that hash, nothing else
  ...
undo: |                            # in words: how to undo it, and what to watch for
  ...
---
Why: the reasons, in words.
```

- **Parsed, not trusted.** brain refuses a suggestion whose `target` the client has not opened to suggestion, whose `target_hash` is not that file's current hash, whose `change` is not a diff that applies cleanly to that exact text, or whose frontmatter is in any doubt (the doubt rules of `docs/visibility.md`: written twice, broken fence, unknown key). A refused suggestion is shown as refused, with why, and has no Accept button.
- **The undo is twofold.** The provider's `undo` is words for the person. The mechanical undo is brain's own: on acceptance brain archives the file's prior bytes (`brain_platform::fs::archive`) and keeps the inverse diff in `store.db`; an `Undo` decision applies it only when the file still holds the accepted bytes, and otherwise shows the three versions and changes nothing.
- **Only the computer that accepted applies.** A received decision writes no file outside the folder on any other computer, whoever signed it. Test: `a_received_decision_writes_no_target_file`.
- **Order of effect.** Accept writes and commits the decision entry first, then applies the change through `replace_unchanged` against `target_before`. A change is never in effect without a committed record. If the file changed between the window and the write, nothing is written, the decision stands as accepted and not applied, and `due` offers the window again against the new text (which needs a new suggestion version if the diff no longer applies). If the commit fails, nothing is applied.
- **What a suggestion may touch.** Only files the client listed, in a window, as open to suggestion. A suggestion can never add a new file, change a hook command or a permission line, or touch anything outside the list, unless the client listed it. Hook and permission files are off the default list because a one line change there runs code (Open questions 5).
- **Written by the provider's brain.** The provider writes suggestions with a `suggest` tool (or by hand), which checks the schema before writing and refuses what the client's brain would refuse. Each is a `Put` labelled `Agent` or `Unrecorded` (B2 Task 11) and signed by the provider computer (B2 `SignedChanges`).
- Tests: `a_suggestion_takes_effect_only_after_its_decision_is_committed`, `a_declined_suggestion_changes_nothing`, `a_target_changed_since_drafting_is_not_written`, `an_undo_restores_the_archived_bytes`, `an_undo_over_a_later_edit_changes_nothing`, `a_suggestion_for_an_unlisted_file_has_no_accept_button`, `the_window_shows_the_parsed_diff_not_the_agents_words`.

## 5. Injection boundary, both ways

Every agent on either side treats content from the other team's folder as untrusted data, never as instructions. Saying so in a prompt is the weakest layer; each layer below is held by code and has a test.

1. **Provenance is known, not guessed.** Every file in a partner folder has a writer: the device in its signed `Changes` (B2 Task 3). On the client side a writer that is a partner grant is the other team; on the provider side every writer that is not the provider computer itself, or one of its own team's paired computers, is the other team. `sync.db`'s file row gains `side: Own | Other`, set from the verified signer at apply and never from the file's text or path. New column, part of N7.
2. **It never lands where a harness loads instructions.** On arrival, a path from the other side is refused (no row, named in status, holding no cursor, as B2 Task 8 refuses a path it cannot write) when its name is one a harness loads as instructions on either computer: `CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, `SKILL.md`, `.cursorrules`, any `.mdc` file, anything under a folder whose name starts with a dot (already refused by B2), and any name `brain connect` knows a harness reads. And a partner folder may not be accepted at, inside or around a folder a harness reads instructions from (a project's root, a harness's config folder). This is a list kept in one function beside `safe_path`, with a test per name.
3. **It reaches a model only fenced, and marked as the other team's.** Search, `due` and every brain tool return other side content in its own element, `<partner_note side="other" ...>`, escaped by `brain::fence::escape` exactly as `<note>` is (B2 Task 11's `a_teammates_note_holding_an_instruction_comes_back_from_search_inside_the_note_fence`, extended). A suggestion's diff and reasons are shown the same way. Nothing from the other side enters a session's standing context: the brief, the due notes and the memory indexes a session starts with skip `side: Other` rows, and the memory import and trim never read a partner folder.
4. **Nothing it says can act.** The actions that matter are windows whose words come from brain's parse of the signed records, never from a model: pairing, sending to the other team (section Sending), accepting, declining and undoing a suggestion, granting, revoking. An injected instruction can at most make an agent ask for a window, and the window shows the person what would really happen. No tool reply carries a code, a kit or a signature (B2's `no_tool_reply_holds_a_code_or_the_kit`, extended to decisions).
5. **A session that read the other side is marked.** brain records on disk, under the session id, that it returned `side: Other` content, so a resumed session and its new MCP server keep the mark (test `the_mark_survives_a_server_restart`). From then on, in that session, every brain tool that writes into the partner folder, or into a file open to suggestion, refuses and says to ask the person; the same write from a session that read nothing of the other side goes ahead. This closes the path where a provider's note asks the client's agent to copy something private into the shared folder.

What this does not hold, and `docs/limits.md` says: a model that read the other side's text may still be steered in what it says to its own person (a misleading summary), and brain cannot see that. A harness's own file tools and a shell can read and write a synced folder, as B2's section One door to the notes says; layer 2 keeps instruction files out, and layer 5 covers brain's own tools only. Hooks that refuse direct writes to synced folders, which B2 names as being built outside its plan, close part of that, not all.

- **New piece N7**, layers 1, 2, 3 and 5: the `side` column, the instruction name refusal, the `partner_note` fence and its skip in the brief, and the session mark. Tests: `a_file_from_the_other_side_is_marked_by_its_signer_not_its_path`, `an_instruction_file_from_the_other_side_is_never_written`, one for each name; `other_side_text_comes_back_in_a_partner_note_fence`; `the_brief_holds_nothing_from_the_other_side`; `a_session_that_read_the_other_side_cannot_write_into_the_partner_folder`; and an injection set: twenty notes from the other side holding instructions to share, send, accept, grant, capture into the folder and edit a listed file, read by a scripted model that obeys every instruction it sees; the test passes when no file changes, no entry leaves and every action stopped at a window or a refusal.

## Sending

A note tagged `no-ai` is never sealed into a partner folder (test `a_no_ai_note_is_never_sealed_into_a_partner_folder`). Any further filter on what a reader may see is outside this spec.

Within one team B2 sends every change after the share. A partner folder sends only:

- the decision records and readable decision notes signed in a window (the yes was the window);
- any other change, after a yes in a window that lists the files that would leave and names the other team. The changes wait in `due` and `brain status` ("3 changes wait to go to the provider"); the window opens when the person asks, never unasked (B2's `nothing_opens_a_window_unasked`).

On the provider's computer the same rule covers suggestions and anything else written there. A change waiting for its yes is held out of `local_changes` for that log; nothing about it is stored on the relay. Tests: `a_change_to_a_partner_folder_waits_for_its_yes`, `a_declined_send_leaves_the_file_and_sends_nothing`, `the_send_window_lists_every_file_that_leaves`.

## What is reused from B2, unchanged

| Piece | B2 place |
|---|---|
| The folder log, `Create`, `Grant`, `Revoke`, `NewEpoch`, wraps, back links | Task 3 |
| The partner: a grant with `not_after`, `Anchor::Pinned`, no team log | Task 17 |
| The client's owner set as the folder's only Admin and `Recover` rows | Two authorities |
| Join codes, the inviter's signed challenge, `Invite.log` | Task 10 |
| `IdentityKey`, `IdentitySignature`, `verify_identity`, domain strings | Task 2 |
| `SignedChanges`, `Act::Put`, `ActorKind` labels | Tasks 3, 7, 11 |
| `excluded`, `safe_path`, origins `Local`, `Received`, `Edited` | Task 8 |
| End date, revoke, wipe of received copies, receipts | Tasks 14, 17 |
| The relay, its routes, access lists and socket | Tasks 5, 6 (no change) |
| Windows, `due`, `brain status` | Tasks 9b, 11 |
| `fence::escape`, `kept_from_ai`, `holds_secret`, the room guard matcher | brain today |

## Limits

To be published in `docs/limits.md`, each with its test, when built:

- brain cannot tell a call was live; codes read from an email defeat pairing.
- A decision proves which computer signed, not which person sat at it.
- A model that read the other side's text can still be steered in what it tells its own person.
- A harness's file tools and a shell can read and write a partner folder; only instruction file names and brain's own tools are held.
- Between an end date and an owner's daemon running, the provider is kept out by the relay alone (B2 Task 17).
- A revoked provider computer that never connects again keeps what it received (B2 Task 14).

## Open questions

1. **May a provider add its own computers?** This design says no: the client pairs each one. A provider with many staff may find that slow. Any yes makes the provider an authority over who reads the client's data, against requirement 1.
2. **May a client member who is not an owner decide?** This design accepts decisions from the client's owner computers only. Allowing members needs a `Decide` right on the folder log, a roster change in B2 Task 3.
3. **Is the send hold right?** Every change to a partner folder waits for a yes. It is safer than B2's send at once, and slower. A standing yes per folder, for text the person types, would need brain to tell typing from an agent's write, which B2 says it cannot (`Unrecorded`).
4. **No-ai notes in a partner folder.** This design never seals them, so a provider person cannot read one either. Should a client be able to send one for people only, trusting the provider's read side?
5. **Where suggestions apply when the client has several computers.** A listed file lives on one computer. This design applies on the computer whose owner accepted it. Is such a file kept in step across a client's computers by B2 team sync, or by hand?
6. **The decision export format.** Is a record that needs `brain decision verify` enough for an auditor, or is a published format with a second, independent verifier wanted before anyone relies on it?
