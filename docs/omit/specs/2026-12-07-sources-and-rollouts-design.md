# Sources and rollouts: any data a person has joins brain's context, and a feature rollout steers by it

Status: designed, not built. 7 December 2026. Written against `origin/main` at `e98b444`, brought up to `77406a5` (room posts below notes, `report_miss`). Four cold reviews, folded. Build waits for the person's walk of this spec and for brain hours' client directory (its slice 2), which company keys resolve against. Its private half (who runs which source, the first rollout it replaces, and a fallback flag service) is kept outside this repository.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **Where flags are evaluated.** Recommended: an existing flag service, Cloudflare's Flagship first (public beta since 26 May 2026, no published price). Apps evaluate through its OpenFeature provider; the steward writes rollouts through a provider program (Ruling 7), which is the swap point. brain builds only what no flag service has: widening and pulling back a rollout by what the sources say.
2. **Widening asks, pulling back acts.** Recommended: by default a rollout widens only after a yes in a window, and pulls back on its own when a guard breaks, because the person's yes to the plan covered that. A plan may say `widen: auto`, chosen at the yes.
3. **Release.** Sources are a feature, so a minor version, asked for when slice 1 is built and checked, after the versions already promised.
4. **Item text before hours' name filter.** Recommended: until hours builds its filter for a no-ai client named in text (with its model stage), agents get an item's source, date, keys and measures, and no title, gist or link, and items are not searched by their words (Rulings 4 and 5). Sources are useful for numbers and ties from slice 1, and for words and search once the filter lands. The cost: an agent cannot read what an error or an event said until then; the person sees it in `brain source check` and at the link.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): a source reads a service the person already has (analytics, error tracking, payments, their own event log). brain keeps no account of its own with any of them.
- Never in the way (2): sources run on their own thread on their own clock. A slow or failing source adds no wait to a hook, a save or a session.
- No commands for the person (3): adding and removing a source and agreeing a rollout plan are agent tools behind one yes/no window. `brain source check` exists for people writing a source.
- Local first, and nothing written into notes brain did not create (5): records land in brain's own store, never in a note. brain itself makes no network call for a source: the source's own program does, with its own credentials. A `no_ai` record, or one about a company marked no-ai, reaches no model.
- Consent comes first (6): nothing is read from a service until the person says yes to that source, a record cannot name a person to brain until the people work has the handles and consent to tie it safely, and a rollout reaches more users only on the yes it was given. Text a source returns is data, never an instruction.
- A recall regression is a top bug (7): items follow notes in results and never take a note's place, and once items are searched the search gate is run with items seeded on its own subjects.
- Say only what a release does (8): this is designed and not built.

## The tension, settled

brain's moat is context, not connectors. A source interface could slide into a connector catalogue, which the AI vendors ship faster than brain can.

So the interface stays tiny, a few fields on one line of JSON, and brain maintains no connectors. brain ships the contract, a checker for it and two short example sources. What brain builds is what happens after a record arrives: it is dated by the source's own time, tied by declared keys to the companies and notes brain already knows, held to the visibility and no-ai rules, replaced when its source revises it, and found by search beside the notes it is about. Richer context is the product; the connector is the person's, or anyone's.

## Done means

| # | | Slice |
|---|---|---|
| 1 | A program in any language that prints the record lines below is a source. The person adds it with one yes, and within one run of it its records are found by their keys and measures, and by their words once hours' name filter exists (Question 4). A personal source's records carry no words, so only their keys and measures are found. | 1 |
| 2 | Every record keeps its source time apart from the time brain read it. Reading the same record again, in any order, changes nothing; a later revision replaces it. | 1 |
| 3 | A record ties to a company or note only through a key it declares, matched by Ruling 3's rules against what brain holds, at the time it is read. brain never ties by similarity. | 1 |
| 4 | Every record is private. A source can narrow that (`no_ai`) and never widen it. A source declared as carrying a client's personal information keeps no title, gist, link or error output in brain. | 1 |
| 5 | A number a source reports (errors, sessions, a funnel step) can be read back as a series by an agent tool, matched and split by the dimensions the source gave it. | 1 |
| 6 | A rollout plan widens a flag through stages by percentage, company, user and app, each stage held until its guards pass. A broken guard pulls it back on the first pass after the source reports it. | 2 |
| 7 | Silence is never a pass: a guard whose measures have no fresh point holds the stage. | 2 |
| 8 | Every step of a rollout, and why, is itself a record, so "why is this flag at 10%?" is answered from brain. | 2 |

