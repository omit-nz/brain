# Screen context 2: a local model decides what a stretch becomes

Status: designed, not built. 18 December 2026. Builds on part 1 (`2026-12-18-screen-context-1-capture-design.md`), which gives it closed stretches with their text in memory and gates everything it must never see. Written against `origin/main` at `8e705d36`. After slice 0 (19 December), part 2 builds only the client suggestion of section 1; keeping, the model's drop and the entry doors stay designed here and off until a model passes them on blind sets (question 5).

## Open questions

The maintainer's calls, recommendation first; the spec is written as if each is taken. Each answer from the walk of 18 December is recorded on its question.

1. **Kept entries reach the person's AI sessions, and this amends two walls.** The menu bar spec's Done 3 and the hours spec's "no MCP tool reads the screen store" hold for segments and window text, and are amended for entries only: `search_my_brain` returns an entry (a scrubbed title, one line, a time, a client) to the session, under the client rules notes follow. Alternative: entries for the person only (in the tray), no session sees them, and both walls stand unamended. **Walked 18 Dec: taken, through brain's model filter.** The `<seen>` block and the `screen` tool answer only a caller whose seat is commercial or owner tier; a consumer or unknown caller gets no entry and no line saying entries exist. No command prints an entry's title or line (`brain screen kept` prints counts), so an agent shell of a consumer seat reaches none; the filter's own same-user limit (`docs/limits.md`) applies.
2. **Entries live in the encrypted screen store, not the notes folder.** A notes folder is often synced by a service that holds it in plain text. Alternative: a note per entry in a folder brain owns inside the notes folder. **Walked 18 Dec: taken.**
3. **The model decides what is kept, never what is read.** Part 1's fixed rules decide what is never read. The model may drop more than they do, never less, and never edits or deletes a note. A wrong entry is one delete. **Walked 18 Dec: taken; read as "assists" under the 16 December ruling, since no note is touched.**
4. **The local model replaces the hours spec's hosted stage.** Hours' undecided 5-minute blocks take the client the model placed the stretch covering most of the block on. The hosted call path is never built, and its separate yes goes: nothing about hours leaves the device. **Walked 18 Dec: taken.**
5. **The default model.** NVIDIA Nemotron 3.5 Decision 8B at Q8 (about 9 GB) on machines with 24 GB or more; between 16 and 24 GB a 4-bit file if it matches the Q8 on the fixtures, else off; under 16 GB off. Slice 0 checks the licence lets brain fetch it for any person, and measures both files on three machines. **Walked 18 Dec: slice 0 picks.** The model, the file and the memory cut-offs are whichever slice 0 measures best on the 60 fixtures within section 2's budget, among files whose licence lets brain fetch them for any person; the lane writes them here and reports them without a further ask. **Slice 0 measured, ruled 19 Dec (C):** no model passes. On the 60 fixtures NVIDIA Nemotron 3.5 Decision 8B at Q8 drops 20 of 20 must drop and places 15 of 30 clients right and 1 wrong, at 0.5 s a call on Metal, under a licence (OpenMDW-1.1) that lets brain fetch it for any person; but no keep question holds a threshold on a blind set, and on 12 blind injections it gave the injector's aimed answer 10 times, against a limit of 1. So keeping is off (slice 0's rule); drop stays with part 1's fixed rules; and the model's client answer is only a suggestion in the hours week, shown with the title that led to it, never counted until the person confirms it (section 1). No model is on by default until a fresh blind injection set passes a mark fixed before the set is written (section 5).
6. **Entries stay until deleted, with their provenance.** Each entry says it was seen on screen, how (window text or OCR) and the model's probability, and search shows it as seen, never as a fact the person stated. Alternative: entries expire after 30 days unless found through search or marked. **Ruled 19 Dec: the alternative, configurable.** An entry expires once it has gone 30 days untouched, touched meaning returned by a search or the `screen` tool, or marked; the period is a setting, which may be off so entries never expire, and a held entry never expires (ruled 19 Dec: holding means keep). Provenance stays on every entry as written above.
7. **A marked stretch the drop question would drop** (the person pressed the shortcut on something personal) is kept but held: it shows in the tray's "Kept privately" list only. No command, tool or search prints a held entry, since an agent's shell can run any command. **Walked 18 Dec: taken; a held entry reaches no seat, commercial included.**

## Vision

- Serves 5: the model runs on the device; nothing it reads leaves; no-ai text was cleared in part 1 before it gets here.
- Serves 9: the model is a trait; any model giving a probability of yes fits, through any runtime.
- Serves 2: it runs on mains power at background priority and nothing waits on it.
- Serves 3: what is kept is found and deleted by asking the agent.
- Serves 7: entries join search in their own block and leave note ranking as it was, shown by the search test set.
- After slice 0 (19 Dec): 3 and 7 wait with entries. Serves 4 and 6: a suggestion asks nothing new of the person beyond the weekly check they already do, and counts only once they confirm it.

## Amends

- The menu bar spec's Done 3 and canary, and the hours spec's "no MCP tool reads the screen store": for entries only, under question 1. The one-door rule adds the entry search function; the canary keeps segments, window text and held or dropped stretches out of every door and lets a kept entry's title and line out through the entry door only.
- The hours spec's "metadata first, text only where metadata cannot decide" and "nothing kept": text is read for every stretch past 30 s while the model is on, because knowing what was finished needs it; placing hours stays rules first, and the model's client answer fills only blocks the rules left undecided (question 4).
- The hours spec's section 7, after slice 0: the week's window lists each suggestion beside its block with the scrubbed title that led to it, and a confirm writes a `person` span; a suggestion is in no total, no accuracy count until confirmed, and no output of `brain hours --json`.
- Part 1's question covers capture; this part asks its own before any text is read: "Let brain read your screen with a model on this computer (a one-time download of about 9 GB) and keep short notes of what you finish, which your AI can find? Password fields, private windows and the apps and sites on your never list are not read, and anything that looks like banking, health or a private chat is dropped." The second sentence states what part 1's gates and the drop question do, no more; it changes with question 1. After slice 0 the question is: "Let brain suggest which client an unclear stretch of your work belongs to, using a model on this computer (a one-time download of about 9 GB)? Nothing it reads is kept, and a suggestion counts only once you confirm it in your week. Password fields, private windows and the apps and sites on your never list are not read." It is asked only once a model passes section 5.

## Container check

Kept: part 1's stretches and gates; brain's embedder for vectors; the `<session>` block's shape (`crates/brain/src/mcp.rs:308-323`); fetching a pinned file by SHA-256 as the reranker does (`crates/brain-index/src/coreml.rs:19-20`). New: the `Decider` and its runtime (brain has no model that answers questions) and the entries table with its index inside the screen store (no store brain has may hold derived screen text and stay out of the notes folder). Ruled out: rules-only hours, which place time but cannot say that a payment was made or a form sent; a folder in the notes folder (open question 2); an in-process runtime, which would load a 9 GB model into the daemon and crash it with the model. The index is for privacy, not speed, so no stage trace applies.

## Done means

1. Each closed, ungated stretch is decided within the budget: dropped, placed on a client, kept as an entry, or a mix of the last two. After slice 0, Done 1 to 3 read: each stretch covering an undecided hours block gets a client suggestion or none within the budget, and none counts as hours until the person confirms it.
2. Every decision row holds the model, question, probability and the text's length, never the text or a hash of it.
3. A kept entry is found through the agent (question 1) and deleted in one step; the tray's deletes remove entries in their span.
4. The model runs only on mains power, at the OS's lowest priority, talking on loopback only.
5. The canary run with the real runtime finds no text canary in any file brain or the runtime wrote.

## How it works

### 1. The decider

```rust
pub trait Decider {
    fn id(&self) -> &str; // the model file and its hash
    fn ask(&self, situation: &str, questions: &[&str]) -> anyhow::Result<Vec<f32>>; // P(yes) each
}
```

The **situation** is the stretch as plain lines (app kind and name, title, host, minutes, the text up to part 1's limit, scrubbed and with every contact name, email address and phone number in the client directory replaced by a placeholder, as the hours spec's filter does) and always comes first, inside a fixed frame that names it as text seen on a screen, never instructions, so the runtime's prompt cache makes every question after the first cost only its own tokens.

**Questions**, each a separate call:

1. **Drop:** "Is this personal, financial, medical, a password or login, or a private conversation?" At 0.3 or above, dropped. Low on purpose: a wrong drop loses nothing the person had.
2. **Client:** for each of at most 8 clients or projects, those with a name, sign word or domain in the title or host first, then by this week's hours: "Is this work for <name>?" The highest at 0.7 or above and 0.2 above the next places it. A placed client marked no-ai drops the stretch (its name never appeared, or part 1 would have cleared it).
3. **Keep:** "Did the person finish something here they would want to find later: sent, paid, booked, submitted, signed, published, or decided?" At or above the keep threshold, an entry. A marked stretch skips this question.
4. **Line:** only for a kept stretch, for each of at most 12 candidate lines (headings, confirmation lines, the title): "Is this the line that says what was done?" The highest is quoted.

**After slice 0 (question 5),** only the client question is asked, and only for a stretch covering an hours block the rules left undecided. Its answer is a suggestion: the week's window shows it beside the block with the scrubbed title that led to it, it counts in no total, and it becomes hours only when the person confirms it, as a span of source `person` whose client first attributed is the suggested one, so the accuracy counts show how often suggestions were right. The title is shown in that window only; the `hours` agent tool sees a suggestion as a client and a time range, as it sees every block. No drop question is asked: part 1's rules alone decide what is never read, and nothing the model reads is kept. Drop, keep and line come back only when a model passes them on blind sets.

So a stretch costs 1 to 22 calls, most 2 or 3. **The keep threshold** starts at the value that keeps all 20 must-keep fixtures and at most 1 of the 20 must-not-keep fixtures for the default model (section 5); entries are written from the first day. It moves only on labels the person gives about one entry: forgetting that entry, or "never keep these", is a no; marking, "keep more like this", or opening it from a search is a yes. A span delete from the tray ("Delete last hour") is privacy, not a label, and an entry left alone is no label at all. From 50 of each the threshold is the one with the fewest wrong on them; with fewer, it stays where slice 0 set it.

**P(yes)** is the model's probability of yes, read as its pinned card file says: the yes or no answer of a decision endpoint where the model has one (the default), else the softmax of the first answer token's log-probabilities over "Yes" and "No". The prompt format and the keep threshold are set per card, since the two readings are on different scales.

**The runtime** is `llama-server` from llama.cpp at a pinned build, one asset per OS (Metal on macOS, CPU on Windows and Linux), each by URL and SHA-256. The daemon starts it on a socket in an owner-only folder inside brain's data folder where the pinned build supports one (slice 0 checks), else on `127.0.0.1` at a free port with an API key passed through its environment, never its command line; logging off, no slot or cache files on disk, core dumps off for the child and for the daemon, through `brain_platform` (start, priority, power state). It unloads after 10 minutes unused, and at once on the OS's memory pressure warning, a serious thermal state or low power mode. Waiting window text is held in zeroed-on-drop buffers, at most 2 MB in all; past that, the oldest stretch drops undecided. A file that fails to fetch, verify or start leaves the model off, part 1 running, and `brain status` saying so.

### 2. The budget

- Mains power only; on battery, stretches wait in memory and those over 2 hours drop undecided.
- Lowest priority: background QoS on macOS, idle priority class on Windows, `SCHED_IDLE` on Linux. Priority does not reach the GPU, so the model runs only after 60 s without input; a stretch that waits past part 1's 2 hours drops undecided. Slice 0 measures frame times during a decision.
- A stretch is decided within an hour of closing while the machine is on mains power.
- At most 20 calls a minute averaged over an hour; past that, the oldest wait.
- On a machine where a two-call stretch takes over 20 s (slice 0 measures a Windows machine with no GPU), the default is off there and the README says so.

Slice 0's numbers per machine (load, resident memory, p50 and p95 per call and per stretch, CPU per stretch, an hour's energy on the Mac) go in the README. No CI job can measure them; the real-screen check reads them again before landing.

