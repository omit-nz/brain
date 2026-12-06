# The knowledge service: a client's app answers from knowledge its specialist approved

Status: designed, not built, not deployed. 6 December 2026. Written against `origin/main` at `9541ec7`. One cold review, folded.

## Questions for the chief

Each has a recommended answer, and the design below assumes it. None blocks building the parts that run on one computer. 1 to 5 must be answered, and written into the client's terms, before the service answers anyone outside the client's own team.

1. **Where it runs.** A reader's question passes through the service and may describe an injury or a condition. Recommended: one small server per client, in the region nearest the client's readers, with provider and region named in the client's terms.
2. **What is kept of a question.** Recommended: nothing but a count per day. The cost: the specialist gets no list of what readers asked that the knowledge could not answer.
3. **What counts as approval.** Recommended: the specialist's yes in a window on their own computer is their written approval. The window gives counts and names up to ten notes; the full list of what changes is given to them just before it opens. If the terms need every changed word shown at the yes, this part is redesigned.
4. **Leaving.** The specialist already holds their notes. Recommended: at the end the server is deleted, there are no server backups to age out, and the terms say within how many days.
5. **Switching it off.** Recommended: omit may stop the service on a safety complaint or a legal demand, and the terms say so. What omit could change on its own server, and what would show, is in Ruling 2.
6. **The specialist's computer.** Answered in part, 6 December: the first client's notes are taken to be in English (both search models are), and their operating system is not known. So publishing is not macOS only: where no window opens, they approve in their own terminal (Ruling 3). To confirm with the client: which operating system.
7. **Release.** The specialist cannot publish until a brain release carries `publish`. Recommended: a minor version after the ones already promised, asked for when it is built and checked.

## Vision

The numbers are the principles of `VISION.md` (pull request 53).

- Joins what the person already uses (1): the specialist publishes a folder of the notes they already keep.
- Never in the way (2): publishing adds nothing to a hook, a save or a session.
- No commands for the person (3): on macOS the normal path is an agent tool and one window with a yes or no. Elsewhere this is bent: the person runs `brain publish` in a terminal and types an answer, until those systems have a window.
- Local first, and consent comes first (5, 6): nothing leaves the computer except the chosen folder, on a yes, each time. Notes that are not shareable or are tagged `no-ai` never leave. Readers' questions are not kept.
- A recall regression is a top bug (7): the service ranks with brain's own search, and the specialist's test questions are run before each yes.
- Say only what a release does (8): this is designed and not built.

Approved notes live on a server omit runs. That is the yes principle 5 allows, asked again at every change.

## Done means

1. A specialist who keeps notes in a folder publishes them: they are given what will change and asked, in a window on macOS and in their own terminal elsewhere, and on yes the service answers from exactly those notes.
2. The client's app asks a question over HTTPS and gets back passages that are word for word from approved notes, each naming its note, heading, release and the day its words were approved; or it is told there is no approved answer.
3. The service takes nothing the specialist's key did not sign. A changed, forged, replayed or older release is refused.
4. A correction, made by editing a note or with brain's `correct`, is out of the app's answers after the next publish, without a restart, and every answer comes wholly from one release.
5. A note removed from what is published is never served again by that server.
6. No question or answer text is written to disk or to a log by the service or the proxy in front of it.
7. A deleted server is replaced using the specialist's computer and one yes, with every note's approved time unchanged.
8. Before the yes, the specialist sees how many of their test questions the new release answers, and which lost their answer.

## Not goals

- No generative model runs on omit's side, only brain's two search models. The client's app writes the reply with the client's own model.
- No reply checks: those block or flag in the app's own reply path.
- No web editor, and no way for omit to write knowledge.
- No sharing between clients, and no network of brains. A client who wants to share does it in a later design, by their own yes.
- No second search. Which passages answer is decided by `brain_index`'s search.
- No per-reader accounts, and no reader data in the service.

## Today

