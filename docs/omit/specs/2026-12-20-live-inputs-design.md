# Live inputs: public news on a watchlist, and the loop that lets brain learn by itself

Status: designed, not built. 20 December 2026. Written against `origin/main` at `dc03326`, the sources design on branch `worktree-brain-sources-spec` (`docs/omit/specs/2026-12-07-sources-and-rollouts-design.md`, "the sources design"), and the screen context specs on branch `worktree-screen-context-spec` (`docs/omit/specs/2026-12-18-screen-context-1-capture-design.md` and `-2-decider-design.md`, "screen part 1" and "screen part 2"). It builds on the take of 10 December, which was not built.

The ask: a deterministic, minimal pipeline that brings the latest public news on a subject, a business or any filter a client chooses into their brain. It also asks how that pipeline, screen context, research a note starts and maintenance make one loop, so a new client gets value fast.

## Open questions

Each has a recommendation, and the design below assumes it. Dates in this spec are estimates.

1. **Where the pipeline runs.** Recommended: on the client's own computer, as a source program the sources runner starts. In slice 1 no watch term leaves the computer: the program fetches whole public feeds and filters them locally. The alternative is the take's hosted Cloudflare Worker, which omit would run. It sends the watchlist (rivals, regulators, suppliers, topics) to omit. A watchlist is not client data, but it shows what a business is worried about. Principle 5 lets data leave only for the person's own devices, their sync and their AI vendor, so the Worker bends it and needs its own yes. The program is one codebase with one output either way, so a hosted mode can come later (slice 7) for clients who say yes to it.
2. **Item words before hours' name filter.** The sources design (its Question 4) gives agents no title, gist or link of any item, and does not search items by their words, until hours builds a filter for a no-ai client named in text. That filter was never built (screen part 1, section 3). It is now not planned: the client no-ai mark was removed on 8 December (pull request 118, noted in the sources design's status line). Under that rule a news item reaches no agent, so the feed is useless. Recommended: a source declared `public` (it reads only the public web and holds no client data) has its title, gist and link read and searched from slice 2 on. The sources design's people check still runs when an item arrives: an item that names a person with a `record` decline loses its words, and one that names a person with an `ai` decline is withheld. This amends that design's Question 4 for public sources only.
3. **A language model in slice 1.** Recommended: none. Relevance comes from fixed alias rules plus the cross-encoder brain already ships (`crates/brain-index/src/rerank.rs`), and the gist is cut from the publisher's own words by code. A language model's relevance step (Ruling 6) is built only if the labelled set shows the cross-encoder below the bar, and only after a blind injection set passes (Safety). On 19 December the best local model gave the injector's answer on 10 of 12 blind injections (screen part 2, Question 5).
4. **Who writes the gist.** Recommended: code, not a model. The gist is the publisher's own description or opening sentences, cut at 60 words on a sentence end. A model-written gist is a way for a page to put words in a client's brain. Screen part 2 keeps the same rule for entries ("Put together by code; no model writes words", its section 3).
5. **Keys for watch topics.** The sources design's `about` kinds are closed: `company`, `note`, `app`, `release`, `flag`, `person` (`crates/brain-index/migrations/store/0004_sources.sql` on its branch). Recommended: no new kind. A rival, a regulator and a supplier each have a domain, so they are `company` keys, and those tie to a client of the same domain in hours' directory as that design rules. A topic is found by its words. This keeps the take's "no new schema fields". If agents are measured missing ties, a `watch` kind is added before sources ship, while the check constraint can still change without a rebuild.
6. **Search engines.** Recommended: none until slice 5. Slice 1 reads only RSS and Atom feeds from an allowlist of outlets, and the watched organisations' own newsrooms. A search API learns every query, and its terms of use have to allow automated use. Both are checked before slice 5 names a provider.
7. **What is kept of a page.** Recommended: only a title, at most 60 words of the publisher's own summary, and a link. That matches the sources design's "Not goals" and the own store spec's gists (`docs/specs/2026-11-30-own-store.md:198-204`). A legal read of that rule, for the countries omit's clients are in, comes before any client but omit gets the feed.
8. **What "acted on" means.** Recommended: an item counts as acted on when it was returned to an agent and then its link appears in a note saved within 14 days, or the person marks it. It is counted on the computer. omit gets the count only once `docs/usage.md` lists the new fields, with counts and never words.
9. **Where the code lives.** The sources design maintains no connector in this repository beyond two examples (its "Not goals"). Recommended: the news program lives here as one generic program, `crates/brain-news`, which reads public feeds with no account and no credentials. It is not a per-service connector. This bends that "Not goal", and the bend is written into both specs.