## Not goals

- A connector catalogue, or any connector maintained in this repository beyond the two examples.
- A webhook receiver. brain opens no port. A service that only pushes is read from wherever its pushes are already kept (an event log, a queue, a mailbox), or through a small relay the person runs.
- Full text from a service. brain keeps a title, a gist of at most 60 words and a link, as the own store spec rules for connector items; the text stays where it lives.
- Writing back to a service, except the one write a rollout makes through its provider program.
- `person` keys. They wait for the people spec's handles (`person_handles`, designed in `docs/omit/specs/2026-12-03-brain-people.md`, not built), with that spec's consent rules.
- Sharing records with colleagues. Records are private until rooms and sync have permissions.
- Moving WhatsApp, rooms, auto-memory or brain hours onto the contract. They write notes or their own tables and keep doing so; whether any moves is a later call.
- Telling which of two sources is right about one fact. Items carry gists, not facts; the cross-source time rules apply when a gist becomes a note.
- Turning an item into a note dated by the item. `capture` takes no `said` today, and letting an agent set one is a way to back-date a note; it waits for its own design.
- A flag evaluation engine of brain's own (Question 1).

## Today

- The own store spec (`docs/specs/2026-11-30-own-store.md`, "Gists of connector items") designs an `items` table of connector gists, never the text, always private, and lists connector items as "later" and connectors out to other services as not in that spec. This spec is that later work and amends that section in the same change. No store migration creates `items` (`crates/brain-index/migrations/store/` holds `0001_store.sql` to `0003_people.sql`).
- The store's `sources` table (`0001_store.sql`) names the folders brain reads: its `kind` check is closed and only `home` is written. The WhatsApp spec left it alone for that reason, and so does this one.
- Importers (`crates/brain/src/import/`) copy files into the vault through one struct, `import::Source`, with a `memory` flag rather than a trait. The daemon runs the memory import every 60 seconds (`crates/brain/src/daemon.rs`, `FOLLOW_EVERY`, `follow_memory`), inside its one synchronous loop.
- WhatsApp, on its branch, runs on its own thread for that reason, and writes day notes into the save folder.
- Rooms write each post as a private note under `rooms/` (`crates/brain/src/room.rs`).
- brain hours, on its branch, has a `brain-hours` crate and `hours.db` with a client directory (clients, domains, contacts, projects) and no-ai marks on clients, which an agent may add and tighten and only the person may loosen.
- People records hold names and consent (`crates/brain-index/migrations/store/0003_people.sql`, `crates/brain-index/src/people/consent.rs`), not emails or numbers.
- The index's rows live in `notes`, and every pass's `mend` deletes an index row with no store note behind it (`crates/brain-index/src/reindex.rs`).
- The repository's network scans cover brain meet's Swift and the people module (`crates/brain-repo-rules/tests/rules.rs`). None covers a source.
- The server instructions are 2,040 characters against a test limit of 2,048 (`crates/brain/src/mcp.rs`, `INSTRUCTIONS`; `crates/brain/tests/it/mcp.rs`).
- A note tagged no-ai still reaches models today (`docs/visibility.md`, "Nothing reads this rule yet"). Items are stricter than notes from the start.

There is no flag or rollout code in brain.

## Words

