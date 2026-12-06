# The knowledge service: a client's app answers from knowledge its specialist approved

Status: designed, not built, not deployed. 6 December 2026. Written against `origin/main` at `9541ec7`.

## Questions for the chief

Each has a recommended answer, and the design below assumes it. None blocks building the parts that run on one computer. All of 1 to 6 must be answered, and written into the client's terms, before the service answers anyone outside the client's own team.

1. **Where it runs.** A reader's question passes through the service and may describe an injury or a condition. Recommended: one small server per client with a hosting provider omit already names in its client terms, in the region nearest the client's readers, named in the terms.
2. **What is kept of a question.** Recommended: nothing. No question or answer text is written anywhere, only a count per day. The cost: the specialist gets no list of what readers asked that the knowledge could not answer.
3. **What counts as approval.** Recommended: the specialist's yes in a window on their own computer, which signs exactly what the service will serve, and the terms say that yes is their written approval.
4. **Leaving.** The specialist already holds their notes and every release they signed. Recommended: on the end of the service the server is deleted, there are no server backups to age out, and the terms say within how many days.
5. **Switching it off.** Recommended: omit may stop the service on a safety complaint or a legal demand, and the terms say so. omit has no way to publish: a release needs the specialist's key.
6. **The specialist's computer.** The approval window is macOS only. Recommended: confirm the first client's specialist has a Mac before the plan reaches publishing; if not, that part is redesigned.
7. **Release.** The specialist cannot publish until a brain release carries `publish`. Recommended: ship it as the next minor version, asked for when it is built and checked.
8. **Cost.** One small server per client fits well inside what hosting was assumed to cost. The figures are held privately.

## Vision

- Joins what the person already uses (1): the specialist publishes a folder of the notes they already keep.
- Never in the way (2): publishing adds nothing to a hook, a save or a session.
- No commands for the person (3): the normal path is an agent tool that leaves a request, and one window with a yes or no. `brain publish` is for tests and power users.
- Local first, and consent comes first (5, 6): nothing leaves the computer except the chosen folder, on a yes, each time. Notes marked private or `no-ai` never leave. Readers' questions are not kept.
- A recall regression is a top bug (7): the service ranks with brain's own search and no second ranking, and a question set is run against a release before readers meet it.
- Say only what a release does (8): this is designed and not built.

Principle 5 says local first: here approved notes live on a server omit runs. That is the yes it allows, and it is asked again at every change. The approval window is macOS only, which leaves Windows and Linux specialists out until their window exists.

## Done means

1. A specialist who keeps notes in a folder says, in their AI tool, to publish them; a window says what will change; on yes, the service answers from exactly those notes.
2. The client's app asks a question over HTTPS and gets back passages that are word for word from approved notes, each naming its note, heading, release and the day its words were approved; or it is told there is no approved answer.
3. Nothing is served that the specialist's key did not sign. A changed, forged, replayed or older release is refused.
4. A correction reaches the app without a restart: the next question after the new release is answered from it, and every answer comes wholly from one release.
5. A note removed from the folder, once published, is never served again.
6. No question or answer text is written to disk or to a log by the service or the proxy in front of it.
7. The server can be deleted and rebuilt from the specialist's computer alone.
8. A release answers a question set the specialist wrote, with the answered and unanswered counts shown, before readers meet it.

## Not goals

- No model runs on omit's side. The client's app writes the reply with the client's own model.
- No reply checks: those block or flag in the app's own reply path.
- No web editor, and no way for omit to write or change knowledge.
- No sharing between clients, and no network of brains. A client who wants to share does it in a later design, by their own yes.
- No second search. Which passages answer is decided by `brain_index`'s search and `is_gap`.
- No per-reader accounts, and no reader data in the service.

## Today