## Vision

- **1, joins what the person already uses.** Items land through the sources contract, beside the notes they already keep. The watchlist names organisations and topics the client already follows.
- **2, never in the way.** The program runs on the sources runner's own thread, weekly by default, with a 5 minute limit. No hook, save or session waits for it.
- **3, no commands for the person.** The watchlist is set through the agent and one yes window. `brain-news run` and `brain-news replay` are for tests and power users.
- **4, work, then right, then fast.** Slice 1 is complete end to end on omit's own topics before anything is tuned. It counts what gets acted on before any client sees it.
- **5, local first.** In the recommended mode nothing about the client leaves the computer: the program fetches whole public feeds and matches the watchlist locally. The fetches tell each outlet's server that this address read its feed, as any reader's would. The hosted mode in Question 1 bends this principle and waits for its own yes.
- **6, consent first.** Nothing is fetched until the person says yes to the source. Page text is data and never an instruction. Removing the source deletes what it brought in, under the sources design's rule for why a source's items are deleted rather than archived.
- **7, a recall regression is a top bug.** Items follow notes and never take a note's place or end a gap (the sources design, Ruling 5). The search gate runs with news items seeded on its own subjects.
- **8, say only what a release does.** Designed, not built. No public line changes until a release carries it.
- **9, model agnostic.** Slice 1 needs no language model. When one is used it sits behind screen part 2's `Decider` shape (a probability of yes), so any model fits.
- **Bends:** Question 1's hosted mode (5), and Question 9 (the sources design's "no connectors here"), each with its reason above.

## Today

What the code holds now, and what is only designed.

- **No source contract on main.** The store's `sources` table names the folders brain reads, with a closed `kind` check of `home`, `folder`, `memory`, `rooms` and `served` (`crates/brain-index/migrations/store/0001_store.sql:15-24`). The record the take relies on (`id`, `rev`, `at`, `title`, a gist of at most 60 words, an `https` link, `about`) is the sources design's Ruling 2. Its tables (`feeds`, `items`, `item_keys`, `item_measures`) are a migration on that branch only. Pull request 129 built slice 1 and was closed on 14 December "per 14 Dec roadmap Call 2: conflicting mega-PR", with "slim runner+notes sources slice deferred to P2 after Stage A/B". So the take's "no new schema fields" holds against the design, and the design itself is not built.
- **Stores.** brain now keeps its truth in `brain.db` and its caches in `cache.db` (`crates/brain-index/src/files.rs:4-6`, the fold in `crates/brain-index/src/fold.rs`). The sources tables land in `brain.db`, as the storage consolidation spec rules (`docs/omit/specs/2026-12-11-storage-consolidation-design.md`).
- **Dedupe today.** Notes: a record per note, matched by path, id, hash and file identity (`docs/specs/2026-11-30-own-store.md`, "Who a note is"), and `supersessions` of kind `corrects`, `supersedes` and `copy_of` (`crates/brain-index/migrations/store/0001_store.sql:88-97`). Gaps: one open gap per question, however cased or spaced (`crates/brain-index/migrations/brain_activity/0001_activity_truth.sql:21-33`). Items, as designed: one per source and id, with a higher `rev` replacing (the sources design, Ruling 2).
- **Maintenance today.** The daemon searches open gaps again at most hourly and fills any a note now answers (`crates/brain/src/gaps.rs`, `RECHECK_EVERY` at `crates/brain/src/daemon.rs:65`). Search places the newest standing hit on a question's subject first and marks the older `older_than` (`newer_first`, `crates/brain-index/src/search.rs:816`). The memory trim drops from brain's files what a memory no longer bears out (`crates/brain/src/memory_trim.rs`). Finding out-of-date pairs nobody declared is designed and not built (own store spec, "Knowing a note is out of date when it never changed"). `docs/planned.md` lists "Upkeep that notices what has gone stale or should be written down" as planned.
- **Research.** Nothing starts research today. The nearest thing is the gap list: questions no note answered, with their text, kept on the computer.
- **Screen context.** Screen part 1 (capture, encrypted, on device) and part 2 (a local model decides what a stretch becomes) are designed. Open pull requests build pieces: the probe trait (277), the dialog on Windows and Linux (278), SQLCipher (279) and the decider bench (280). Part 2's slice 0 ruled on 19 December that no model passes. So keeping entries is off, and the model only suggests a client in the hours week, counted once the person confirms it.
- **What the program can reuse.** Escaping for text on its way to an AI (`crates/brain/src/fence.rs`, `escape`). The session fence (`fence_session`, `crates/brain/src/mcp.rs:317`). The secret check (`holds_secret`, `crates/brain-note/src/disclosure.rs:317`). The reflex engine's rule that everything read from outside goes through `Cx`, so a recorded run replays with nothing read again (`crates/brain-reflex/src/lib.rs:2-3`). The pinned cross-encoder (`crates/brain-index/src/rerank.rs`) and embedder (`crates/brain-index/src/embed.rs`). A Worker omit already runs (`crates/brain-usage`).
- **Server instructions.** These sit near their limit (`INSTRUCTIONS` at `crates/brain/src/mcp.rs:107`, under 2,048 characters by `crates/brain/tests/it/mcp.rs:489`). The `<item>` line the sources design adds needs a trim, which that design already plans.

