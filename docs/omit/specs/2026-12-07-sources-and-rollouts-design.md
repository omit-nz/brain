# Sources and rollouts: any data a person has joins brain's context, and a feature rollout steers by it

Status: designed, not built. 7 December 2026. Written against `origin/main` at `e98b444`. Build waits for the person's walk of this spec and for brain hours' first slice. Its private half (who runs which source, and the first rollout it replaces) is kept outside this repository.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **Where flags are evaluated.** Recommended: an existing flag service, Cloudflare's Flagship first, reached through OpenFeature so it can be swapped; brain builds only the part no flag service has, the steward that widens and pulls back a rollout by what the sources say. The cost: Flagship is in public beta with no published price. The fallback, a small Worker of our own, is in Ruling 9.
2. **Widening asks, pulling back acts.** Recommended: by default a rollout widens only after a yes in a window, and pulls back on its own when a guard breaks, because the person's yes to the plan covered that. A plan may say `widen: auto`, chosen at the yes.
3. **Release.** Sources are a feature, so a minor version, asked for when slice 1 is built and checked, after the versions already promised.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): a source reads a service the person already has (analytics, error tracking, payments, their own event log). brain keeps no account of its own with any of them.
- Never in the way (2): sources run in the daemon on their own clock. A source that is slow or failing adds no wait to a hook, a save or a session, and is said once in `brain status`, not in every answer.
- No commands for the person (3): adding a source and agreeing a rollout plan are agent tools behind one yes/no window. `brain source` and `brain rollout` exist for power users, tests and people writing their own source.
- Local first, and nothing written into notes brain did not create (5): records land in brain's own store, never in a note. brain itself opens no port and makes no network call for a source: the source's own program does, with its own credentials. A record marked `no_ai`, or about a company marked no-ai, reaches no model.
- Consent comes first (6): nothing is read from a service until the person says yes to that source, and a rollout reaches more users only on the yes it was given. Text a source returns is data, never an instruction.
- A recall regression is a top bug (7): records join search below the person's notes, and the search test set runs before the slice ships.
- Say only what a release does (8): this is designed and not built.

## The tension, settled

brain's moat is context, not connectors. Robin, 4 December: "our moat is never connectors or model quality". A source interface could slide into a connector catalogue, which the AI vendors ship faster than brain can.

So the interface stays tiny, a few fields on one line of JSON, and brain maintains no connectors. brain ships the contract, a checker for it and two short example sources. What brain builds is what happens after a record arrives: it is dated by the source's own time, tied by declared keys to the people, companies, apps and notes brain already knows, held to the same visibility rules as a note, overtaken when its source changes it, and found by search beside the notes it is about. Richer context is the product; the connector is the person's, or anyone's.

## Done means