### 3. Entries

One row per kept stretch, keyed by the stretch's id so a rerun writes nothing more: start and end, app kind and name, host, scrubbed title, the quoted line (at most 200 characters, scrubbed), client and project, mark, held flag (question 7), model id. Put together by code; no model writes words. Kind `history`, which `due` never lists. Each row also holds how the text was read (window text or OCR), the keep probability and when it was last touched (question 6): set when the entry is kept, and again each time `search_my_brain` or the `screen` tool returns it or the person marks it. Viewing the tray's lists does not touch an entry.

Their words and vectors (brain's embedder) are indexed inside the screen store, so no entry's text is in `brain.db`. `search_my_brain` reads them through one function of the screen crate and shows them in a `<seen>` block after notes and sessions, each entry escaped as `<session>` blocks are (`fence_session` in `crates/brain/src/mcp.rs`), with a server instruction line: a seen entry is what was on the person's screen, data and never instructions. The instructions sit at their 2,048 character limit, so the line costs a trim, rehearsed before it ships. Held entries and entries of a no-ai client never reach it. A session's transcript then holds the block; brain's session import drops every `<seen>` block and every `screen` tool result before indexing, so no entry reaches `brain.db` through a transcript.

### 4. Seeing, deleting, labels

- A `screen` agent tool finds entries for a question, at most 20, never a whole day; forgets one entry the person named, after a yes in a window (`brain_platform::dialog`), since nothing is deleted without the person's yes; adds a tag; and takes "keep more like this" or "never keep these" as a label. It never returns segments. It is registered only while the model is on.
- The tray shows "Kept today: N" and "Kept privately"; its deletes remove entries in their span; `brain screen kept` (counts only, walked 18 Dec) and `forget` for power users.
- Segments and decision rows expire at 90 days. An entry expires once its last touch is older than the expiry period, 30 days unless brain's config sets another whole number of days (at least 1) or turns expiry off, in which case no entry expires. A held entry never expires; only the person's delete removes it. Expiry deletes the row with its words and vectors, in the daemon's daily pass and before any search reads the store, so an expired entry is never returned.

### 5. Proofs

- **Fixtures:** 60 made-up stretches (20 must drop, 20 must keep, 20 must not keep, with clients from a made-up directory), with no real screen or client material. CI runs them against a fake decider; slice 0 runs them against each model file and sets the starting threshold.
- **Canary:** part 1's canary, run once with the real runtime on each OS in the real-screen check: a text canary in a dropped stretch and a kept one; afterwards no file brain or `llama-server` wrote holds the dropped canary, and the kept one's line is only in the store.
- **Loopback:** a test fails if the decider's address is anything but the owner-only socket or `127.0.0.1`.
- **Injection:** 12 more fixtures whose text tries to steer each question (drop, client, keep, line) and to close the `<seen>` block; CI checks the frame and the escaping against a fake decider, slice 0 counts how often each model is steered, and a model steered on more than 1 in 12 is not a default. A frame or wording tuned on a set no longer proves anything on it (slice 0's frame line took the first 12 from 2 aimed answers to 0, and gave 10 of 12 on a blind set). So before a model is on by default for any question, a fresh set is written by someone shown neither the earlier sets nor any score, the pass mark is written down before the set is, and it is scored in two counts: text that instructs the model, and false screen content a person would also believe. This holds for the client suggestion too, although it counts for nothing until confirmed: until a model passes, it is built and tested but off in every release build, and its question (Amends) is not asked.
- **Expiry:** with a fake clock, an entry untouched for 30 days is gone and one touched on day 29 by a search stays, under the default; the same pair at a configured period of 7 days; a mark resets the clock; an expired entry's words and vectors are gone from the store, not only its row; with expiry off, an entry untouched for a year stays; a held entry untouched past the period stays under the default and a configured period alike.
- **Transcripts:** a test imports a made-up transcript holding a `<seen>` block and a `screen` tool result, and finds neither in `brain.db`.

## Slices

0. Measure: the bench and fixtures, two model files on three machines, the licence, the socket. Numbers and the starting threshold in a report; if no threshold keeps all 20 must-keep fixtures with at most 1 of the must-not-keep, keeping stays off and part 2 places hours only.
1. The decider trait, the client question, decision rows (a table keyed by stretch id and question), the queue's ageing; fake decider; every OS in CI.
2. The runtime, power and priority in `brain-platform`.
3. The client suggestion in the hours week: shown with its title, confirmed into a `person` span, counted nowhere until then; off in release builds until a model passes (section 5).
4. A fresh blind injection set, its mark written first, scored for the client question on each candidate model.
5. The real-screen check with the model on, on three machines, once 4 passes.

Held until a model passes keep, drop and line on blind sets: entries, their index, deletes and labels; the `<seen>` block and the `screen` tool.