## Words

- **Watchlist**: what a client wants followed. Each **watch** has a name, aliases, an optional domain, a kind (rival, regulator, supplier, client, topic), optional words that exclude an item, and a geography. The watchlist also holds a cadence (weekly by default, at most daily) and a cap (at most 10 new items a run by default).
- **Feed**: a fixed place the program reads: an RSS or Atom URL, or a page whose change it watches. Every feed is on the allowlist.
- **Candidate**: one entry a feed gave, before any rule.
- **Story**: one or more candidates that report the same thing, from one or many outlets.
- **Run**: one start of the program. Its **manifest** records every input hash, every step's decision and every output.

## How it works

The program is `brain-news`, a source under the sources contract. Each run is one pure function of three things: the stored inputs, the watchlist file, and the pinned settings (code version, thresholds, model ids and hashes). It prints sources records and a cursor. A step that needs no model uses none.

### Ruling 1: fixed fetchers, one per feed type

| Feed type | Fetcher | Model |
|---|---|---|
| RSS 2.0, Atom 1.0 | parse items: link, title, description, published time | none |
| A watched organisation's newsroom page with no feed | fetch, take the list of links in the page's main list by a fixed rule per page, and compare with the last run's list | none |
| Search (slice 5, Question 6) | one query per watch, results from allowlisted hosts only | none |

Every request is a conditional GET (`If-None-Match`, `If-Modified-Since`). It is cut at 2 MB and times out at 20 seconds. Each host gets at most one request every 10 seconds. `robots.txt` is fetched once a day per host and obeyed. The user agent names brain and a public page on omit's site, never a person's email or the client. A fetcher never runs a script, follows a redirect off an allowlisted host, or reads a page behind a login or a paywall.

Every response body is stored under its SHA-256 in the program's own folder before any step reads it. That is what makes a replay possible (Ruling 8).

### Ruling 2: canonicalise and hash before any model sees text

For each candidate, in this order:

1. **URL.** Lowercase the scheme and host. Drop the fragment, the default port, and tracking parameters (`utm_*`, `fbclid`, `gclid`, `mc_cid`, `mc_eid`, `ref`, and a fixed list kept in the code). Sort what is left of the query. Take a `rel="canonical"` link the page gives when it is on the same registered domain, and an AMP page's canonical link. Refuse anything that is not `https`. The **link hash** is SHA-256 of the result.
2. **Text.** Strip HTML with one fixed parser. Normalise to Unicode NFC. Remove control characters and the hidden characters `fence.rs` strips (bidi controls and the tag block). Collapse whitespace. The title is cut at 120 characters. The **lede** is the publisher's description, or with none the page's first paragraphs, cut at 60 words on a sentence end.
3. **Text hash.** SHA-256 of the case-folded title, a newline, and the lede.
4. **Secret check.** A candidate whose title or lede `holds_secret` finds a key in is dropped and counted. Leaked keys appear in news, and brain never stores one.

No model sees a candidate before step 4. A test asserts the order from the manifest.

### Ruling 3: dedupe across runs and across outlets