| # | | Slice |
|---|---|---|
| 1 | A program in any language that prints the record lines below is a source. The person adds it with one yes, and its records are searchable within one run of it. | 1 |
| 2 | Every record keeps its source time apart from the time brain read it. Reading the same record again changes nothing; a changed record overtakes its old self. | 1 |
| 3 | A record is tied to a person, company, app, release or note only by a key the record declares and brain already holds. brain never ties by similarity. | 1 |
| 4 | Every record is private. A source can narrow that (`no_ai`) and never widen it. A source declared as carrying a client's personal information keeps no text in brain at all. | 1 |
| 5 | A number a source reports (an error rate, a funnel's conversion, a count) can be read back as a series by an agent tool, split by the dimensions the source gave it. | 1 |
| 6 | A rollout plan widens a flag through stages by percentage, company, user and app, each stage held until its guards pass. A broken guard pulls it back on the next pass after the source reports it. | 2 |
| 7 | Silence is never a pass: a guard whose source has not reported within its window holds the stage. | 2 |
| 8 | Every step of a rollout, and why, is itself a record, so "why is this flag at 10%?" is answered from brain. | 2 |

## Not goals

- A connector catalogue, or any connector maintained in this repository beyond the two examples.
- A webhook receiver. brain opens no port. A service that only pushes is read from wherever its pushes are already kept (an event log, a queue, a mailbox), or through a small relay the person runs.
- Full text from a service. brain keeps a title, a gist of at most 60 words and a link, as the own store spec already rules for connector items; the text stays where it lives.
- Writing back to a service, except the one write a rollout makes through its provider program.
- Sharing records with colleagues. Records are private until rooms and sync have permissions.
- Moving WhatsApp, rooms, auto-memory or brain hours onto the contract. They write notes or their own tables today and keep doing so; whether any moves is a later call, taken when one of them changes for another reason.
- Telling which of two sources is right about one fact. Items carry gists, not facts; the cross-source rules (newer wins, as of) apply when a gist becomes a note.
- A flag evaluation engine of brain's own (Question 1).

## Today

- The own store spec (`docs/specs/2026-11-30-own-store.md`, "Gists of connector items") designs an `items` table: platform, id there, link, sender, subject, date, revision, a gist of at most 60 words, when read, and current, changed or gone, never the text, always private. It is not built: no store migration creates it (`crates/brain-index/migrations/store/` holds `0001_store.sql` to `0003_people.sql`).
- The store's `sources` table (`0001_store.sql`) names the folders brain reads: its `kind` check is closed (`home`, `folder`, `memory`, `rooms`, `served`) and only `home` is written. The WhatsApp spec left it alone for that reason, and so does this one.
- Importers (`crates/brain/src/import/`) copy files into the vault: learning-loop vaults and auto-memory, through one struct, `import::Source`, with a `memory` flag rather than a trait. `follow.rs` runs the memory import every 60 seconds from the daemon.
- WhatsApp, on its branch, is its own crate with a thread the daemon starts and a `tend` step on each poll. It writes day notes into the save folder.
- Rooms write each post as a private note under `rooms/` (`crates/brain/src/room.rs`).
- brain hours, on its branch, has a `brain-hours` crate and `hours.db` with a client directory (clients, domains, contacts, projects). Its plan names an import of JSON spans from other programs, keyed `import:<source>:<id>`.
- Repository rules (`crates/brain-repo-rules`) bar network clients outside named files, and the hours branch adds a rule barring model endpoints in sources.
- People's consent records (`crates/brain-index/src/people/consent.rs`) already carry a `Source` of who stated a fact.

There is no flag or rollout code in brain.

## Words

- **Source**: a program the person added that brain runs on a clock and reads records from. Stored in a new table, `feeds`, because `sources` already names folders.
- **Record**: one line a source prints: an event, an item or a set of measures. Stored as an item.
- **Measure**: a number a record carries, with a name, a unit, a window and dimensions.
- **Key**: a declared tie from a record to something brain holds: a person's email or number, a company's domain, an app's name, a release, a note's id.
- **Flag**: a named switch in an app with variants. **Variant**: one value a flag can serve; the first is the default.
- **Rollout**: a plan to move a flag from one variant to another through stages. **Stage**: who sees the new variant: a percentage, a list of companies or users, an app. **Guard**: a rule over measures that a stage must keep. **Steward**: the daemon step that reads guards and moves the rollout.
- **Provider**: the program that reads and sets a flag in the flag service.

## How it works

### Ruling 1: a source is a program and a yes

A source is a command. The daemon runs it every `every` minutes (at least 5, default 15), with:

- `BRAIN_SOURCE_CURSOR` set to the cursor the last good run ended on, empty on the first run;
- no other part of brain's environment, and its working folder set to an empty folder brain makes for it;
- a time limit of 5 minutes.

The program prints record lines on standard output, one JSON object each, and ends with one line `{"cursor": "<anything>"}`. It holds its own credentials; brain stores none and passes none. Standard error is kept, the last 20 lines, for `brain source check` and `brain status`.

A run that exits 0 and ends with a cursor line is taken whole: its records and the new cursor are written in one store transaction. Any other end (a crash, a time-out, no cursor line) takes nothing, keeps the old cursor and records the error; `brain status` says a source has failed three runs in a row, once, until it succeeds. A line that is not a valid record is refused and counted; it does not fail the run. A run that prints more than 10,000 records is taken whole and said, so a source that floods is visible.

**Adding.** The normal path is the agent tool `source_add` with a name, the command and, if it is so, that it carries a client's personal information. The daemon opens a window: the name, the exact command, how often it runs, that what it reads stays private, and yes or no. The agent can ask and cannot grant. `source_remove` stops it and marks its items gone, which takes them out of every answer at once; their rows are cleared on the store's next tidy, as gone notes' paths are.

`brain source check <command>` runs a command once, as the daemon would, and prints what brain would keep and what it would refuse, writing nothing. It is the tool for someone writing a source.

This is the only new way in. An in-process source brain already has (WhatsApp, the hours bridge) may hand records to the same store function, `items::take`, rather than through a program; nothing else writes `items`.

### Ruling 2: the record

```json
{"id": "issue-4812", "rev": "2026-12-07T09:14:00Z", "at": "2026-12-07T09:14:00Z",
 "title": "TypeError in checkout", "gist": "Raised 212 times in the last hour by 31 users on release 1.4.2.",
 "link": "https://errors.example.com/issues/4812",
 "about": [{"app": "shop"}, {"release": "shop@1.4.2"}, {"company": "example.com"}],
 "measures": [{"name": "errors", "value": 212, "unit": "count", "window": "PT1H",
               "dims": {"app": "shop", "release": "1.4.2", "flag.checkout-v2": "on"}}],
 "no_ai": false}
```

| Field | | |
|---|---|---|
| `id` | required | the record's id at the source; with the source's name, its identity in brain |
| `rev` | required | the source's revision or modified time; a new `rev` is a change |
| `at` | required, may be `null` | the source's own time for what the record says; `null` means unknown |
| `title` | optional | at most 120 characters |
| `gist` | optional | at most 60 words |
| `link` | optional | an `https` URL back to the record at its source |
| `about` | optional | keys, below |
| `measures` | optional | numbers, below |
| `no_ai` | optional | `true` keeps the record from every model |
| `gone` | optional | `true` says the source deleted it |

Unknown fields refuse the line, so a source cannot think it set something brain ignored. Lines carry a version only when one is needed: a later field brain does not yet know refuses the line, and the checker says which.

**Time.** `at` is the record's date in every answer; when brain read it is kept apart and never shown as its date. A record with `at: null` says its date is unknown and never overtakes a dated one. Reading a record again with the same `rev` changes nothing, whatever order or how often (the temporal set's T2 and T4). A new `rev` writes a new gist that overtakes the old, as the own store spec rules for items. A record is gone only when its source says `gone`: a run that does not mention it proves nothing.