- **Source**: a program the person added that brain runs on a clock and reads records from. Stored in a new table, `feeds`, because `sources` already names folders.
- **Record**: one line a source prints. Stored as an **item**.
- **Measure**: a number a record carries for a closed window, with a name, a unit and dimensions.
- **Key**: a declared tie from a record to something brain holds: a company's domain, a note's id; or a label brain keeps as said: an app, a release.
- **Flag**: a named switch in an app with variants. **Variant**: one value a flag can serve.
- **Rollout**: a plan to move a flag from one variant to another through stages. **Stage**: who sees the new variant. **Guard**: a rule over measures that a stage must keep. **Steward**: the daemon step that reads guards and moves the rollout.
- **Provider**: the program that reads and sets a flag's rules in the flag service.

## How it works

### Ruling 1: a source is a program and a yes

A source is a command, kept as a list of arguments and run without a shell. Its own thread runs it every `every` minutes (at least 5, default 15), with:

- `BRAIN_SOURCE_CURSOR` set to the cursor the last taken run ended on, empty on the first run;
- `HOME` and a `PATH` of the system's folders, so a program can read its own secret from the Keychain or a password manager, and nothing else of brain's environment;
- its working folder an empty folder brain makes for it;
- a time limit of 5 minutes.

The program prints record lines on standard output, one JSON object each, and ends with one line `{"cursor": "<position>"}`. The cursor is a position at the source (a time, a sequence number, a page token), never data. The program holds its own credentials, read from the Keychain or a password manager, and the window says keys belong there. A command whose arguments, read alone or joined with spaces, brain's secret check (`holds_secret`, `crates/brain-note/src/disclosure.rs`) finds a key in is refused at `source_add`. That catches the common shapes of key, not every opaque string, so the window shows the exact command the person is saying yes to.

The thread hands each finished run to the daemon's loop, which takes it in one store transaction:

- A run that exits 0 and ends with a cursor line is taken: its valid records and the new cursor.
- A line with a field this brain does not know, or a key kind in `about` it does not know, means the source is newer than brain: nothing from the run is taken, the cursor stays, and the source is said once as needing a brain update. No record is lost to an upgrade.
- A line with a bad value (a gist over 60 words, a link that is not `https`, a dimension that looks like an email or phone number, a `rev` lower than the one held or of another type, the held `rev` with different content) is refused and counted; the rest is taken.
- Any other end (a crash, a time-out, no cursor line) takes nothing and keeps the cursor.

A source that has failed three runs in a row is named once in the next session's brief and in `brain status`, until it succeeds, with how it ended (exit code, time-out, no cursor line). brain never stores a source's standard error: `brain source check` shows it live to whoever runs it. A run that prints more than 10,000 records is taken and said, so a source that floods is visible.

**Adding.** The normal path is the agent tool `source_add` with a name, the command and whether it carries a client's personal information. The daemon opens a window: the name, the exact command, how often it runs, that what it reads stays private, and yes or no. The agent can ask and cannot grant. The window is macOS only at first, as `share`'s is; elsewhere `source_add` says adding a source needs it. `source_personal` declares an existing source personal at any time with no window, since it only narrows: its held titles, gists and links are cleared and its held ids hashed at once, so its next revisions match. Undeclaring takes removing the source and adding it again.

**Removing.** `source_remove` opens a window too: the source, how many items it read, and that brain will stop running it and delete what it read. On yes the source and its items, keys, measures, and index rows are deleted in one transaction, A search trace names an item as `item:<source>:<id>`; at the next pass brain purges the traces that name its items through the purge removed notes use (`brain_reflex::purge`), and the reported misses that quote them, through a purge this slice adds, since nothing removes a miss today. This is a deletion, against brain's habit of archiving, for the reason the WhatsApp spec gave for a hold: an item is brain's copy of something that still lives at its source, so deleting it loses nothing the person told brain, and keeping it after the person said stop would keep reading them. The store's daily copies hold the rows until seven more are made, as they do for a gone note's paths.