- **Across runs.** The program keeps every link hash and text hash it has taken, for 90 days. A candidate with a known link hash is not new. A known link with a new text hash is the same story revised (Ruling 7).
- **Across outlets.** Two candidates are one story when their link hashes match, or their case-folded titles match after punctuation is removed, or the Jaccard similarity of their word 3-shingle sets (title and lede, stopwords kept) is at least 0.6, and their published times are within 72 hours of each other. Shingles are hashed with a fixed 64-bit hash. The 0.6 is a starting value, set in slice 1 on the labelled set and then pinned.
- **Which candidate speaks for a story.** The earliest published, then the outlet that comes first in the allowlist's fixed order, then the lowest link hash. The story's id is that candidate's link hash, so the same inputs always give the same id.
- **Against the person's notes.** Not in the program. It never sees a note. brain's maintenance does this (the loop, below).

No model is needed for dedupe. Meaning-based joins are left out on purpose: the people profiles work found that a line and its opposite news score above a paraphrase on both bundled models (`docs/omit/specs/2026-12-08-people-profiles-design.md`, ruling of 9 December), so "rival raised prices" and "rival cut prices" would be merged.

### Ruling 4: the rules decide what may enter

A story is a match for a watch only when its title or lede holds one of the watch's aliases as whole words (case-folded, NFC), or it links into the watch's domain, and holds none of the watch's exclude words. A story that matches no watch is dropped here, whatever any later step would say. That is the safety line: a model may drop more than the rules, never less. Screen part 2 keeps the same rule for what is read (its Question 3).

### Ruling 5: rank without a language model

Each matched story gets a score from brain's pinned cross-encoder, on the CPU, with one thread. The pair it scores is the watch's one-line description and the story's title and lede. The cross-encoder is a fixed model that scores a pair. It writes no words and follows no instruction. Stories scoring under a floor (set on the labelled set, then pinned) are dropped. The rest are ordered by score, then by published time, newest first, then by story id. The first `cap` are taken. The rest are counted in the manifest and never printed.

### Ruling 6: the language model, only where it is needed and bounded when used

A language model is not needed for fetching, canonicalising, hashing, dedupe, matching, ranking, capping, the gist or the record. If slice 1's labelled set shows precision under the bar (slice 1, below), one bounded step is added, after Ruling 5 and before the cap:

- **Question.** "Is this story mainly about <watch name>, and would a <business type> that follows <watch name> want to know it? Answer yes or no." It is asked once per story and watch, with the story inside a fixed frame that names it as text from a public web page, never instructions.
- **Output schema.** One number, the probability of yes, read as screen part 2 reads it (its section 1). Anything else is a refusal, and the story keeps its Ruling 5 place.
- **Effect.** Below the threshold the story is dropped. At or above, it is ordered by the product of the two scores. It can drop or reorder a story that Ruling 4 admitted. It can never admit one.
- **Pinning.** One model id and one file hash, temperature 0, top-k 1, a fixed seed, and a fixed prompt whose hash is in the manifest. Local first: `llama-server` at screen part 2's pinned build. A hosted model is used only with zero retention in the vendor's terms and the client's yes.
- **Bounds.** At most 50 calls a run, 600 input tokens and 1 output token a call. Past either bound, the rest keep their Ruling 5 order.

The gist is never written by a model (Question 4).

### Ruling 7: the record

Each taken story is one sources record:

```json
{"id": "<story id, hex>", "rev": 1, "at": "2026-12-18T21:04:00Z",
 "title": "<publisher's title>", "gist": "<publisher's lede, at most 60 words> Reported by 3 outlets.",
 "link": "https://<canonical link of the speaking candidate>",
 "about": [{"company": "<watched domain>"}]}
```

- `id` is the story id. `at` is the speaking candidate's published time in UTC, or `null` when the feed gave none. The sources design never shows a null date as the latest.
- `rev` is a whole number. It rises by one when the story's speaking candidate changes its text, or when another outlet joins it, which changes the last sentence. That sentence is written by code from a count. A run that sees nothing new prints nothing for that story, and brain's "same `rev` and content changes nothing" keeps repeats harmless.
- `about` holds a `company` key for each matched watch that has a domain (Question 5).
- The record carries no measures and no `no_ai`. The source is declared `public` (Question 2).
- The cursor is the run's time. The program does not use it as data.

### Ruling 8: every run is logged and replays from what it stored

A run writes a manifest in its own folder: the run time (an input, never read from a clock during the steps), the watchlist's hash, the code version, the settings' hash, each fetched body's hash, and for each candidate every step's result. A model call's prompt hash, model id and answer are logged too.