- brain runs on one computer. Its search, ranking and gap rule are in `brain_index` (`crates/brain-index/src/search.rs`): word search, bge-small vectors and a cross-encoder that judges the top 30, with a floor under which nothing is an answer (`RERANK_FLOOR`, fitted on fifteen questions of one person's notes). A cross-encoder that scores nothing leaves an unjudged search that still returns word matches.
- Both models read at most 512 tokens, and a note has one vector (`docs/specs/2026-11-30-own-store.md`, Long notes), so the end of a long note is judged by neither.
- The cross-encoder is built into the binary; the embedding model and its tokenizer are fetched once and checked by hash; ONNX Runtime is staged by `scripts/fetch-ort.sh` (Linux x86_64 among its targets), and CI runs the whole workspace on Linux.
- Searching records nothing by itself: gaps and counts are written by the callers.
- One window asks a yes or no (`brain_platform::dialog`), and `share` shows the pattern: a command or tool leaves a request, the daemon asks, only a yes acts, and how it went is read afterwards (`crates/brain/src/share.rs`).
- `correct` writes a new note in the inbox that names what it corrects; it never edits the target (`crates/brain/src/capture.rs`).
- Sync (draft pull request 55) is not merged and not deployed. The service does not depend on it.
- A running 0.7.0 daemon over about 14,500 notes held about 540 MB resident on an Apple silicon Mac (one reading, 6 December). The service's memory and latency on a server are not measured.

## Words

| Word | Means |
|---|---|
| specialist | the person whose knowledge it is, and the only one who approves it |
| published folder | the one folder in their notes that they chose to publish |
| release | every note being served, in one signed document |
| passage | a word for word piece of an approved note |
| service | one running copy, for one client, with an id of its own |
| app | the client's own software, which asks the service and writes the reply |

## How it works

```
specialist's computer                     the client's server             the client's app
published folder -> publish -> yes  --signed release-->  service  <--question--  app server
                                                           |------ passages ------>|
                                                                       the app's model writes the reply
```

### Ruling 1: one service per client

A service holds one specialist's knowledge for one client, on its own server, with its own address, id, key and tokens. There is no tenant id anywhere in the code, so no query can cross clients.

### Ruling 2: only a signed release is taken

A release is a manifest and the notes it names.

- The manifest holds a format number, the service id, the release number, the hash of the manifest before it, the time of the yes, and for each note its path (relative to the published folder), the SHA-256 of its bytes and the time those bytes were approved.
- It is signed with the specialist's Ed25519 key, over the manifest's own bytes as sent.
- The service accepts a release whose signature verifies against its configured public key, that names its id, whose notes match their hashes with none extra or missing and no path leaving the folder, whose number is one more than the current one and whose previous hash is the current manifest's. A note whose bytes were in the current release must carry the same approved time; any other must carry this release's.
- A service holding no release for its current id and key takes any number, previous hash and approved times. That is the only first release.
- A rebuilt server gets a new id, so no earlier release can be replayed to it. The specialist's next publish, on a yes, fills it, carrying every approved time forward.
- The public key reaches the server once: connecting shows it as one line for the specialist to send to omit. A lost or changed key means a new key and a new id; a restart under them serves nothing, since the saved release does not verify under the new key and id, until the first release under them.

omit holds the server, so omit could set another key or alter the server's disk. The specialist's computer reads the id, key fingerprint, number and manifest hash from `GET /v1/head` before a publish, and stops, saying so, when they are not what it left there. That shows a changed key or release. Alteration of the served index by someone with root on the server is not detected.

### Ruling 3: publishing is a yes to a named change

- Connecting takes the service address omit gave and the folder. The folder is resolved as `share` resolves one (`share::resolve`) and may not be the whole notes folder. The address, folder and key are kept in files of their own in brain's data folder, owner only, which earlier releases never read. Publishing another folder is a new connect, and the next window says the folder changed.
- `publish` (tool, or `brain publish`) first replies with every note that is new, changed, removed or left out with why, and the test questions' result, then leaves a request as `share` does. The daemon builds the release and opens a window with the counts and up to ten names. The notes signed are the bytes read before the window opened.
- Only a yes signs and sends. How it went is said by `brain status` and by the tool when asked.
- Where no window can open (Linux, and Windows, where connecting an AI tool is not supported yet), the tool leaves no request and says to run `brain publish` in a terminal. There the command prints every note that changes or is left out and the test questions' result, and sends only when the person types the new release's number. No flag or setting answers it, and when its input is not a terminal it refuses. A program that drives a terminal could still type it; the window on macOS is the stronger yes.
- The computer keeps a signed release as pending until the service says it is serving it, and sends the same bytes again until then. It keeps every manifest, and note bytes only for the last confirmed and the pending release.
- `publish off` (tool or command) sends a release with no notes. Like `share_off` it asks in no window, since it only takes away. It is signed and numbered like any other.
- When a note being served has since been removed, become unpublishable or been overtaken, `brain status` says the app still answers from it until the next publish.

**What is published.** The folder is read with the vault walk. A note goes in only when all of these hold, and is otherwise left out and listed:

- `Note::parse`, given its path relative to the notes folder, reads it as `Shared`. So private and inbox folders at any depth, `visibility: private` or `listed`, broken frontmatter and unknown values are all out (`docs/visibility.md`).
- It is not working memory, a room post or a meeting note.
- It is not tagged `no-ai`: no frontmatter tag, split at commas and spaces, any case, with or without `#`, and no `#no-ai` word in the body. A `tags` value that cannot be read leaves the note out. This rule is new and lives in `brain-note`.
- `holds_secret` is false.
- No note in the vault corrects or supersedes it. So a correction written with `correct`, which lands in the inbox, withdraws the old advice at the next publish; the new advice is served once its note is in the published folder and shareable.

A note left out that the current release serves is therefore removed by the next one.

**Test questions.** A `questions.md` at the root of the published folder, one question a line, is never published. Before the window opens, the computer indexes the new release's passages as the service would and asks each. It reports how many are answered, and which the current release answers and the new one does not. It informs the yes and blocks nothing. With no file, it says there are none.

### Ruling 4: what is served is a passage, never rewritten

Each note's body is cut into passages: at headings (outside code fences); a section too long at blank lines, then line ends, then sentence ends, then spaces (and in Chinese and Japanese, which write none, between characters). A passage with its title and heading is at most 380 tokens of the embedding model's tokenizer, and a question at most 120, so the two fit the 512 the models read. A test holds the cross-encoder to the same bound. A single word over the limit stops the publish and names the note. A passage's text is an exact slice of the approved note. Frontmatter is never served.

The cut lives in `brain-release`, so the computer and the service cut alike. The service writes each release's passages into a folder of its own and indexes it with `brain_index`. Search, vectors, the cross-encoder and its floor are brain's. This is a rule for the service, not the long-notes spec brain still owes its own search. Both models are English.

### Ruling 5: the app asks a question and gets passages or nothing

`POST /v1/ask`, from the app's server and never from a reader's device, over HTTPS, with `Authorization: Bearer <token>`:

```json
{ "question": "my sourdough is too sticky to shape, what should I change", "limit": 5 }
```

```json
{
  "release": { "number": 7, "approved_at": "2027-01-12T21:04:00Z" },
  "answered": true,
  "passages": [
    {
      "note": "dough/sticky dough.md",
      "title": "Sticky dough",
      "heading": "At shaping",
      "text": "the approved words, exactly",
      "note_sha256": "…",
      "approved_at": "2027-01-03T02:10:00Z"
    }
  ]
}
```

- `answered` is true only when the search was reranked and left a hit. Near misses are never sent. A search the cross-encoder could not judge is a 503, never an answer, and the service does not start without both models.
- `limit` is 1 to 10, 5 if absent.
- The app's part, written into its terms: the reply is written only from the passages, shows which it rests on, and says the specialist has nothing on it when `answered` is false or the service errs.

| Other | Token | Does |
|---|---|---|
| `GET /v1/head` | none | service id, key fingerprint, release number, manifest hash, approval time, note count, and whether a release is building or failed. No knowledge |
| `PUT /v1/release` | none: the signature is the authority | 200 when the release sent is the one served; 202 when it is verified and building, a resend of the one building included; 409 while another builds or when out of order |
| `GET /v1/health` | none | whether it is answering |

Errors: 400 for a malformed request, a bad `limit` or a question over its limit; 401 for a missing or wrong app token; 413 for a request body over 20 MB; 422 for a release that does not verify or cannot be cut; 429 over the day's cap; 503 when no release is held or the search cannot judge. An error names the reason and never repeats the question.

### Ruling 6: a correction is a new release, taken whole

The service builds the new release in a folder of its own while the current one answers, takes over the vectors of unchanged passages, embeds the rest, and only then switches. Questions are answered wholly from one release. A verified release is saved before it is built, so a restart finishes the build. A build that fails changes nothing that is served. After a switch the old release's notes, passages, index and vectors are deleted; its manifest stays.

At start the service verifies the saved release's signature again before serving what was built from it.

### Ruling 7: who can do what

| Who | Can |
|---|---|
| the specialist | publish, correct and withdraw knowledge |
| the app | ask |
| omit | run, update, stop and delete the server; set its id, public key and app tokens |
| a reader | nothing: readers talk to the app |

Tokens are 32 random bytes; the server keeps their SHA-256, and holds two at once so one can be replaced without a gap. A cap on questions per UTC day, set on the server, limits a runaway app and copying the knowledge out question by question. Per-reader limits wait.

### Ruling 8: nothing of a reader is kept

The service writes no question, passage list or reader field to disk or log. It logs the time, route, status and duration, and keeps a count per day of questions asked and answered. It never opens brain's activity store, which holds gap questions, and reads no past sessions. The proxy in front logs no bodies and no tokens. Memory is not wiped beyond what the program does.

## Backups and deletion

A server holds nothing the specialist's computer cannot remake, apart from its day counts and its own settings (id, key, token hashes, cap). So there are no server backups. A lost server is rebuilt from the runbook with a new id and new tokens, and filled by one publish; the rebuild is rehearsed before readers use the service. Ending the service deletes the server, its disk and its address. The specialist keeps their notes and manifests, as plain files, whatever happens to the server.

## Where it runs

A Linux x86_64 server with two shared cores and 4 GB of memory, one process, behind a proxy that holds the TLS certificate; the service listens on loopback only. `brain-serve` is built from a tagged commit and updated by hand from the runbook; the end-user release does not carry it. The size is a starting guess and is measured before the first client: resident memory, the time to answer with 30 passages judged, and the time to build a release of 2,000 passages.

A function platform was set aside: it would need a second ranking in another language, and one that sleeps would index again each time it woke.

## Code

| Crate | Holds |
|---|---|
| `brain-release` (new; may depend on `brain-note`) | the manifest, signing, verifying, the order rule, the passage cut |
| `brain-serve` (new) | the service: settings, building and switching releases, search, the routes |
| `brain-note` | the `no-ai` rule |
| `brain-index` | one function to take vectors over from another index, as the upgrade to the own store already does |
| `brain` | connect, `publish`, the request and window, the key, sending, test questions, status, the tools |

Also changed: the layer list in `brain-repo-rules`, `ARCHITECTURE.md`, `docs/visibility.md` (publishing is a second way out), `README.md` once released, and the MCP tool list and instruction tests.

## The smallest first version, and what waits

Built in this order, each its own pull request with its tests:

1. `brain-release` and the `no-ai` rule.
2. `brain-serve`: take a release from a file, build, switch, answer.
3. The routes, tokens, the cap and pending builds.
4. Connect, `publish` with the terminal approval, `publish off`, the macOS window, test questions, status, then the tools.
5. The server runbook and the measurements.

That is enough for a client's own team, then readers once the questions above are settled.

Waits: an approval window on Linux and Windows; a second approver; per-reader limits; a list of unanswered questions for the specialist (needs a ruling on reader data); sync, where the service could one day follow a published folder as a read-only device; a reader's own AI asking the service directly; other languages; anything between clients.

## Tests that prove it

- A release with one byte changed in a note, manifest or signature is refused; so are another key, another service id, an extra or missing note, a path leaving the folder, a replayed, older or skipped number, and a changed approved time on unchanged bytes.
- Approved times hold across edit, revert, remove, return, rename and a rebuilt server.
- Every passage is a substring of an approved note of the release named, and with its title fits the token limit, for headings, code fences, long lines, CRLF line ends, CJK text, tables and URLs. A question known to be answered returns at least one.
- A nested `private` or inbox folder, `visibility: private` and `listed`, broken frontmatter, every `no-ai` spelling, a planted secret, a room post, a meeting note, working memory and a note overtaken by `correct` never appear in a release.
- A corrected note's old words are in no reply after the switch; a removed note is never returned; old release folders are gone.
- Questions asked in a loop across a switch each match one release. A service killed mid build serves the old release and then finishes.
- The same release sent twice answers 200 or 202, never 409; a lost reply recovers on resend.
- A search the cross-encoder cannot judge answers 503.
- A marker string sent as a question that returns 200 is in no file under the service's folders and in no log line.
- A window answered no, left to time out, or unable to open sends nothing. In a terminal, anything but the new number sends nothing, and input that is not a terminal is refused. Both ways to a yes run on all three systems in CI, the window by its test stub. `publish off` leaves nothing answered.
- A server with a changed key, id or head stops the next publish with the reason.
- Wrong, missing and replaced tokens; the cap across midnight UTC; each size limit.