### Ruling 3: keys tie, never guesses

`about` holds keys, each one object with one field:

| Key | Ties to |
|---|---|
| `person` | an email or phone number brain's people records hold |
| `company` | a domain brain's client directory holds |
| `app` | an app name; any name, kept as said |
| `release` | `<app>@<version>` |
| `note` | a brain note id |

A key brain holds ties the record to that person, company or note: a search that finds the note or names the company finds the record beside it, and `brain show` on a note lists the records about it. A key brain does not hold is kept as said and ties nothing, and ties as soon as brain comes to hold it. brain never ties by a name looking alike or by similarity, as the own store spec rules for notes. A `company` key for a company marked no-ai, by the person or by the client directory, makes the record `no_ai`.

### Ruling 4: private, and the client data boundary

Every record is private: never in `search_company`, never in a usage count, never shared or synced. A source can narrow this with `no_ai` and cannot widen it.

A `no_ai` record reaches no model: it is left out of every agent tool, hook and search result, and its measures are left out of every series an agent reads. Code that is not a model, the steward, may read its measures.

**Client data.** A source that carries a client's personal information (their customers' names, emails, orders, messages) is declared so at its yes. Such a source keeps no text in brain: on arrival brain drops `title` and `gist`, and keeps the id, times, link, keys and measures. The boundary sits at arrival, in brain's store: what brain does not hold, no AI the person uses can be shown, whatever plan that AI runs on. A `person` key from such a source is dropped too, unless brain's people records already hold that person as the person's own contact. The source program is the first line: the contract asks it to send counts and links, not people, and the example sources do.