**Restored stores.** As the share choice is never restored from a copy, a source in a store restored from a copy is held: it does not run until the person says yes to it again, by the same window. A live rollout in a restored store is stopped until `rollout_resume`, with no call to its provider: the stage the store remembers may be older than the rules the service serves.

`brain source check <command>` runs a command once, as the thread would, prints what brain would take, refuse or hold back, and its standard error, and writes nothing.

`items::take`, in `brain-index`, is the one function that writes new records into items; `source_personal` and `source_remove` only clear and delete. Sources reach it through the runner, and the steward's own `rollouts` source (Ruling 9) calls it directly.

### Ruling 2: the record

```json
{"id": "issue-4812", "rev": "2026-12-07T09:14:00Z", "at": "2026-12-07T09:14:00Z",
 "title": "TypeError in checkout", "gist": "Raised 212 times in the last hour on release 1.4.2.",
 "link": "https://errors.example.com/issues/4812",
 "about": [{"app": "shop"}, {"release": "shop@1.4.2"}, {"company": "example.com"}],
 "measures": [{"name": "errors", "value": 212, "unit": "count", "window": "PT1H",
               "dims": {"app": "shop", "release": "1.4.2", "flag.checkout-v2": "on"}}],
 "no_ai": false}
```

| Field | | |
|---|---|---|
| `id` | required | the record's id at the source; with the source, its identity in brain |
| `rev` | required | an RFC 3339 time or a whole number, compared as such, of the same type for every revision of a record; a higher `rev` replaces the record |
| `at` | required, may be `null` | the source's own time for what the record says; `null` means unknown |
| `title` | optional | at most 120 characters |
| `gist` | optional | at most 60 words |
| `link` | optional | an `https` URL back to the record at its source |
| `about` | optional | keys, Ruling 3 |
| `measures` | optional | Ruling 6 |
| `no_ai` | optional | `true` keeps the record from every model |
| `gone` | optional | `true` says the source deleted it |

**Time and revisions.** `at` is the record's date in every answer; when brain read it is kept apart and never shown as its date. `at: null` is shown as an unknown date and never ordered as the latest. A record whose `rev` and content hash match the held ones changes nothing; a higher `rev` replaces the title, gist, link, keys and `at`; a lower `rev`, or the held `rev` with other content, is refused: a source that changes a record says so with a higher `rev`. So reading the same records twice, or in any order, leaves the same items with the same dates. A record is gone only when its source says `gone`, since a run from a cursor does not list what did not change: a gone item keeps its id, `at` and `rev`, and its title, gist and link are cleared in the same transaction. brain says when it last heard of each record, which is the day of its newest revision.

### Ruling 3: keys tie, never guesses

`about` holds keys, each one object with one field:

| Key | |
|---|---|
| `company` | a domain; ties to the client in hours' client directory that holds it |
| `note` | a brain note id; ties to that note |
| `app` | a label, kept as said; ties records that carry the same label |
| `release` | `<app>@<version>`, kept as said |
| `flag` | a flag key, kept as said; the steward's own records carry it |

`item_keys` keeps each key as given. Ties are worked out when the item is read, not when it arrives, so a domain added to the directory later ties every item that carries it, and a company marked no-ai later withholds every item about it from then on. A `company` key ties by the same domain match hours uses for its clients (the longest suffix the directory holds), so `shop.example.com` ties to a client holding `example.com`. `brain show` on a note lists the items tied to it, and the `measures` tool matches by keys as well as dims. brain never ties by a name looking alike or by similarity, as the own store spec rules for notes. Where hours is not set up there is no directory and no client mark, so a `company` key ties nothing and withholds nothing. Where the directory exists and cannot be read, every item with a `company` key is withheld until it can, as hours holds every block it cannot check.

The ties and the no-ai checks that need hours' directory run in the `brain` crate, which sits above both `brain-index` and `brain-hours`; `brain-index` holds the items and their keys and knows nothing of clients.

### Ruling 4: private, no-ai, people and client data