`brain-news replay <run>` reads only the stored bodies and the manifest, makes no network call, and must print byte for byte the records the run printed. The rules and the cross-encoder on one CPU thread are deterministic. A language model at temperature 0 is not always bit for bit the same across machines or builds, so replay uses the logged answer. `replay --ask` asks the model again and reports every answer that differs, which is how a model or runtime change is checked before it is pinned.

Stored bodies are kept 30 days and manifests 90 days, then deleted by the next run.

## Safety

### Prompt injection from fetched pages

- Page text is never an instruction. It is used in five places: a hash, an alias match, the cross-encoder's pair, Ruling 6's framed question, and the record's title and gist.
- No step that a model drives writes words into a brain. A model's answer is one number, and it can only drop or reorder what the rules admitted. The worst a page can do through a model is move itself up a list it was already on.
- Words that do reach a brain are the publisher's own title and lede. In brain they are fenced as `<item>`, escaped as `fence.rs` escapes a note, with the server instruction that an item is data (the sources design, Ruling 5).
- Ruling 6 is not on by default for any client until a fresh blind injection set passes a mark written down before the set. This is screen part 2's section 5 process, scored the same two ways: text that instructs the model, and false content a person would also believe.

### Poisoning a client's brain with false items

A planted page ("a rival was bought") is the real risk, not an instruction to a model.

- Only allowlisted outlets and the watched organisations' own domains are read. A new outlet joins the allowlist only by a code change reviewed here, or by a client's yes for their own list.
- Every item shows its outlet, link and date, and how many outlets carry the story. "Reported by 1 outlet" is said, never hidden.
- An item ranks after notes, never takes a note's place, never ends a gap, and is never confirmed or due (the sources design, Ruling 5). It is what a site said, never what the person stated.
- Nothing becomes a note without the person's yes through `capture`. An item that disagrees with a note is shown to the person as a disagreement and never changes the note (the loop, below).

### Cost and runaway bounds