### Ruling 5: records join search below notes

An item's title and gist are embedded and searched with the notes, and an item is ranked below any note that answers as well, as a later room post ranks below notes (pull request 95). Agent tools show an item fenced, so its text is data:

```
<item source="errors" at="2026-12-07T09:14:00Z" link="https://errors.example.com/issues/4812" about="app:shop release:shop@1.4.2">TypeError in checkout. Raised 212 times...</item>
```

An item is never confirmed, never in `due` and never an open item: it is what a service said, not what the person told brain. When a person wants to keep what an item says, `capture` makes a note of it with the item's `at` as its `said`, and the note then carries the person's word.

### Ruling 6: measures are series

A measure is `name`, `value`, `unit`, `window` (an ISO 8601 duration; the window ends at the record's `at`) and `dims`, string keys and values. Measures are kept in `item_measures`, one row each, and not embedded.

The agent tool `measures` takes a name, optional dims to match, and a period, and returns the series with each point's source and `at`. It never returns a `no_ai` record's points. Two sources reporting one name are kept apart by source, never summed.

A dimension named `flag.<key>` with a variant as its value is how a rollout's guard compares those who see a variant with those who do not (Ruling 8). Apps tag their analytics events and error reports with the variants they served; the sources pass those tags on as dims.

### Ruling 7: flags and rollouts

A flag lives in the flag service (Question 1), with its key, its variants and the rules that pick one. brain keeps no flag. A rollout plan is brain's:

- the flag, the provider program, and the variant being rolled out;
- stages in order, each one of: a percentage of users (sticky by a chosen attribute, user by default, company where a whole company must see one thing), named companies, named users, named apps, or a mix;
- a soak time per stage, the least it is held before it may widen;
- guards;
- `widen: ask` (default) or `auto`.

The normal path is the agent tool `rollout_plan`, which opens a window with the plan in plain words and yes or no. The yes covers moving through the stages as the plan says and pulling back when a guard breaks. A changed plan is a new yes.

A provider is a program, as a source is: `<provider> get <flag>` prints the flag's current rules as JSON; `<provider> set <flag>` reads the rules to set on standard input and exits 0 only when the service took them. The steward hands the provider the rules a stage means; the provider maps them to its service. brain makes no network call for it, so the repository's network rules stay as they are.

### Ruling 8: guards, and silence is not a pass

A guard is one of:

- **compare**: a measure with `flag.<key>` dims, the new variant against the old over the same windows; it breaks when the new is worse by more than the plan's margin, for example errors per request more than 20% higher, or a funnel's conversion more than 2 points lower;
- **limit**: a measure for the new variant over or under a fixed line, for example under 5 errors an hour.

Each guard has a least sample (points and, where the measure is a count, a least count): below it the guard **holds**. A guard whose source has not reported a point inside the guard's window, or whose source is failing, **holds**. A guard passes only on enough fresh data.

### Ruling 9: the steward

After each source run, the steward checks each live rollout:

- any guard broken: it pulls the flag back one stage through the provider (to the old variant for all, from the first stage), and stops widening until the person looks; it posts what broke and the numbers, and says so in the next session;
- every guard passing and the soak time over: with `widen: ask` the daemon opens a window, "Widen checkout-v2 to 50%? Errors per request 0.4% against 0.4%, funnel 31% against 30%, from 1,240 sessions", yes or no; with `auto` it widens;
- otherwise it holds.

Every step, and every hold longer than a day, is written as a record of the built-in source `rollouts`, through `items::take`, with its numbers as measures and the flag and app as keys. "Why is checkout-v2 at 10%?" is then a search.

While the computer brain runs on is asleep, nothing widens and nothing pulls back. A breach is acted on at the first pass after it wakes. The flag service's own off switch stays the way to stop a flag at once, and the window that reports a breach says so.

**The fallback, if Question 1 goes the other way.** A Worker serving `GET /v1/flags/<app>` with the app's flags as JSON, behind an ETag, stored in KV and set by an admin key; clients evaluate locally with one published function: first matching rule, sticky hash of the chosen attribute and the flag key into 0 to 99. The steward's provider for it is then a few lines. It is a day or two of work, kept only if Flagship's price or beta status rules it out.

## Store

New, in `store.db`, added by one migration (migrations only add, as the own store spec rules):

| Table | Holds |
|---|---|
| `feeds` | name, command, every, carries client personal information, added (the yes, with its day), cursor, last run, last error and its standard error tail, runs failed in a row, stopped |
| `items` | as the own store spec designs it, plus: feed, `at` (nullable), `rev`, title, gist (both null for a personal source), `no_ai`, gone |
| `item_keys` | item, key kind, key value, what it ties to when brain holds it |
| `item_measures` | item, name, value, unit, window, dims as JSON |
| `rollouts` | flag, provider, variant, stages and guards as JSON, widen, the yes and its day, current stage, state (live, held, pulled back, done) |

Item text is embedded into the index as notes are, under an `item:` name so it never meets a note's path. A store copied by the daily copy carries items as it carries everything; a gone item's title and gist are cleared at the next tidy.

## The smallest first version, and what waits

**Slice 1, sources.** `feeds`, `items`, `item_keys`, `item_measures`; the daemon runs sources; `items::take`; search joins items; `source_add` and its window, `source_remove`, `measures`; `brain source check`; two example sources under `examples/sources/` that read a public error tracker's and a public analytics service's APIs and print counts and links, no people. The record contract is written up in `docs/sources.md`, the page someone writing a source reads.

**Slice 2, rollouts.** `rollouts`, the steward, `rollout_plan` and its windows, the `rollouts` source, and one provider program.

**Waits.** WhatsApp, rooms and hours onto the contract; records shared in rooms; a model reading a personal source's text under the client's own terms; an evaluation engine of brain's own.

## Tests that prove it

- A source that prints three records and a cursor: all three are searchable after one run, dated by `at`, and the next run gets the cursor.
- The same run twice, and the same records in reverse order: one item each, the same dates (T2, T4).
- A record with a new `rev`: the new gist overtakes the old; the old is not in answers.
- A run that crashes after two records, one that times out, one with no cursor line: nothing taken, old cursor kept; three in a row are said once in `brain status`.
- A line with an unknown field, a gist of 61 words, a `link` that is not `https`: each refused and counted, the rest taken.
- `at: null`: the answer says the date is unknown, and it never overtakes a dated item (T7).
- A `person` key brain holds: the item is found by a search for that person; one it does not hold ties nothing until the person is added, then ties.
- A `company` key for a no-ai company: the item is in no agent tool, hook or `measures` result; the steward still reads its measures.
- A source declared personal: its items have no title or gist in the store, the index or any copy made after; an unknown `person` key is dropped.
- The search test set: no case answered before is lost with 1,000 items in the store.
- A source whose program tries to read brain's data folder finds its environment empty and its working folder empty. Its own reads are its own; the yes window names the exact command.
- Rollouts, against a fake provider: a breached compare guard pulls back one stage on the next pass; a guard with a silent source holds and never widens; `ask` opens a window and widens only on yes; `auto` widens with no window; every step is an item.
- `brain source check` writes nothing to the store.

## Code

- `crates/brain-index/migrations/store/0004_items.sql`, and the store's item queries in `crates/brain-index`.
- `crates/brain/src/items.rs`: `take`, the record parser, and the keys.
- `crates/brain/src/feeds.rs`: running a source, beside `import/follow.rs`'s slot in `daemon.rs`.
- `crates/brain/src/mcp.rs`: `source_add`, `source_remove`, `measures`, `rollout_plan`, and the `<item>` fence.
- `crates/brain-index`'s search: items as a lane ranked below notes.
- `crates/brain/src/rollout.rs`: the steward, slice 2.