Every item is private: never in `search_company`, never in a usage count, never shared or synced. A source can narrow this with `no_ai` and cannot widen it.

**No-ai.** An item is withheld when its source said `no_ai`, or when it carries a `company` key for a client marked no-ai. Both are checked when the item is read. Its title or gist naming a no-ai client without a key is caught by hours' name, domain and contact filter, which hours builds with its model stage; until that filter exists, no title, gist or link of an item from a source is given to an agent at all, only its source, date, keys and measures (Question 4). A number with no words names no one; that is the one thing a no-ai client named only in a source's text can still give an agent, and only as a count. A withheld item is left out of every door an agent can use: agent tools, hooks, and the `brain search`, `brain show` and `brain status` commands. Its measures are left out of every series those doors give. A `record` or `ai` decline (below) is checked the same way, when the item is read. An item its source marked `no_ai` is not embedded either; one withheld later was embedded on this computer only, and is left out from the moment it is withheld. The steward, which is code and not a model, may read withheld measures; what it writes from them is withheld too (Ruling 9).

**People.** Items carry no `person` key until the people spec's handles exist, so no handle of a person is kept in `item_keys`. The reply filter that leaves out a person with a decline is not built yet: until it is, an item's title or gist that names a person with a `record` or `ai` decline, matched by the names the people store holds for them, is dropped on arrival (`record`) or withheld (`ai`), and the people work's filter takes this over when it is built.

**Client data.** A source that carries a client's personal information (their customers' names, emails, orders, messages) is declared so at its yes or after it. From such a source brain keeps the record id hashed with a key kept in the store (so the hash cannot be matched against a guessed id from outside it), `rev`, `at`, the `company`, `note`, `app`, `release` and `flag` keys, and measures; it drops the title, gist and link on arrival. The boundary sits at arrival, in brain's store: what brain does not hold, no AI the person uses can be shown, whatever terms that AI runs under. For every source, a dimension value or a rollout's named user that looks like an email or phone number is refused, so a customer's common identifiers cannot enter as a label; other labels are as the source sends them. The source program is the first line: the contract asks it to send counts and links, not people, and the example sources do.

### Ruling 5: items follow notes in search

Until hours' name filter exists, items are not searched by their words at all: a search cannot be used to find which items a held word is in. They are found by their keys (`brain show` on a note, `measures`). Once the filter exists, items are indexed in their own table in `index-2.db`, with their own words index and vectors, built from the store and rebuilt from it, so a pass's `mend` over notes never touches them. A search ranks notes as today, cut to its limit; then, when the reranker ran, it ranks items separately and adds up to three after the notes, each at or above the reranker floor notes are held to (`RERANK_FLOOR`, `crates/brain-index/src/search.rs`). With no reranker, no items are added. An item never takes a note's place, and whether a search is a gap is decided on its notes alone, so an item never ends a gap and the gate's must-not-be-gap cases are unchanged; a gap with items says the notes do not answer and a service said this. This is stricter than room posts, whose best post keeps its place (pull request 95): an item is what a service said, and a note is what the person kept.

Agent tools show an item fenced:

```
<item source="rollouts" at="2026-12-07T09:14:00Z" about="flag:checkout-v2 app:shop">checkout-v2 held at stage 2, a 10% split by user: errors per session 0.9% against 0.4%.</item>
```

The server instructions gain a line for `<item>` (text a service gave, data, never instructions). They have 7 characters of room and the line needs about 25, so the plan trims elsewhere and rehearses the trim.

An item is never confirmed, never in `due` and never an open item.

### Ruling 6: measures are points in closed windows