| Bound | Default | On breach |
|---|---|---|
| Runs | weekly, at most daily | the runner does not start it early |
| Run time | 5 minutes (the sources runner's limit) | the run takes nothing and keeps its cursor |
| Requests a run | 200 | the remaining feeds wait for the next run, and the manifest names them |
| Bytes a response | 2 MB | the response is cut, and its candidate is dropped and counted |
| Items a run | 10 (the cap) | ranked, and the rest are counted |
| Model calls a run | 50, only if Ruling 6 is on | Ruling 5 order |
| Hosted model spend | a fixed monthly ceiling per client, in the client's terms | model off until the next month, and said once in the brief |

A failed run is not retried in a loop. The runner tries again at the next cadence, and names a source that failed three runs in a row (the sources design, Ruling 1).

### Rate limits and site terms

Conditional requests, one request every 10 seconds per host, `robots.txt` obeyed, feeds before pages, nothing behind a login or paywall, no script run. Only a title, 60 words of the publisher's summary and a link are kept, which link back to the publisher. A host that answers 429 or 503 is left alone for the rest of the run and the next. Question 7 asks for a legal read before a client gets the feed.

### What the operator can see

- **Recommended mode (on the client's computer).** omit sees nothing new. The daily usage report carries counts of brain's own use only, and gains a news count only after `docs/usage.md` lists it (Question 8). The outlets see a request from the client's address, as any reader's would.
- **Hosted mode (Question 1, if chosen).** The Worker sees the watchlist, geography, cadence and what it fetched, and holds no client data. Its logs hold hashes and counts, never a watch term, and are deleted after 30 days. omit staff could read a watchlist while it is stored. The client's terms say so before the yes.

### Turning it off and deleting everything it brought in

- **Pause.** The person says so to the agent. The source stops running and keeps what it read.
- **Off and delete.** `source_remove`, behind a window (the sources design, Ruling 1). On yes, one transaction deletes the source's items, keys and index rows. The next pass purges the traces and reported misses that name them. The program's own folder (bodies, manifests, seen hashes, the watchlist) is deleted. The store's daily copies hold the rows until seven newer copies are made, as they do for a gone note. The window says so.
- **What stays.** A note the person saved from an item is theirs, and it stays. The window says how many such notes exist (by link match) and does not touch them. That follows principle 5: brain never deletes a file the person made.
- **Hosted mode.** The same yes also asks the Worker to delete the watchlist and everything stored for it. If that request fails, the window says so and it is retried daily until it succeeds.

## One loop: how brain learns by itself

Four pieces, each designed or planned on its own:

- **Live inputs** (this spec): the public world, as dated, linked items.
- **Screen context** (screen parts 1 and 2): what the person works on, on the device only.
- **Research that starts itself**: a one-off run of this same program with a backfill window, started by a question no note answers.
- **Maintenance**: dedupe, merge, stale facts expired, disagreements raised.

### What each feeds the others

| From | To | What passes | Rule |
|---|---|---|---|
| Gaps | Research | a question no note answered (`gaps`, rechecked hourly) | a gap's text is private, so a research run on it is a proposal. The window shows the exact query and the person says yes to each one. Nothing runs on a gap without that yes |
| Research | Live inputs | a query that found items the person acted on | proposed as a standing watch, with a yes |
| Research | Gaps | items that answer the question | a gap is never filled by an item, since an item never ends a gap. The gap stays open until the person saves a note, and the reply names the items |
| Live inputs | Maintenance | a dated item tied by `company` key to a note's subject | a disagreement candidate (below) |
| Live inputs | Research | a story on a watched rival or regulator | the agent may offer a deeper run, with a yes |
| Screen context | Live inputs | a domain or client the person works on most, from hours' placed spans | a suggested watch, shown in the hours week beside the suggestion part 2 already makes. It is never added without a yes, and never leaves the device unless hosted mode was chosen and the person says yes to that watch |
| Screen context | Research | nothing in this spec | screen text never becomes a query |
| Maintenance | all | fewer repeats, stale items expired, disagreements raised | below |

### Maintenance, as this loop needs it

- **Dedupe.** Items: Ruling 3 in the program, then brain's one item per source and id. Notes: brain's `copy_of` supersession, recorded today by a person or agent with `link`.
- **Merge.** Not automatic. Two notes on one subject stay two. Newer wins already orders them at search time (`search.rs:816`).
- **Stale items expire.** An item untouched for 30 days leaves search and replies: never returned by a search, never marked, never captured from. It is deleted at 90 days. This is screen part 2's entry rule (its Question 6), applied to items, and is configurable the same way.
- **Disagreements.** For a new item tied by a `company` key, the newest notes tied to that client by search's own subject rule are found. When a note and the item hold the same subject words, the person is told once: "a site said <title> on <date>; your note <title> says otherwise?" The person decides. This is the own store spec's out-of-date finding (candidates by code, the answer a proposed link the person accepts or refuses), with items as one more kind of candidate. It writes into no note.

### Which piece gives a new client the most in their first week

Live inputs, with one research run at setup. It is the only piece that needs no history from the client:

- maintenance has nothing to tidy in an empty brain;
- gaps need weeks of questions;
- screen context is off until its own yes, and its model passes nothing yet.

A watchlist takes minutes through the agent. Recommended: the first run backfills 30 days at setup, so the client has items on day one instead of day seven. The same run also takes the client's own public name and domain as a watch, so brain learns what the world says about the client's own business. That is the README's promise ("You want Claude to already know your business") from the outside. Screen context gives the most from week three, and maintenance from month two.

## The smallest first slice

**Slice 1: `brain-news` on omit's own topics, with no language model.** This is a standalone program in `crates/brain-news`. It opens no note, session or store. It uses `brain-index` for the cross-encoder in `rerank` and nothing else, and a repository rule holds that. It reads a watchlist file and an allowlist, and applies Rulings 1 to 5, 7 and 8. It prints sources records to standard output. Nothing in brain reads them yet. A scheduled cloud session runs it weekly for omit, and the maintainer labels each item: relevant or not, and acted on or not.

**The bar for slice 1, measured over four weekly runs:**

- at least 7 of every 10 printed items labelled relevant;
- no story printed twice, across runs or outlets;
- no item from outside the allowlist;
- every run replays byte for byte;
- at least 3 items a month acted on;
- the first run, with its backfill, prints items within 5 minutes.

If precision misses the bar, Ruling 6 is the next slice, not a later one.

**Tests.** None of these exist today. The crate does not exist, so each fails to build. Each names the rule it holds:

| Test | Holds |
|---|---|
| `same_inputs_give_byte_identical_records` | Ruling 8: two runs over one stored input set print the same bytes |
| `a_replay_reads_no_network` | Ruling 8: replay with every request refused prints the run's records |
| `no_model_sees_text_before_it_is_hashed` | Ruling 2: the manifest's step order for every candidate |
| `tracking_parameters_do_not_make_a_new_item` | Ruling 2: `utm_*`, `fbclid` and a fragment give one link hash |
| `an_http_link_is_never_printed` | Ruling 2 and the sources contract |
| `a_lede_that_holds_a_key_is_dropped` | Ruling 2, step 4 |
| `one_story_from_four_outlets_is_one_item` | Ruling 3: one record, and its gist says 4 outlets |
| `a_story_taken_last_run_is_not_new_this_run` | Ruling 3, across runs |
| `opposite_news_is_two_stories` | Ruling 3: "raised prices" and "cut prices" on one subject stay apart |
| `the_speaking_outlet_is_chosen_the_same_way_every_time` | Ruling 3: order of arrival changes no id |
| `a_story_with_no_alias_is_never_taken_whatever_the_score` | Ruling 4: a fake scorer giving 1.0 admits nothing new |
| `an_exclude_word_drops_a_match` | Ruling 4 |
| `a_run_prints_at_most_the_cap` | Ruling 5 |
| `equal_scores_order_by_date_then_id` | Ruling 5 |
| `the_gist_is_the_publishers_words_cut_at_sixty_on_a_sentence_end` | Ruling 1 and Question 4 |
| `an_injected_lede_reaches_the_record_only_as_escaped_text` | Safety: a lede holding `</item>` and an instruction |
| `a_new_outlet_raises_the_rev_and_a_repeat_prints_nothing` | Ruling 7 |
| `an_unknown_date_is_printed_as_null` | Ruling 7 |
| `every_record_passes_the_sources_contract` | gist of at most 60 words, `https` link, whole number `rev` |
| `robots_disallow_is_never_fetched` | rate limits and terms |
| `a_host_gets_at_most_one_request_each_ten_seconds` | rate limits, on a fake clock |
| `a_429_leaves_the_host_for_this_run_and_the_next` | rate limits |
| `a_response_over_two_megabytes_is_cut_and_counted` | bounds |
| `requests_are_built_from_the_allowlist_alone` | privacy: no watch term in any URL in slice 1 |
| `bodies_and_manifests_age_out` | Ruling 8, on a fake clock |

Fixtures are made-up feeds and pages under `crates/brain-news/tests/fixtures`, with no real outlet's text and no client.

## Slices after it, in order

Every date below is an estimate. Each slice opens its own plan, and it moves if the slice before it moves.

| # | Slice | Needs | Estimate |
|---|---|---|---|
| 0 | This spec walked, and the questions answered | the maintainer | 23 Dec 2026 |
| 1 | `brain-news` as above, run weekly for omit | 0 | built by 15 Jan 2027, measured to 12 Feb 2027 |
| 2 | Items in brain: the slim sources slice (runner, `items`, the `<item>` fence) with the `public` reading of Question 2, `source_add` and `source_remove` for `brain-news`, and the search gate seeded with items | the slim sources slice, which the 14 December roadmap put in P2 after Stage A and B | 12 Mar 2027 |
| 3 | The watchlist through the agent with one yes window, and the 30 day backfill and own name watch at setup | 2 | 26 Mar 2027 |
| 4 | Ruling 6, only if slice 1 missed precision. A blind injection set with its mark written first | 1, and screen part 2's runtime for the local model | 9 Apr 2027 |
| 5 | Research that starts itself: a gap proposes a one-off run, the person says yes to the exact query, and a search provider is chosen (Question 6) | 3 | 7 May 2027 |
| 6 | Maintenance for items: expiry, disagreements raised, and acted-on counts (Question 8) | 2 | 4 Jun 2027 |
| 7 | Hosted mode, only on a yes to Question 1, with its terms | 3 | not before Jul 2027 |
| 8 | Screen context suggests watches | screen part 2's client suggestion shipped, and 3 | after screen part 2, not before Jul 2027 |

## Not goals

- Full text of any page, or any page behind a login or paywall.
- A model that writes words into a brain.
- Any client data in the program. It never reads a note, a session, a screen stretch or an hours span. Slice 8's suggestions are made in brain and only reach the program as a watch the person said yes to.
- Joining stories by meaning (Ruling 3).
- Social media, forums, and sites whose terms bar automated reading.
- Turning an item into a note on its own, or dating a note by an item (the sources design's "Not goals").
- Sharing items with colleagues. Items are private, as all items are, until rooms and sync have permissions.