- brain runs on one computer. Its search, ranking and gap rule are in `brain_index` (`crates/brain-index/src/search.rs`): word search, bge-small vectors and a cross-encoder that judges the top 30, with a floor under which nothing is an answer (`RERANK_FLOOR`, fitted on fifteen questions of one person's notes).
- Both models read at most 512 tokens of a passage, and a note has one vector (`docs/specs/2026-11-30-own-store.md`, Long notes), so the end of a long note is judged by neither.
- The cross-encoder is built into the binary; the embedding model is fetched once and checked by hash; ONNX Runtime is staged by `scripts/fetch-ort.sh`, and CI runs the whole workspace on Linux.
- Searching records nothing by itself: gaps and counts are written by the callers.
- One window asks a yes or no (`brain_platform::dialog`), and `share` already shows the pattern: a command or tool leaves a request, the daemon asks, and only a yes acts (`crates/brain/src/share.rs`).
- Sync (draft pull request 55) is not merged and not deployed. The service does not depend on it.
- A running 0.7.0 daemon over about 14,500 notes held about 540 MB resident on an Apple silicon Mac (one reading, 6 December). The service's memory and latency on a server are not measured.

## Words

| Word | Means |
|---|---|
| specialist | the person whose knowledge it is, and the only one who approves it |
| published folder | the one folder in their notes that they chose to publish |
| release | every note being served, with its hash, in one signed document |
| passage | a word for word piece of an approved note |
| service | one running copy, for one client |
| app | the client's own software, which asks the service and writes the reply |

## How it works

```
specialist's computer                     the client's server             the client's app
published folder -> publish -> yes  --signed release-->  service  <--question--  app server
                                                           |------ passages ------>|
                                                                       the app's model writes the reply
```

### Ruling 1: one service per client

A service holds one specialist's knowledge for one client, on its own server, with its own address, key and tokens. There is no tenant id anywhere in the code, so no query can cross clients. A second client is a second server.

### Ruling 2: only a signed release is served

A release is a manifest and the notes it names.

- The manifest holds a format number, the release number, the hash of the manifest before it, the day and time of the yes, and each note's path (relative to the published folder) with the SHA-256 of its bytes.
- It is signed with the specialist's Ed25519 key, over the manifest's own bytes as sent, so nothing is re-serialised before checking.
- The service is configured with the specialist's public key. It accepts a release whose signature verifies, whose notes match their hashes, with no note extra or missing, whose number is one more than the current one and whose previous hash is the current manifest's.
- A service holding no release accepts any release that verifies, which is how a server is rebuilt.
- The service keeps every manifest it accepted, with the time it received it. A note's approved day is the yes of the first release in the current unbroken run that holds its current bytes.
- A release may be at most 20 MB. One with no notes is allowed and leaves nothing to answer from.

The specialist's computer keeps every release it signed. Whoever runs the server could still alter its disk; they cannot make an altered release verify, and the specialist's copies show what was approved. If the service's current release is not the last one the computer signed, publishing stops and says so.

### Ruling 3: publishing is a yes to a named change

- The published folder is chosen once and is kept in a file of its own in brain's data folder, which earlier releases never read.
- `publish` (tool, or `brain publish`) leaves a request, as `share` does. The daemon reads the folder, builds the release and opens a window: how many notes the app will answer from, and which are new, changed and removed, naming up to ten.
- Only a yes signs and sends. The notes signed are the bytes read before the window opened; a note edited while it is up goes in the next release.
- A note is left out, and counted in the window, when it is private by `brain_note::disclosure` (a `private` or inbox folder, or its `visibility` line), tagged `no-ai`, or holds what looks like a secret (`holds_secret`). A note left out that the current release serves is therefore removed by the next one.
- A note that cannot be cut into passages (Ruling 4) stops the release and is named.
- The key is made on the first publish and kept in brain's data folder, readable by its owner only. A lost key is replaced by putting the new public key on the server; the chain continues from the server's current release.

### Ruling 4: what is served is a passage, never rewritten

The service cuts each note's body into passages: at headings (outside code fences), and a section over 1,200 characters at blank lines, then at line ends. A single line over that stops the release at publish, so nothing is served that the models did not read. A passage's text is an exact slice of the approved note. Its title is the note's title and its heading path. Frontmatter is never served.

The service writes the passages of the current release into a folder of its own and indexes them with `brain_index`, as brain indexes any notes folder. Search, vectors, the cross-encoder, the floor and the gap rule are brain's.

### Ruling 5: the app asks a question and gets passages or nothing

All requests are HTTPS, from the app's server and never from a reader's device, with `Authorization: Bearer <token>`.

`POST /v1/ask`

```json
{ "question": "my knee hurts at the bottom of a squat, what should I change", "limit": 5 }
```

```json
{
  "release": { "number": 7, "approved_at": "2027-01-12T21:04:00Z" },
  "answered": true,
  "passages": [
    {
      "note": "squat/knee pain.md",
      "title": "Knee pain in the squat",
      "heading": "At the bottom",
      "text": "the approved words, exactly",
      "note_sha256": "…",
      "approved_at": "2027-01-12T21:04:00Z"
    }
  ]
}
```

- `answered` is false, with no passages, when `is_gap` says so. Brain's near misses are never sent: they were not judged to answer.
- `limit` is 1 to 10, 5 if absent. A question is at most 2,000 characters.
- The app's part of the bargain, written into its terms: the reply is written only from the passages, shows which it rests on, and says the specialist has nothing on it when `answered` is false or the service errs.

| Other | Does |
|---|---|
| `GET /v1/release` | the number, approval time and note count of what is being served |
| `PUT /v1/release` | publishing; accepted on the signature, as Ruling 2 says |
| `GET /v1/health` | no token; says only whether it is answering |

Errors: 400 for a malformed request, 401 for a missing or wrong token, 409 for a release out of order, 413 over a size limit, 422 for a release that does not verify or cannot be cut, 429 over the day's cap, 503 when no release is held. An error body names the reason and never repeats the question.

### Ruling 6: a correction is a new release, taken whole

The service builds the new release's index beside the one it is serving, embeds it, and only then switches. Questions are answered from the old release until the switch and from the new one after; none sees half. `PUT` answers after the switch, so the window can tell the specialist the app now answers from it. A passage whose words did not change keeps its vector. A release that fails to build changes nothing.

### Ruling 7: who can do what

| Who | Can |
|---|---|
| the specialist | publish, correct and withdraw knowledge |
| the app | ask, and read which release is served |
| omit | run, update, stop and delete the server; set the specialist's public key and the app's tokens |
| a reader | nothing: readers talk to the app |

Tokens are 32 random bytes; the server keeps their SHA-256, and holds two at once so one can be replaced without a gap. A day's cap on questions, set on the server, limits both a runaway app and copying the knowledge out question by question; per-reader limits wait.

### Ruling 8: nothing of a reader is kept

The service writes no question, passage list or reader field to disk or log. It logs the time, the route, the status and how long it took, and keeps a count per day of questions asked and answered. It never opens brain's activity store, which holds gap questions, and reads no past sessions. The proxy in front logs no bodies and no tokens. Memory is not wiped beyond what the program does.

## Backups and deletion

The server holds nothing that cannot be remade from the specialist's computer, except the day counts and the times it received each release. So there are no server backups. A lost server is rebuilt from the runbook and the last signed release, and the rebuild is rehearsed once before readers use the service. Ending the service deletes the server, its disk and its address. The specialist keeps their notes and releases, as plain files, whatever happens to the server.

## Where it runs

A Linux server with two shared cores and 4 GB of memory, one process, behind a proxy that holds the TLS certificate; the service listens on loopback only. The size is a starting guess from the one memory reading above and is measured before the first client: resident memory, the time to answer with 30 passages judged, and the time to take a release of 2,000 passages.

A function platform was set aside: it would need a second ranking in another language, and one that sleeps would index again each time it woke.

## Code

| Crate | Holds |
|---|---|
| `brain-release` (new) | the manifest, signing, verifying and the order rule; no network, no files beyond what it is given |
| `brain-serve` (new) | the service: configuration, cutting passages, building and switching an index, the four routes; not part of brain's end-user release |
| `brain` | `publish`: the request, the window, the key, sending, the kept releases, the tool |

## The smallest first version, and what waits

Built in this order, each its own pull request with its tests:

1. `brain-release`.
2. `brain-serve`: take a release from a file, cut, index, answer.
3. The routes, tokens, the cap and the switch.
4. `brain publish` with the window, then the `publish` tool.
5. The server runbook, the measurements and the question set.

That is enough for a client's own team, then readers once the questions above are settled.

Waits: publishing without a Mac; a second approver; per-reader limits; a list of unanswered questions for the specialist (needs a ruling on reader data); sync, where the service could one day follow a published folder as a read-only device; a reader's own AI asking the service directly; better handling of long notes in search; anything between clients.

## Tests that prove it

- A release with one byte changed in a note, the manifest or the signature is refused; so are another key, an extra or missing note, a replayed release, an older one and a skipped number. A path that climbs out of the folder is refused.
- Every passage returned is a substring of an approved note of the release named, for notes with headings, code fences, long sections, CRLF line ends and non-English text.
- A note with a `private` folder, a `visibility: private` line, a `no-ai` tag or a planted secret never appears in a release.
- A corrected note answers with the new words after `PUT` returns, and the old words are nowhere in any reply; a removed note is never returned.
- Questions asked in a loop across a switch each match one release.
- A planted marker string sent as a question is in no file under the service's folders and in no log line.
- A window answered no, left to time out, or unable to open sends nothing.
- Wrong, missing and replaced tokens; the cap; each size limit.