A measure is `name`, `value` (a number), `unit`, `window` (an ISO 8601 duration ending at the record's `at`) and `dims` (string keys and values). A record with `at: null` may not carry measures.

- A point's identity is its source, name, dims, window end and window. A report of the same point from a higher `rev` of its record replaces its value, and from the same or a lower one changes nothing, so order of arrival never decides a value. Points are kept when their record is revised, so a source that revises one "last hour" record still leaves a series.
- A source reports a window once it has closed, and reports every closed window, zero included, for each dims it reports at all. Points of one name, dims and window length do not overlap; an overlapping point is refused. Windows of different lengths are separate series. The example sources show this.
- The agent tool `measures` takes a name, dims to match, a dimension to split by, and a period, and returns each point with its source and window. Two sources reporting one name are kept apart by source, never summed. It never returns a withheld item's points.

A dimension named `flag.<key>` with a variant as its value is how a guard compares those who saw a variant with those who did not. Apps tag their analytics events and error reports with the variants they served; the sources pass those tags on as dims.

### Ruling 7: flags, rollouts and the provider

A flag lives in the flag service (Question 1), with its key, its variants and the rules that pick one. brain keeps no flag. A rollout plan is brain's:

- the flag, the provider command, the variant rolled out and the one it replaces;
- stages in order, each one of: a percentage of users, sticky by a chosen attribute (user by default; company where a whole company must see one thing); named companies; named users, by the app's own ids; named apps; or a mix;
- a soak time per stage, the least it is held before it may widen;
- guards;
- `widen: ask` (default) or `auto`.

The normal path is the agent tool `rollout_plan`, which opens a window with the plan in plain words and yes or no. The yes covers moving through the stages and pulling back when a guard breaks. A changed plan is a new yes.

The provider contract, between the steward and any flag service:

- `<provider> get <flag>` prints the flag's rules as JSON;
- `<provider> set <flag>` reads rules on standard input and exits 0 only when the service took them.

```json
{"default": "off",
 "rules": [{"match": {"app": ["shop"], "company": ["example.com"], "user": []}, "serve": "on"},
           {"match": {"app": ["shop"]}, "split": {"on": 10, "off": 90}, "by": "user"}]}
```

Rules are checked in order and the first match serves; a `split` is sticky by its `by` attribute. A rule the steward wrote carries `"rollout": "<rollout id>"`, which a provider keeps through `get` and `set`; the steward changes only its own rules, puts them first, and leaves every other rule as `get` returned it. It runs `get` again just before each `set`; a rule changed in the moment between them is the one case it can overwrite, and the service's own change log shows it. A provider is the flag service's, kept with it; this repository carries a fake provider for tests only, so brain's code makes no network call for a flag. A provider is run by the same runner as a source: its own thread, `HOME` and `PATH` only, an empty working folder, 5 minutes, and its command checked for keys at `rollout_plan`.

### Ruling 8: guards, and silence is not a pass

A guard names a measure, and optionally a second measure as its denominator, so "errors per session" is errors over sessions summed over the guard's window. It is one of:

- **compare**: the new variant against the old over the same window, by the `flag.<key>` dimension; it breaks when the new is worse by more than the plan's margin, for example errors per session more than 20% higher, or a funnel step's conversion more than 2 points lower;
- **limit**: the new variant over or under a fixed line.

Each guard has a least sample, a least count of the denominator (or of the measure, with none). Below it the guard **holds**. A guard whose measures have no point with a window ending inside the guard's window, or whose source is failing, **holds**. Because sources report zeros, a feature with no errors still has fresh points, and its sessions prove the source alive. A guard passes only on enough fresh data.

### Ruling 9: the steward

After each source run is taken, the steward checks each live rollout:

- a guard broken: it sets the stage before (from the first stage, the old variant for all) through the provider, and the rollout is **stopped**: it neither widens nor pulls back further until the person resumes it with `rollout_resume`, behind a window, or ends it;
- every guard passing and the soak time over: with `widen: ask` the daemon opens a window, "Widen checkout-v2 to 50%? Errors per session 0.4% against 0.4%, funnel 31% against 30%, from 1,240 sessions", yes or no; with `auto` it widens;
- otherwise it holds.

Each step, each stop and each hold longer than a day is written through `items::take` as a record of the built-in source `rollouts` (a `feeds` row slice 2's migration makes, with no command, which the runner never runs and `source_remove` refuses), with its numbers as measures, the flag and app as keys, the `company` keys of the items its numbers came from and of every company the plan names, and named once in the next session's brief. A record that drew on any item its source marked `no_ai` is itself `no_ai`. brain writes these records' words itself, from the plan and the numbers, and they give a stage's kind and size ("named companies, 3", "a 10% split by user"), never its members, so they name no company or user; the hold on source text before hours' filter does not apply to them. A record whose keys withhold it is left out as any item is, and the brief then says only that a guard on the flag broke; the numbers are in the window, which the person sees and no model does. "Why is checkout-v2 at 10%?" is then a search.

While the computer brain runs on is asleep, nothing widens and nothing pulls back. A breach is acted on at the first pass after it wakes. The flag service's own off switch stays the way to stop a flag at once, and the window that reports a breach says so.

`rollouts.state` is one of live, stopped, done or ended. A rollout is done when its last stage has soaked with every guard passing. `rollout_end`, behind a window, ends one at any stage and leaves the flag's rules as they stand, saying so; a person who wants it off says so to the flag service.

## Store and index

New, in `store.db`, from the next store migration in merge order (migrations only add, as the own store spec rules):

| Table | Holds |
|---|---|
| `feeds` | name, command as arguments, every, carries client personal information, added (the yes and its day), cursor, last run, how the last failed run ended, runs failed in a row, held for a brain update, held after a restore |
| `items` | feed, id at the source (hashed with the store's key for a personal source), `rev`, content hash, `at` (nullable), title, gist, link (all three null for a personal source and for a gone item), `no_ai`, gone, first read, last revised |
| `item_keys` | item, kind (`company`, `note`, `app`, `release`, `flag`), value as given |
| `item_measures` | feed, name, dims as JSON, window end, window, value, unit, item |
| `rollouts` | flag, provider command, variants, stages and guards as JSON, widen, the yes and its day, current stage, state |

The own store spec's `items` paragraph is amended to point here: `at` for its date, `rev` for its revision, `title` for its subject, no `sender`, and the content hash kept beside `rev` as the fingerprint.

New, in `index-2.db`: an items table with its words index and vectors, keyed by item, rebuilt from the store's items.

## The smallest first version, and what waits

**Slice 1, sources.** The store and index tables; the runner thread; `items::take`; items in search; `source_add` and `source_remove` with their windows; `source_personal`; `measures`; `brain source check`; the instructions trim and its rehearsal; two example sources under `examples/sources/` that read a public error tracker's and a public analytics service's APIs and print counts, zeros included, and links, no people. The contract is written up in `docs/sources.md`, the page someone writing a source reads, and `docs/visibility.md` gains an items section.

**Slice 2, rollouts.** `rollouts`, the steward, `rollout_plan`, `rollout_resume` and `rollout_end` with their windows, the `rollouts` source and its feed row in slice 2's store migration, and the fake provider.

**Waits.** `person` keys, on the people spec's handles; WhatsApp, rooms and hours onto the contract; records shared in rooms; a note dated by an item; a model reading a personal source's text under the client's own terms.

## Tests that prove it

- A source that prints three records and a cursor: all three are searchable after one run, dated by `at`, and the next run gets the cursor.
- The same run twice, and the same records in reverse order: one item each, the same dates. A record whose source time is unknown says so and is never shown as the latest.
- A higher `rev` replaces the gist; a lower one is refused; the old gist is in no answer.
- A run that crashes after two records, one that times out, one with no cursor line: nothing taken, cursor kept; three in a row are named once in the next brief.
- A line with a field brain does not know: nothing from the run is taken, the cursor stays, the source is said once as needing an update; after the update the same run is taken whole.
- A gist of 61 words, an `http` link, a dimension value that is an email address, a measure on an `at: null` record, an overlapping window: each refused and counted, the rest taken.
- A command with a key as an argument: `source_add` refuses it.
- A source run with brain's data folder in its parent's environment: the program's environment holds only `HOME`, `PATH` and the cursor, and nothing of its standard error is stored.
- A source run of 5 minutes: a save made during it is indexed within the usual time.
- A `company` key whose domain is added to the directory after the item arrived: the item ties. The client then marked no-ai: the item is in no agent tool, hook or `measures` result; the steward still reads its measures, and its record from them is withheld. A steward record drawing on an item its source marked `no_ai`, with no `company` key, is `no_ai`. A rollout record's words for a stage of named companies or users give the kind and count only.
- An item whose gist names a person with an `ai` decline is left out of replies.
- A source declared personal: its items have no title, gist or link in the store, the index or any copy made after, and its standard error is never stored. `source_personal` on a source already read clears its held titles, gists and links at once and leaves no plain record id in the store; a later revision of one of its records replaces its item rather than adding a second.
- A store restored from a copy: its sources do not run until a new yes, and its live rollouts are stopped with no provider call; `rollout_resume` runs `get` before it steps.
- Before hours' name filter exists, no title, gist or link of a source's item reaches an agent tool, hook or command, while a `rollouts` item's words do; a directory that exists and cannot be read withholds every item with a `company` key; before it, a search for a word in an item's gist returns no item; after it, an item whose gist names a no-ai client is withheld, and the rest are searched.
- An item whose gist names a person with a `record` decline arrives with no title or gist; one naming a person with an `ai` decline is withheld.
- `source_remove` after a yes: no row of the source's items, keys, measures or index rows remains.
- The search gate, with items seeded on the subjects of its own cases: the harness writes, at run time and never committed, a fixture source from the private cases and puts its feed row straight into the scratch brain's store, as a test fixture does, and the runner takes one run of it. The gate takes items once hours' filter exists, as search does, so it needs no switch for the hold: no case answered before is lost, and the report says how many items reached the top five.
- Rollouts, against the fake provider: a breached compare guard sets the stage before and stops; a stopped rollout does nothing until `rollout_resume`; a guard with a failing source holds and never widens; a feature with zero errors and fresh sessions passes; `ask` widens only on yes; `auto` widens with no window; every step is an item. A rule the steward did not write is unchanged by every step. `rollout_end` leaves the rules as they stand.
- `brain source check` writes nothing to the store.

## Code

- `crates/brain-index/migrations/store/`, the next store migration: `feeds`, `items`, `item_keys`, `item_measures`, `rollouts`; slice 2's adds the `rollouts` feed row; and an index migration for the items table.
- `crates/brain-index/src/items.rs`: `take`, the record parser, revisions, the people-decline check, the store key for hashed ids, and the measures queries. The read-time ties and the no-ai checks against hours' directory live in `crates/brain/src/items.rs`.
- `crates/brain-platform`: running a child with a set environment, an empty working folder, a time limit, and its standard error passed through for `brain source check` and otherwise dropped, with its file writes under the rule that keeps them in that crate.
- `crates/brain/src/feeds.rs`: the runner thread and its hand-over to the daemon loop in `daemon.rs`.
- `crates/brain-index`'s search: items after notes.
- `crates/brain/src/mcp.rs`: `source_add`, `source_personal`, `source_remove`, `measures`, `rollout_plan`, `rollout_resume`, `rollout_end`, the `<item>` fence and the instructions trim, with the tool-count test.
- `crates/brain/src/cli.rs`: `brain source check`.
- `crates/brain/src/rollout.rs`: the steward, slice 2.
- `crates/brain-repo-rules`: a rule that `feeds.rs`, `items.rs` and `rollout.rs` reach no network and no model, like the people module's.
- `scripts/eval-search.py`: a fixture source the gate runs to seed items on its cases' subjects, and the count of items in the top five.
- `docs/sources.md`, `docs/visibility.md`, `docs/usage.md`, `README.md` (as planned until released), `ARCHITECTURE.md`, and the own store spec's items paragraph.
