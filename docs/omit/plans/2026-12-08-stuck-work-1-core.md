# Stuck work, slice 1a (the core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps brain's own open items (needs and sessions) and any generic item put into its store, works out from events alone when one has stopped, and says so in `due` and the session-start brief. It never polls.

**Architecture:** The rules, limits, ties, evaluation and the stall line live in the library (`brain::stuck`), reachable from `brief.rs`, the binary and `tests/it`. A binary adapter (`crates/brain/src/stuck_io.rs`) turns room posts, need files and reader stamps into plain values and writes posts. The store is eight tables in `activity.db`, written only through `Activity` methods in `brain-index`. One function, `stuck_io::saw`, takes changed vault paths; the daemon's watcher and a hidden command both call it. Generic items reach the store through one writer, `stuck::item::put_item`, which slice 2 connects to the sources plan's `items::take`.

**Tech Stack:** Rust (the workspace's toolchain), SQLite through `db::open` and `db::open_current`, `jiff` times, `serde_json`. No new dependency.

**Spec:** `docs/omit/specs/2026-12-08-stuck-work-design.md`

## Why this plan is 1a

Cold plan review 1 (`.omit/reviews/cold-plan-1.md`) was folded as a decision list; cold plan review 2 (`.omit/reviews/cold-plan-2.md`) found the majors stacked again, in three clusters. The shape is changed rather than patched:

- **A second record reader** (review 2 I15, I11). The sources plan makes `items::take` in `brain-index` the one reader of a source's record lines, with Ruling 2's `rev` rules, and spec Call 11 releases stuck work after sources slice 1. So stuck work reads no record line. It has one store writer for a generic item, `put_item`, fed in this slice by a hidden test seam and in slice 2 by `items::take`'s accepted records (spec:236, slice 2 "the pushed source shape, `item` and `names`").
- **Pieces joined through sessions** (review 2 I3 to I5, at its recommendation). A post records ownership and never joins pieces. Pieces form only by `replaces` and need ties.
- **The live-session line** (review 2 I12). It must write a once-only mark from a hook whose `decide` "writes nothing but the trace" (`brain-reflex/src/fire.rs:54-55`), and which sessions count as the person's is open. It moves to plan 1b with the proof.

Plan 1b, written once 1a lands, carries the replay harness and its CI step, the properties, the table and cargo mutants, the 8 December real set, the live-session line and the chat rehearsal (spec Done means 1 to 4 and 6). The chief of staff ruled review 1's two scope calls (8 Dec 13:57): I10 is D10 and I17 is Task 1.

## Decisions

One row, one rule, one test; a task that builds a row names it.

**Layout**

- D1. The library module `crates/brain/src/stuck/` (`pub mod stuck` in `lib.rs`) holds `rules`, `limits`, `ties`, `item`, `eval`, `tick` and `line`. The binary's `stuck_io.rs` reads posts, need files and reader stamps, normalises names with `asks::name`, writes posts with `room::write`, and calls the library with plain values. The compiler holds the split: the library cannot name a binary module. T2.
- D2. `room::names` moves to the library as `brain::words::names`, unchanged; its callers (`room_watch.rs:46, 47, 52`) and its test (`room.rs:801`, `names_matches_whole_words_only`) move with it. T2.
- D3. Every clock is passed in. No file under `crates/brain/src/stuck/`, nor `crates/brain/src/stuck_io.rs` once T6 makes it (the scan lists it when present), says `Timestamp::now` or a network or model word. test: `stuck_reaches_no_network_model_or_clock` in `crates/brain-repo-rules/tests/rules.rs`, a sibling of `people_reach_no_model_or_network` running `reaches_out` and refusing `Timestamp::now`, with planted cases. T2.

**The table**

- D4. A rule row is data: `Rule { reason, when: fn(&Item, &Facts) -> Option<Start>, limit: Limit, moved_by: &'static [Move], raised_to: To, words: &'static str, action: &'static str }`. `when` returns `None` when the condition does not hold, `Start::At(t)` for a row with its own start (a due time, a close, a tie), or `Start::Moves` to start from its moves (D5). `Limit` is `Learned(floor)`, `At` or `Fixed(d)`. `evaluate` loops over the table it is given; nothing outside the table matches on `Reason`. test: `every_reason_is_a_row_and_evaluate_names_none` (a scan of `crates/brain/src/**` outside `crates/brain/src/stuck/rules.rs` and `#[cfg(test)]` modules for `Reason::`). T2.
- D5. Each item keeps a time per move kind (`Move`: `Read`, `Progress`, `Close`, `Next`, `Owner`, `By`, `NeedNaming`, `Answer`, `Line`), and `first_seen`. A `Start::Moves` row starts at the latest of `first_seen` and the times of the kinds in its own `moved_by`, the owner's last read counted as a `Read`. So `moved_by` is read by `evaluate`, and a move listed for one row never restarts another. test: `a_by_change_does_not_restart_set_to_move`, test: `an_owner_change_restarts_owner_stopped`. T2.
- D6. The rows, in the spec's order (spec:72-81):

  | reason | condition, and start | limit | moved_by | raised_to | words | action |
  | --- | --- | --- | --- | --- | --- | --- |
  | OwnerStopped | owner is a session; moves | Learned(2 h) | Read, Owner, Progress, Close | Owner | `its owner {owner} stopped reading` | `restart {owner} or hand it on` |
  | WaitsOnPerson | `next: person`, not `asked`, no `ask_went`, not a need; moves | Learned(1 h) | NeedNaming, Progress, Close | Person | `waits on {me}, and nobody asked` | `say what happens next` |
  | AskWent | `ask_went` is set; that time | Fixed(0) | Close, NeedNaming | Person | `its ask closed while it stayed open` | `ask again or close it` |
  | SetToMove | `next: anyone`; moves | Learned(6 h) | Progress, Next, Close | Owner | `set to move and has not` | `look at why it has not moved` |
  | PastDate | `by` is set; `by` | At | Close, By | Next | `its date {by} has passed` | `close it or set a new date` |
  | Replaced | `replaced` is set; the tie's `at` | Learned(24 h) | Close | Owner | `replaced by {replacer}, still open` | `close it` |
  | AskedLongAgo | an open need on or past its review day that ties no open item but itself (else AskWent raises it at expiry); `review_start` | At | Answer, Close, By | Person | `asked {said}, unanswered` | `answer it or let it go` |
  | SourceSilent | a `source:<name>` item (slice 2); moves | Fixed(3 h) | Line | Person | `{source} has sent nothing` | `check the source` |

  test: `each_row_raises_at_its_start_plus_limit` (table-driven over `RULES`), test: `the_table_holds_the_spec_numbers` (the one test that states the spec's floors, 2, 1, 6 and 24 h, the 3 h fixed limit and the 7 day ceiling, so a changed number fails it). T2.
- D7. Where a raise goes, for every target: an owner that is a session gets a post (D21); an owner that is `person`, a party or none, `next: person` and `next: party(p)` go to the person in chat, the party named; `next: owner` and `next: anyone` go as `Owner` does. test: `each_target_reaches_its_raise` (table-driven over the owner and next shapes). T8.

**Items and facts**

- D8. A **need** item is `need:<file stem>`, with its need values in the `needs` table (D15): `status`, `closed_by`, `closed_at`, `said`, `review_start`, `text`. Its item is open while `status: open`, and closed by any close, expiry included; a rule row only ever matches an open item. AskedLongAgo starts at `review_start`, the start of the `review` day: the row reads a need at its end day (spec line 80). So the tick raises it during that day, while the need is open, and the needs pass's expiry the next day is an ordinary `Close` that clears it, as Settled 3 says (spec:263, "It then closes as the needs spec says"). A reopen or re-assert moves `review_start` and records `By`, which AskedLongAgo's `moved_by` lists. `next: person`. A need names the items whose names its `text` (title and body) holds, and ties itself. test: `a_need_is_raised_on_its_review_day_and_cleared_by_its_expiry`, test: `a_reopened_need_clears_its_stall_and_raises_again_on_its_new_day`, test: `an_answered_need_closes_its_item`, test: `a_need_naming_an_open_item_is_raised_once`. T6, T8.
- D9. A need's `by` (`2026-12-10 18:00`, no zone) and `review` (`2026-12-11`) are civil times in the system time zone (`TimeZone::system()`, as `reindex.rs:150` reads today). `review_start` is the start of the `review` day; the needs spec expires a need the day after ("expires when `review < today`"), so a need is open for all of its review day. A `by` that does not parse is dropped and the need kept. The library takes a `&TimeZone`; the adapter passes the system one. test: `a_needs_spec_by_and_review_parse_in_the_zone` (the needs spec's example, under `Pacific/Auckland` and `UTC`), test: `a_need_with_a_bad_by_is_kept_without_one`. T6.
- D10. A **session** item is `session:<asks::name>`: open while it owns an open item, no owner, `next: owner`, no `by`, so no row matches a session item itself (slice 5 gives it dates). An owner is a session when it is written `session:<name>`; a put item's owner without that prefix is a party (D7). A post's author is a session unless it is the person (`config.me`) or `brain`; sessions are tied only by what they post; a session's name in someone else's text ties nothing. A live owner keeps an item; a post naming the item makes its author the owner only when there is no owner or the owner is a session that has read nothing for `live` (a party or `person` owner is never taken by a post), which the adapter passes as `asks::LIVE` (`asks.rs:96`, binary only, so the library takes it as an argument). This reads the current owner's stamp at the post, which the ruling needs. A put item's stated owner replaces the held one; a put item with no owner keeps it. test: `a_session_item_alone_raises_nothing`, test: `a_live_owner_keeps_an_item_named_by_another_session`, test: `a_stopped_owners_item_goes_to_the_next_poster`, test: `a_session_named_in_text_owns_nothing`, test: `a_put_with_no_owner_keeps_the_session_owner`, test: `an_unprefixed_owner_is_a_party`. T5, T6.
- D11. Posts by brain move nothing. `Message` gains `stuck_of` (beside `slip_of`, `room.rs:309-323`, read at `room.rs:371-373`) and `Message::by_brain(&self) -> bool` (`slip_of` or `stuck_of` set). It replaces the `slip_of.is_some()` and `slip_of.is_none()` tests at `room.rs:606`, `room_watch.rs:31`, `room_watch.rs:50` and `slips.rs:138`; `slips.rs:85` also skips `by_brain` posts as asks; `copy_of` handling and the key match at `slips.rs:285` are unchanged; `stuck_io` skips them. test: `brains_own_stuck_post_moves_nothing`, test: `a_stuck_post_is_left_out_of_all_posts`, test: `a_stuck_post_is_no_ask_and_no_answer_to_slips`, test: `a_watch_delivers_a_stuck_post_to_the_session_it_names`. T6.
- D12. **Generic items** reach the store only through `stuck::item::put_item`. The hidden `brain stuck put` reads one item per line on stdin in the spec's `item` shape plus `key`, `source`, `names` and `no_ai`; it checks shape only, refuses a key under brain's own prefixes (`need:`, `session:`, `source:`), and has no `rev` rule (that is `items::take`'s, slice 2). A put moves its item only when `open`, `next`, `owner`, `by` or `progress` changed, each as its own `Move`. A put item is not a source item: SourceSilent's condition is a `source:<name>` key, which only slice 2 makes. `why` is kept to its first line, control characters removed, at most 120 characters. test: `each_moving_field_alone_moves_its_rows`, test: `a_put_changing_only_why_does_not_move`, test: `a_put_changing_only_names_or_replaces_does_not_move`, test: `a_non_moving_event_leaves_stuck_at`, test: `a_put_item_never_raises_source_silent`, test: `a_why_is_one_line_and_capped`, test: `a_put_under_brains_prefixes_is_refused`. Names are cut at 80 characters. T6.
- D13. `Facts` for an item: `owner_read` (given at tick), `asked` (a need tied to it, itself included, has `status: open`), `ask_went` (no tied need is open and another tied need closed or expired: the latest `closed_at`), `replaced` (the earliest `at` of a `replaces` tie from an open item, with that item's key), `need` (the need values). All but `owner_read` come from the store. test: `facts_read_asked_ask_went_and_replaced_from_ties`. T5.

**The store**

- D14. Migration `NNNN_stuck` (NNNN is the next free number on the executing branch, 0006 at `079ad77`). T3.
- D15. Tables:
  - `work`: `key` primary, `source`, `open`, `owner`, `next`, `by`, `progress`, `why`, `no_ai`, `first_seen`, `last_event`, `last_event_at`, `anchor`, `stuck_at`;
  - `moves`: `key`, `kind`, `at`, primary key `(key, kind)`;
  - `names`: `name`, `key`;
  - `ties`: `key`, `other`, `kind` (`replaces` or `need`), `name` (the name a need tie was made by, else empty), `at`, primary key `(key, other, kind)`;
  - `needs`: `key` primary, `status`, `closed_by`, `closed_at`, `said`, `review_start`, `text`;
  - `waits`: `rule`, `source`, `item`, `event`, `waited`, `at`, unique `(rule, item, event)`;
  - `stuck`: `id`, `at`, `anchor`, `reason`, `holds` (JSON `[[reason, key], ...]`), `raised_to`, `action`, `limit`, `waited`, `posting`, `posted`, `recheck_at`, `rechecks`, `cleared`, `cleared_by`;
  - `cases`: the spec's columns.

  Indexes: `work(stuck_at) WHERE open = 1 AND stuck_at IS NOT NULL`, `names(name)`, `ties(other)`, and a partial unique index on `stuck(anchor) WHERE cleared IS NULL`. One open stall per anchor is the stricter form of spec:139 and Call 2. T3.
- D16. A piece is the items joined by `replaces` and need ties; its anchor is the key with the oldest `first_seen`, ties broken by key, and it does not change when a younger key joins. A tie is removed when the need or the `replaces` that made it goes, or when a later item claims the name it was made by (spec:95: `ties` keeps the `name`), and the piece's anchors are worked out again. Ties do not depend on order: when a put adds or drops names or changes `open`, and when a need closes or reopens, every open need whose stored `text` holds one of the names involved is tied again, so a need written before the item it names ties when the item comes, and a name that becomes unique ties again. When two pieces join, the younger rows take the older anchor and an open younger stall's `holds` join the older one's (the younger row cleared `joined <anchor>`). When a piece splits, the open stall keeps the holds whose keys stay with its anchor; holds on keys that leave are dropped from it and raise anew in their own piece on the next tick; when the top hold leaves, the stall takes its highest remaining hold, and clears when none remains. test: `anchor_stays_when_a_newer_key_joins`, test: `two_items_one_session_names_are_two_stalls`, test: `a_need_dropping_a_name_splits_the_piece`, test: `a_name_claimed_later_unties_the_earlier_need`, test: `a_split_moves_its_holds_to_the_new_piece_once`, test: `a_split_taking_the_top_hold_keeps_the_next_highest`, test: `a_need_written_before_its_item_ties_when_the_item_comes`, test: `a_name_that_becomes_unique_ties_again` (one of two claimants closes). T5 (anchors), T6 (ties and the anchor half of a split, with `a_need_dropping_a_name_splits_the_piece`), T8 (stalls).
- D17. Every event runs in one immediate store transaction (`Activity::transaction`, `TransactionBehavior::Immediate`, so a read never upgrades into a busy write) and calls `stuck::piece::recompute` for each piece it touches: the piece of the item it names and the pieces of the items tied to it. `recompute` works out anchors, re-evaluates every open stall's holds (D19) and sets `stuck_at` (D18). It is the one place stalls clear, join and split. T6 builds it for `stuck_at`, anchors and splits; T8 adds the stall half. Every intake function takes the rule table it uses (`rules: &[Rule]`), so plan 1b can mutate `moved_by` through the intake. T6, T8.
- D18. `stuck_at` is the earliest start-plus-limit over the rows whose condition holds and whose `(reason, key)` is not in the piece's open stall's `holds`; NULL when none. One hold needs a look after its raise: a session's return is a stamp, not an event brain sees, so a hold whose row's `moved_by` lists `Read` also gets a recheck time, kept in `stuck` as `recheck_at` and `rechecks` (D15): its limit after the raise, doubling each time up to `CEILING`; the tick then reads the stamp and drops the hold when the owner read since. A post by the owner records a `Read` move on the items it owns at once (D20). test: `a_raised_item_does_not_hold_the_wait_at_zero`, test: `a_returning_owner_clears_owner_stopped_at_the_next_recheck`, test: `rechecks_double_up_to_the_ceiling`, test: `a_post_by_the_owner_clears_owner_stopped`. T8.
- D19. A piece raises its highest reason, and its stall's `holds` lists every `(reason, key)`. A new hold on a piece with an open stall joins it, and takes `reason` when higher; a joined stall posts nothing new (D29). When `recompute` runs, a hold is dropped when its row's condition no longer holds or a move in its row's `moved_by` came after the raise; the stall clears when its top hold drops (spec:150), recorded with the event, and a hold still true raises anew on the next tick. test: `two_reasons_on_one_piece_are_one_stall`, test: `a_higher_reason_arriving_takes_the_open_stall`, test: `clearing_the_top_reason_raises_the_next_anew` (three items, two ties deep), test: `a_put_dropping_replaces_clears_replaced`, test: `closing_the_replacer_clears_replaced`. T8.
- D20. A moving event records, for each row whose condition held on that item and whose `moved_by` lists the event's kind, the wait from that row's start, once per `(rule, item, event)`. An event's id is the post id, the need file's stem with its `status`, `review` and `closed_at`, or the put line's hash. A session's read records a `Read` move on the items it owns when the tick reads its stamp (spec:111 reads stamps only when due) and when the owner posts, and no wait from a stamp, so OwnerStopped learns from its other moves. test: `a_moving_event_records_one_wait_per_held_row`, test: `the_same_event_twice_records_one_wait`, test: `a_reopen_is_a_new_event` (T6); `the_same_event_twice_records_one_wait` and `waits_are_kept_per_source` are store tests (T3). T3, T6.
- D21. A raise to a session owner is posted, crash-safe as `slips::post` is (`slips.rs:270-326`): keep the room before the write, look for the `stuck_of` before writing again, clear the room when the write fails. The room is the owner's newest reading's room (`room.rs:140`) while it is live, else `config.rooms.slips`, else none and the raise is chat only. test: `a_crash_between_posting_and_posted_posts_once`, test: `a_raise_posts_to_the_live_owners_home_room`, test: `a_raise_for_a_stopped_owner_posts_to_the_slips_room`, test: `with_no_slips_room_a_raise_is_chat_only`. T8.
- D22. The brief and `due` read stalls through `Activity::open_current` over `db::open_current` (`db.rs:85`), which never migrates; an `Updating` store shows no stalls. A store this build migrates is refused as `Newer` by the 0.8.0 list. test: `activity_from_a_newer_brain_is_refused_as_newer`, test: `the_brief_on_an_unmigrated_store_shows_nothing_and_migrates_nothing`. T3, T9.

**Entry points**

- D23. `stuck_io::saw(dirs, vault, config, rels: &[String], now)` takes vault-relative paths, sorted: a file whose name passes `room::is_post_name`, the predicate `post_names` uses, extracted from `room.rs:263-290` as `pub(crate)` (no hidden or control-character name), and that reads through `room::read_post` (made `pub(crate)`, `room.rs:344`) that has an id, is not `by_brain` and has no `copy_of` (a copy repeats its original, `room.rs:149-157`) is a post, handled in posted order; a missing post changes nothing; a `needs/<stem>.md` is a need, and a missing one closes its item `removed` and drops its ties. The daemon calls it with the watcher's paths, and once at start over every `needs/` file and every post from the newest post it has taken (`Activity::posts_taken_at`, a one-row `posts_taken` table `saw` moves forward once its posts are taken; amended 8 Dec, T10 review I1: `last_event_at` moved with any put, so a post written while the daemon was down and followed by a put was never taken), so what was written while it was down is taken; hidden `brain stuck saw <rel>...` calls it the same way. A file that cannot be read is named in the daemon log and skipped; the rest of the run goes on. A watcher rescan, or an error with no paths (`daemon.rs:1057-1062`), runs the start scan again. The start scan reads `Activity::posts_taken_at`; a need file whose values match its `needs` row is unchanged and records nothing. test: `a_need_file_removed_closes_its_item`, test: `a_room_post_deleted_changes_nothing`, test: `a_need_removed_and_made_again_reopens_with_its_first_seen`, test: `a_post_saying_done_closes_nothing`, test: `a_copy_of_a_post_records_no_second_wait`, test: `the_daemon_takes_needs_written_while_it_was_down`, test: `a_room_post_written_before_a_put_while_down_reaches_stuck`, test: `one_unreadable_need_stops_nothing`, test: `an_unchanged_need_file_records_nothing`, test: `a_hidden_room_file_is_no_post`. T6, T10.
- D24. Hidden commands on the global `--now` (`cli.rs:54-55`): `brain stuck put`, `brain stuck saw <rel>...`, `brain stuck tick`. T6, T8.

**Limits and chat**

- D25. `waits(rule, source, n)` returns the newest `n`, newest first. `limit(floor, waits)` is the nearest-rank 90th percentile of the newest `SEEN` (50), held between the floor and `CEILING` (7 days); under `LEARN_FROM` (20) waits it is the floor. `usual(waits)` is `None` under `LEARN_FROM`, else the same percentile unclamped. T4.
- D26. The stall line: `Stuck: {keys}. {words}, still for {waited}; usually moves within {usual}. {who} to act: {action}.`, then ` Also: {words of the other holds}.` when the stall holds more than one reason, then ` Why: {why}.` when an item of the piece has one. `{keys}` shows each key with its first name in brackets when it has names. With no usual wait the clause reads `no usual wait known yet`. A `no_ai` item's key reads `a private item from {source}`, and its names and `why` are left out. The line is rendered from one `Hold` view per `(reason, key)`: `Hold { reason, row: WorkRow, need: Option<NeedRow>, replacer: Option<WorkRow> }`, so `{said}` and `{replacer}` are filled, and a `no_ai` replacer is named privately too. `{waited}` is worked out from the `now` the caller passes, so `due` shows the wait as it is. The brief passes the line through `fence::escape` inside its `<brain-notes>` fence. `due --json` gains a `stuck` array only when a stall is open (so the JSON is unchanged when none is), each entry `{keys, reason, since, raised_to, action}` with the same rendered keys, never a `no_ai` item's key, names or `why`. `brain due`'s text gets the same Stuck part as the MCP reply. `due` shows the person's own stalls first, then by age: the worst in full, then the rest one line each (`{keys}: {words}.`) while they fit, then `and {n} more stuck.` The stuck part comes first, capped at `DUE_BYTES / 8 - MORE_BYTES` (`mcp.rs:146, 157`), and `due_reply` becomes `due_reply_in(budget, ...)` with `due_reply` its wrapper at `DUE_BYTES`, so its unit tests (`mcp.rs:1542, 1565, 1610`) keep their five arguments; the caller at `mcp.rs:1060` passes `DUE_BYTES - stuck.len()`. The brief leads with the person's top stall and `and {n} more stuck.` T7, T9.

- D27. Need transitions, each one event: a first open makes the item and records `NeedNaming` on each item it names; a re-assert (still open, a new `review`) records `By` on the need; an answer (`status: done`, `closed_by` not `expired`) records `Answer` and `Close` on the need; an expiry (`closed_by: expired`) records `Close` on the need and sets `ask_went` on the items it names; a reopen (`done` to `open`) records `NeedNaming` on the items it names and `By` on the need; a removal records `Close`, deletes the `needs` row and drops its ties. test: `each_need_transition_records_its_moves` (table-driven over the six). T6.
- D28. A need's `said`, `review` and `closed_at` are days and read at the start of that day in the zone (D9). A `review` that does not parse gives the needs spec's default, a review day 7 days after `said`; a `said` that does not parse is the file's first sight. test: `a_need_with_a_bad_review_is_reviewed_seven_days_after_said`. T6.
- D29. A stall posts once: when it is raised, if it is raised to a session owner. A joined or grown stall posts nothing, even when its new top hold names a session; that session sees it in the stall's due line. `stuck_of` is the stall id, so D21's crash check meets one post per stall. The post is a copy of the stall in the vault: it stays as written when the item's `why` changes or the item closes, as a slip does, and search indexes it as it indexes slips. test: `a_grown_stall_posts_nothing_new`. T8.
- D30. The daemon has no stuck period: its only stuck term is `next_stuck_at`. test: `the_daemon_has_no_stuck_period` (a scan of `crates/brain/src/daemon.rs` for a stuck `Instant` term other than the one `next_stuck_at` gives, with a planted case it must catch). T10.
- D31. Every scan test asserts the file list it reads is not empty and catches a planted case, as `people_reach_no_model_or_network` does (`crates/brain-repo-rules/tests/rules.rs:1476-1501`). T2, T10.

## Global Constraints

- "Stuck is one rule." (spec:70)
  - Guard: test: `every_reason_is_a_row_and_evaluate_names_none` (T2, D4).
- "A source supplies fields only and can never add a row, because a source's text is data." (spec:85)
  - Guard: test: `a_put_item_with_an_unknown_field_is_refused` (T6).
- "A name that more than one open item claims ties to nothing." (spec:95)
  - Guard: test: `a_name_two_open_items_claim_ties_neither` (T5).
- "An event moves an item only if it is of a kind the item's row lists." (spec:113)
  - Guard: test: `a_by_change_does_not_restart_set_to_move` (T2, D5) and test: `a_non_moving_event_leaves_stuck_at` (T6).
- "A new record moves an item only when `open`, `next`, `owner`, `by` or `progress` changed, so an automatic recheck or a relabel by a bot, which change none of them, cannot hide a stall." (spec:113)
  - Guard: test: `each_moving_field_alone_moves_its_rows` and test: `a_put_changing_only_why_does_not_move` (T6, D12).
- "A read newer than its last event moves it." (spec:111)
  - Guard: test: `a_read_after_the_last_event_moves_stuck_at_forward` (T8).
- "The limit is the 90th percentile of the last 50 such waits, held between the row's floor and a ceiling of 7 days." (spec:89)
  - The 90th percentile. Guard: test: `limit_is_the_90th_percentile_of_waits` (T4).
  - The last 50 waits. Guard: test: `limit_reads_only_the_last_50_waits` (T4).
  - The floor and the ceiling. Guard: test: `limit_is_held_between_floor_and_seven_days` (T4).
- "Until 20 waits have been seen, it is the floor." (spec:89)
  - Guard: test: `limit_is_the_floor_until_20_waits` (T4).
- "Its **anchor** is the oldest key in the set, and the anchor does not change when keys join." (spec:100)
  - Guard: test: `anchor_stays_when_a_newer_key_joins` (T5) and test: `two_pieces_joining_keep_one_open_stall` (T8).
- "A piece of work raises its highest reason, in the table's order, and lists the others in the same entry." (spec:139)
  - Guard: test: `two_reasons_on_one_piece_are_one_stall` (T8) and test: `a_line_lists_the_other_reasons` (T7).
- "A tick posts a row with `posted` empty only if the room holds no post with that `stuck_of`, so a crash never posts twice." (spec:144)
  - Guard: test: `a_crash_between_posting_and_posted_posts_once` (T8).
- "A stall **clears** on a moving event for its row, recorded with the event that did it." (spec:150)
  - Guard: test: `a_moving_event_clears_the_open_stall_and_records_the_wait` (T8).
- "Only an event of the right kind moves an item." (spec:34)
  - Guard: test: `a_post_saying_done_closes_nothing` (T6).
- An item marked `no_ai` is named only as a private item from its source (spec line 148; its sentence carries inner quotes, which the plan's quote check cannot read).
  - Guard: test: `a_no_ai_item_is_named_only_as_private` and test: `a_no_ai_raise_shows_no_why` (T7).
- "`why` is shown, as data." (spec:148)
  - Guard: test: `a_raise_shows_why` (T7).
- "**Quiet when nothing is stuck.** Every `due` reply and brief is byte for byte what it is today." (spec:47)
  - `due`. Guard: test: `due_with_nothing_stuck_is_unchanged` (T9), and the existing `due.rs` and `mcp.rs` tests pass unedited.
  - The brief. Guard: test: `the_brief_with_nothing_stuck_is_unchanged` (T9).
- "**One clock.** Stuck work adds one term to the daemon's sleep, the earliest `stuck_at`, and no period of its own." (spec:48)
  - The one term. Guard: test: `the_daemon_wakes_at_the_earliest_stuck_at` (T10) and test: `earliest_stuck_at_skips_closed_and_unset` (T3).
  - No period of its own. Guard: test: `the_daemon_has_no_stuck_period` (T10, D30).
- "`next_stuck_at` is a pure function." (spec:48)
  - Guard: test: `next_stuck_at_waits_until_the_earliest_and_never_below_zero` (T10).
- "brain keeps one clock, and it fires only to notice an event that did not come." (spec:31)
  - Guard: test: `stuck_reaches_no_network_model_or_clock` (T2, D3).
- No em or en dashes, no emojis, no Claude attribution, in code, docs or commits.
  - Guard: the repo rule's dash scan over sources and docs, and the commit-msg hook. This plan adds no script; plan 1b's scripts widen the scan by pattern.

### Codebase care

- Layering: `ARCHITECTURE.md` "Layers". Store methods in `crates/brain-index/src/activity/stuck.rs`, a child module of `activity.rs` so it reaches `conn`; rules and decisions in the `brain` library; files, rooms and stamps in the `brain` binary (D1).
- Patterns to follow:
  - The thread and the hidden commands follow `raise_slips` (`crates/brain/src/daemon.rs:918-935`) and `SlipsAction::Tick` (`crates/brain/src/cli.rs:481`).
  - The crash-safe post follows `slips::post` (`crates/brain/src/slips.rs:270-326`); `stuck_io` calls `room::write` with `&[(room::STUCK_OF, &id)]`, and `slips::post` is not changed.
  - A transaction follows `unchecked_transaction` (`crates/brain-index/src/activity.rs:443`), as `Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)` does at `crates/brain-index/src/activity.rs:266` (D17).
  - The brief's read follows `cx.read` in `say` (`crates/brain/src/brief.rs:43-66`), so it is recorded and replayed.
  - Migrations follow `crates/brain-index/migrations/activity/0005_slips.sql`, listed in `MIGRATIONS` (`crates/brain-index/src/activity.rs:17-23`). Activity tests live in `crates/brain-index/tests/it/activity.rs`.
- Invariants:
  - One open stall per anchor (D15, D19). Prevents a piece raised twice. Binds: T3, T8.
  - The rule table is data, and `moved_by` is read by `evaluate` (D4, D5). Prevents a reason or a move becoming a code path. Binds: T2, T6, T8, T7.
  - Every event recomputes the pieces it touches, in one transaction (D17). Prevents a row that never fires. Binds: T6, T8.
  - Times come from the passed clock (D3). Binds: T2 to T10.
  - brain's own posts move nothing (D11). Prevents a raise clearing itself. Binds: T6, T8.
  - Readers never migrate (D22). Binds: T3, T9.
- Registry classes: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": D22, with its two tests. "A derived copy names every later change of its source": `work`, `needs` and `ties` rows derive from need files and posts. Edited: a need file's new frontmatter is a new event, and a post edited is read again and records no second wait (D20). Removed: D23. Moved or returned: the debouncer keeps no rename pairing (`daemon.rs:854-869`, `NoCache`), so a move is a remove and a create; the item keeps its key by stem and its `first_seen`, and records no second wait (D20, D23). The stuck post is a copy in the vault: D29 says it stays as written, as a slip does. The person edits no other copy: the store is not in the vault.
- Docs that move with the code: `ARCHITECTURE.md` (the stuck thread, the library and adapter split, the tables), `docs/usage.md` (what `activity.db` holds, that it stays on the machine, and the D22 refusal), `docs/rooms.md` (brain's stuck posts beside its slips). T11, after merging `origin/main`, whose newer commits touch those docs.

## Review Focus

1. A session name that is also an ordinary word ("cfo", "gym") in a post. Expected: names in text tie only items whose `names` list them; a session item has none, so the word ties nothing (D10). Pinned in T5: test: `a_common_word_ties_no_session`.
2. A need file edited by hand to a malformed `by`. Expected: kept with no `by`, no panic (D9). Pinned in T6: test: `a_need_with_a_bad_by_is_kept_without_one`.
3. The clock going backwards (a restored store, a changed zone). Expected: no row that starts from its moves raises before its start; an `At` row raises at its due time and no earlier. Pinned in T8: test: `a_tick_before_its_start_raises_nothing`.
4. Thousands of open items. Expected: a tick reads only due rows and their pieces. Pinned in T3: test: `due_work_reads_only_rows_past_stuck_at` (10,000 rows, 3 due, `EXPLAIN QUERY PLAN` uses the index).
5. The `due` byte budget with all three parts full. Expected: no underflow, the stuck part within its cap, the due rows keep their share. Pinned in T9: test: `a_full_stuck_open_and_lost_due_keeps_due_rows`.

## Second executor

none

## Not Built

- In plan 1b, not here: the replay harness and its CI step, the properties, the table mutation test and cargo mutants, the 8 December real set, the live-session line with its once-only mark, the chat rehearsal and the README's planned line (see "Why this plan is 1a").
- Record lines (`rev`, cursors, `gone`, heartbeats) and source items: slice 2 (spec:236), through the sources plan's `items::take`. `SourceSilent` is a row with its unit test and no event until then.
- Asks found in sessions: slice 3. The feedback loop, its cases from sessions and the missed-stall cap on limits (spec:91): slice 4; the `cases` table is made here for the real set. Goal dates, acting on a stall, the phone: slices 5 to 7.
- The second half of Done means 4 (a real week within 10%): a real week of non-brain items needs slice 2's pushed source (spec:236); plan 1b says where it lands.
- The needs-in-brain build: this slice reads need files in that spec's shape and writes none.
- A need whose whole review day passed while the daemon was down, and which the needs pass then expired, is not raised: the start scan sees it already closed. This lands in 1b: Settled 3 is Robin's own walk and is not waived (chief of staff, 8 Dec 14:56), so plan 1b carries the start-scan rule that raises it.
- Known gap: a post synced late from another machine, named before the newest post already taken, is never taken by the start scan (the watcher still takes it if it lands while the daemon runs). Chief of staff, 8 Dec 18:58: recorded here, not fixed in 1a.

## Live check

none (the chat rehearsal is in plan 1b with the live-session line)

## Handoffs

- The chief of staff: the needs spec now says an expired need is raised as stuck (Task 1, on `worktree-needs-in-brain-spec`), for whoever plans needs in brain.
- The chief of staff: the sources slice 1 plan's `items::take` is where slice 2 feeds `put_item`; its owner should know a second consumer is coming.
- The chief of staff: the omit-side plan mapping code-host webhooks onto `item` is needed before slice 2.

## Library contract

none

---

### Task 1: The needs spec says an expired need is raised as stuck

**Files:**
- Modify: `/Users/robin/dev/brain/.claude/worktrees/needs-in-brain-spec/docs/omit/specs/2026-12-06-needs-in-brain-design.md` on branch `worktree-needs-in-brain-spec`

- [ ] **Step 1:** Check no session works in that worktree (`git -C <worktree> status`, and the lane rooms). If one does, send it the change instead and ledger the handoff.
- [ ] **Step 2:** In "The daemon pass" and "The tool", say every close, by the pass or by `need` with `done`, writes `status: done`, `closed_by: <closer>` (`expired`, `check: file` or `answer`) and `closed_at: <day>`, and that an expired need is raised once as stuck by stuck work (its Settled 3): stuck work's tick raises it on its review day while it is still open, and the pass's expiry close the next day clears that stall, so the pass needs no order with the tick. In "Done means" 5, add that each need still open on its review day is raised as stuck before the pass expires it. In "The tool", add that a need stuck work has raised is listed only under Stuck, never also under "Needs you" (spec line 142).
- [ ] **Step 3: Commit there.** `git -C <worktree> commit -am "spec: needs, an expired need is raised as stuck"`

### Task 2: The library module, the rule table and `words`

**Files:**
- Create: `crates/brain/src/stuck/mod.rs`, `crates/brain/src/stuck/rules.rs`, `crates/brain/src/words.rs`
- Modify: `crates/brain/src/lib.rs`, `crates/brain/src/room.rs` (drop `names` and its test), `crates/brain/src/room_watch.rs:46-52`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Produces:
  - `pub struct Item { key, source, open: bool, owner: Option<String>, next: Next, by: Option<Timestamp>, progress: Option<Timestamp>, replaces: Vec<String>, names: Vec<String>, why: Option<String>, no_ai: bool, first_seen: Timestamp, moves: BTreeMap<Move, Timestamp> }`
  - `pub enum Next { Owner, Person, Anyone, Party(String) }`; `pub enum Reason` (eight, table order, `Ord`); `pub enum Move`; `pub enum Start { At(Timestamp), Moves }`; `pub enum Limit`; `pub enum To`; `pub struct Rule` (D4)
  - `pub struct Need { status: String, closed_by: Option<String>, closed_at: Option<Timestamp>, said: Option<Timestamp>, review_start: Timestamp }`
  - `pub struct Facts { owner_read: Option<Timestamp>, asked: bool, ask_went: Option<Timestamp>, replaced: Option<(Timestamp, String)>, need: Option<Need> }` (D13)
  - `pub static RULES: [Rule; 8]`
  - `pub fn evaluate(rules: &[Rule], item: &Item, facts: &Facts, limit: impl Fn(Reason) -> SignedDuration) -> Vec<(Reason, Timestamp)>`
  - `brain::words::names(text: &str, name: &str) -> bool`

- [ ] **Step 1: Write the failing tests:** `each_row_raises_at_its_start_plus_limit`, `the_table_holds_the_spec_numbers`, `a_by_change_does_not_restart_set_to_move`, `an_owner_change_restarts_owner_stopped`, `every_reason_is_a_row_and_evaluate_names_none`, `stuck_reaches_no_network_model_or_clock`, and `names_matches_whole_words_only` moved into `words.rs`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::rules words` and `cargo nextest run -p brain-repo-rules stuck_reaches`. Expected: compile errors or failures.
- [ ] **Step 3: Implement** the types, the table (D6) and `evaluate` (D5); move `names`.
- [ ] **Step 4: Run and see them pass**, with `cargo nextest run -p brain room_watch room` unchanged.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): the rule table as data, in the library"`

### Task 3: The store

**Files:**
- Create: `crates/brain-index/migrations/activity/NNNN_stuck.sql`, `crates/brain-index/src/activity/stuck.rs`
- Modify: `crates/brain-index/src/activity.rs` (`MIGRATIONS`, `mod stuck;`, `Activity::open_current`)
- Test: `crates/brain-index/tests/it/activity.rs`

**Interfaces:**
- Produces, on `Activity` (D15), with plain columns since `brain-index` cannot name `brain`:
  - `WorkRow` (the `work` columns plus `moves: Vec<(String, Timestamp)>` and `names: Vec<String>`), `NeedRow` (the `needs` columns), `Tie { key, other, kind, at }`, `NewStuck { at, anchor, reason, holds, raised_to, action, limit, waited }`, `Stuck` (every `stuck` column), `NewCase`.
  - `transaction<T>(&self, f: impl FnOnce(&Activity) -> Result<T>) -> Result<T>`
  - `put_work(&WorkRow)`, `work(key) -> Option<WorkRow>`, `piece(anchor) -> Vec<WorkRow>`, `due_work(now) -> Vec<WorkRow>`, `earliest_stuck_at() -> Option<Timestamp>`, `open_names() -> Vec<(String, String)>` (name, key, over open items)
  - `put_need(&NeedRow)`, `need(key) -> Option<NeedRow>`, `drop_need(key)`, `needs_naming(name) -> Vec<NeedRow>` (open needs whose `text` contains the name, by SQL `instr`; the caller keeps those `words::names` confirms, so the word-edge rule lives once), `newest_event_at() -> Option<Timestamp>`, `close_work(key, at, by)`
  - `tie(&Tie)` (`Tie` also carries the `name` it was made by), `untie(key, kind)`, `untie_name(name)`, `ties_of(key) -> Vec<Tie>` (both directions)
  - `add_wait(rule, source, item, event, waited, at) -> bool` (false when held), `waits(rule, source, n) -> Vec<SignedDuration>` (newest first)
  - `raise(&NewStuck) -> Option<i64>` (`None` when the anchor has an open stall), `set_holds(id, reason, holds)`, `open_stuck() -> Vec<Stuck>`, `clear_stuck(id, at, by)`, `rekey_stuck(from, to, at)`, `mark_stuck_posting(id, room: Option<&str>)`, `mark_stuck_posted(id, at)`, `add_case(&NewCase)`
  - `Activity::open_current(path) -> Result<Activity>` (D22)

- [ ] **Step 1: Write the failing tests:** `a_second_raise_of_one_anchor_is_none`, `a_cleared_stall_can_be_raised_again`, `due_work_reads_only_rows_past_stuck_at`, `earliest_stuck_at_skips_closed_and_unset`, `ties_of_reads_both_directions`, `untie_removes_only_its_kind`, `open_names_lists_only_open_items`, `waits_come_newest_first`, `the_same_event_twice_records_one_wait`, `a_failed_transaction_writes_nothing`, `a_case_is_kept_as_given`, `waits_are_kept_per_source`, `activity_from_a_newer_brain_is_refused_as_newer`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain-index activity`.
- [ ] **Step 3: Implement** the migration and the methods.
- [ ] **Step 4: Run and see them pass**, the existing activity tests unchanged.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): the stuck tables in activity.db"`

### Task 4: Learned limits

**Files:**
- Create: `crates/brain/src/stuck/limits.rs`

**Interfaces:**
- Produces: `CEILING` (7 days), `SEEN` (50), `LEARN_FROM` (20), `PERCENTILE` (0.9); `pub fn limit(floor: SignedDuration, newest_first: &[SignedDuration]) -> SignedDuration`; `pub fn usual(newest_first: &[SignedDuration]) -> Option<SignedDuration>` (D25).

- [ ] **Step 1: Write the failing tests:** `limit_is_the_floor_until_20_waits` (19 waits of 10 h, floor 2 h: 2 h), `limit_is_the_90th_percentile_of_waits` (20 waits of 1 to 20 h: 18 h), `limit_reads_only_the_last_50_waits` (the 10 oldest of 60 are 100 h, ignored), `limit_is_held_between_floor_and_seven_days`, `usual_is_none_under_20_waits`, `usual_is_the_unclamped_percentile` (20 waits of 1 to 20 h, floor 24 h: usual 18 h, limit 24 h).
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::limits`
- [ ] **Step 3: Implement, run, commit.** `git commit -m "feat(stuck): limits learned from the last 50 waits"`

### Task 5: Ties, anchors and facts

**Files:**
- Create: `crates/brain/src/stuck/ties.rs`, `crates/brain/src/stuck/eval.rs`

**Interfaces:**
- Consumes: T2, T3
- Produces:
  - `pub fn named_in(text: &str, open_names: &[(String, String)]) -> Vec<String>`: keys whose names appear at word edges (`words::names`); a name two keys claim gives nothing.
  - `pub fn anchor(keys: &[(String, Timestamp)]) -> String` (D16)
  - `pub fn owner_after(current: Option<&str>, current_read: Option<Timestamp>, poster: &str, now: Timestamp, live: SignedDuration) -> Option<String>` (D10)
  - `pub fn facts(act: &Activity, item: &Item, owner_read: Option<Timestamp>) -> Result<Facts>` (D13)
  - `pub fn item_of(row: &WorkRow, replaces: Vec<String>) -> Item` (`replaces` read from `ties_of`) and `pub fn row_of(item: &Item, anchor: &str, stuck_at: Option<Timestamp>) -> WorkRow`

- [ ] **Step 1: Write the failing tests:** `a_name_two_open_items_claim_ties_neither`, `a_common_word_ties_no_session`, `a_name_inside_a_longer_word_does_not_match` (`#110` in `#1100`), `anchor_stays_when_a_newer_key_joins`, `an_anchor_tie_is_broken_by_key`, `a_live_owner_keeps_an_item_named_by_another_session`, `a_stopped_owners_item_goes_to_the_next_poster`, `a_session_named_in_text_owns_nothing`, `facts_read_asked_ask_went_and_replaced_from_ties`, `item_of_and_row_of_round_trip`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck::ties stuck::eval`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): ties only by stated names, facts from the store"`

### Task 6: Events in

**Files:**
- Create: `crates/brain/src/stuck/item.rs`, `crates/brain/src/stuck/piece.rs`, `crates/brain/src/stuck_io.rs`, `crates/brain/tests/it/stuck.rs`
- Modify: `crates/brain/src/main.rs` (`mod stuck_io;`), `crates/brain/src/cli.rs` (hidden `Command::Stuck` with `put` and `saw`), `crates/brain/src/room.rs` (`STUCK_OF`, `Message::stuck_of`, `Message::by_brain`, `room.rs:606`, `read_post` made `pub(crate)` at `room.rs:344`), `crates/brain/src/room_watch.rs:31, 50`, `crates/brain/src/slips.rs:85, 138`, `crates/brain/tests/it/main.rs`
- Test: `crates/brain/tests/it/stuck.rs`, `crates/brain/tests/it/slips.rs`, `crates/brain/tests/it/room.rs`, `crates/brain/tests/it/room_watch.rs`

**Interfaces:**
- Consumes: T2 to T5
- Produces, in `stuck::item`, each one transaction that records waits (D20) and calls `stuck::piece::recompute(act, rules, anchor, event, now)` for the touched pieces (D17); each takes `rules: &[Rule]`:
  - `pub fn put_item(act: &Activity, rules: &[Rule], item: &Item, event: &str, now: Timestamp) -> Result<bool>` (true when it moved), and `pub fn parse_item(line: &str) -> Result<Item>` (unknown fields refused)
  - `pub fn on_post(act: &Activity, rules: &[Rule], author: &str, text: &str, event: &str, now: Timestamp, read: &dyn Fn(&str) -> Option<Timestamp>, live: SignedDuration) -> Result<()>`
  - `pub fn on_need(act: &Activity, rules: &[Rule], key: &str, need: Option<NeedFile>, event: &str, now: Timestamp, tz: &TimeZone) -> Result<()>`; `NeedFile { status, closed_by, closed_at, by, review, said, text }` as read from the file, `None` for a removed file
  - `stuck_io::saw` (D23), behind `brain stuck saw`; `brain stuck put` reads lines into `parse_item` and `put_item` (D24)

- [ ] **Step 1: Write the failing tests.** First, before `slips.rs` is touched: test: `a_slip_post_is_this_whole_file` (one whole slip file, asserted byte for byte). Then: `an_answered_need_closes_its_item`, `a_needs_spec_by_and_review_parse_in_the_zone`, `a_need_with_a_bad_by_is_kept_without_one`, `a_session_item_alone_raises_nothing`, `a_put_with_no_owner_keeps_the_session_owner`, `brains_own_stuck_post_moves_nothing`, `a_stuck_post_is_no_ask_and_no_answer_to_slips`, `a_watch_delivers_a_stuck_post_to_the_session_it_names`, `a_put_item_with_an_unknown_field_is_refused`, `each_moving_field_alone_moves_its_rows`, `a_put_changing_only_why_does_not_move`, `a_put_changing_only_names_or_replaces_does_not_move`, `a_non_moving_event_leaves_stuck_at`, `a_post_saying_done_closes_nothing`, `a_moving_event_records_one_wait_per_held_row`, `a_need_file_removed_closes_its_item`, `a_room_post_deleted_changes_nothing`, `a_need_removed_and_made_again_reopens_with_its_first_seen`, `an_unprefixed_owner_is_a_party`, `a_put_item_never_raises_source_silent`, `a_why_is_one_line_and_capped`, `a_reopen_is_a_new_event`, `each_need_transition_records_its_moves`, `a_need_with_a_bad_review_is_reviewed_seven_days_after_said`, `a_copy_of_a_post_records_no_second_wait`, `a_name_claimed_later_unties_the_earlier_need`, `a_stuck_post_is_left_out_of_all_posts`, `a_need_written_before_its_item_ties_when_the_item_comes`, `a_name_that_becomes_unique_ties_again`, `a_need_dropping_a_name_splits_the_piece`, `a_put_under_brains_prefixes_is_refused`, `one_unreadable_need_stops_nothing`, `an_unchanged_need_file_records_nothing`, `a_hidden_room_file_is_no_post`. The `tests/it` ones drive `brain stuck put` and `brain stuck saw` with `--now`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck room slips room_watch`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass**, every existing `room`, `slips` and `room_watch` test unedited.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): need files, room posts and put items move items"`

### Task 7: The stall line

**Files:**
- Create: `crates/brain/src/stuck/line.rs`

**Interfaces:**
- Consumes: `Stuck`, `WorkRow` (T3); `usual` (T4); `RULES` words and actions (T2)
- Produces: `pub struct Hold { reason: Reason, row: WorkRow, need: Option<NeedRow>, replacer: Option<WorkRow> }`, `pub fn holds_of(act: &Activity, s: &Stuck) -> Result<Vec<Hold>>`, `pub fn stall_line(s: &Stuck, holds: &[Hold], usual: Option<SignedDuration>, me: &str, now: Timestamp) -> String` and `pub fn stuck_part(stalls: &[(Stuck, Vec<Hold>, Option<SignedDuration>)], me: &str, cap: usize, now: Timestamp) -> String` (D26).

- [ ] **Step 1: Write the failing tests:** `a_stall_line_says_keys_words_waited_usual_who_and_action`, `a_raise_with_no_usual_says_none_known_yet`, `a_raise_shows_why`, `a_no_ai_item_is_named_only_as_private`, `a_no_ai_raise_shows_no_why`, `a_no_ai_item_shows_no_names`, `a_replaced_line_names_the_replacer`, `an_asked_long_ago_line_says_when`, `a_line_lists_the_other_reasons`, `a_no_ai_replacer_is_named_privately`, `waited_is_worked_out_from_now`, `stuck_part_lists_the_persons_own_first_then_by_age`, `stuck_part_stays_within_its_cap_and_counts_the_rest`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck::line`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the stall line"`

### Task 8: The tick, raising and the post

**Files:**
- Create: `crates/brain/src/stuck/tick.rs`
- Modify: `crates/brain/src/stuck/piece.rs` (the stall half of `recompute`: clear, join, split, D16, D19), `crates/brain/src/stuck_io.rs`, `crates/brain/src/cli.rs` (`brain stuck tick`)
- Test: `crates/brain/tests/it/stuck.rs`

**Interfaces:**
- Consumes: T2 to T7
- Produces:
  - `pub fn tick(act: &Activity, rules: &[Rule], now: Timestamp, read: &dyn Fn(&str) -> Option<Timestamp>) -> Result<Vec<Raised>>`: reads `due_work(now)`, moves forward what a newer read moved, raises or joins (D18, D19), and returns `Raised { id, to: To, owner: Option<String> }` for each newly raised stall (D29).
  - `stuck_io::tick(dirs, vault, config, now) -> Result<usize>`: loads `asks::Readers` once, calls `stuck::tick`, and posts each raise to a session owner (D21), its text from `stall_line` (T7).

- [ ] **Step 1: Write the failing tests:** `a_stopped_owner_is_raised_once_after_its_limit`, `not_raised_one_second_before_the_limit`, `a_read_after_the_last_event_moves_stuck_at_forward`, `a_raised_item_does_not_hold_the_wait_at_zero`, `a_need_is_raised_on_its_review_day_and_cleared_by_its_expiry`, `a_reopened_need_clears_its_stall_and_raises_again_on_its_new_day`, `a_returning_owner_clears_owner_stopped_at_the_next_recheck`, `rechecks_double_up_to_the_ceiling`, `a_split_taking_the_top_hold_keeps_the_next_highest`,  `a_split_moves_its_holds_to_the_new_piece_once`, `a_put_dropping_replaces_clears_replaced`, `a_grown_stall_posts_nothing_new`, `a_closed_need_raises_its_tied_item_on_the_next_tick`, `a_replacing_item_makes_the_replaced_item_due`, `closing_the_replacer_clears_replaced`, `two_items_one_session_names_are_two_stalls`, `two_pieces_joining_keep_one_open_stall`, `two_reasons_on_one_piece_are_one_stall`, `a_higher_reason_arriving_takes_the_open_stall`, `clearing_the_top_reason_raises_the_next_anew`, `a_moving_event_clears_the_open_stall_and_records_the_wait`, `a_tick_before_its_start_raises_nothing`, `each_target_reaches_its_raise`, `a_crash_between_posting_and_posted_posts_once`, `a_raise_posts_to_the_live_owners_home_room`, `a_raise_for_a_stopped_owner_posts_to_the_slips_room`, `with_no_slips_room_a_raise_is_chat_only`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the tick raises a piece once and posts to its owner"`

### Task 9: `due` and the brief

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`due_reply` at `mcp.rs:214` becomes `due_reply_in` with a wrapper; its caller at `mcp.rs:1060`), `crates/brain/src/cli.rs` (`due --json` gains `stuck`), `crates/brain/src/brief.rs`
- Test: `crates/brain/tests/it/due.rs`, `crates/brain/tests/it/brief.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Consumes: `Activity::open_current`, `open_stuck`, `piece`, `waits` (T3); `stuck_part` (T7). The brief reads stalls after its `notice` and before the due notes, in its own `cx.read`; `open_current` uses the busy wait the brief's index read uses.

- [ ] **Step 1: Write the failing tests:** `due_with_nothing_stuck_is_unchanged`, `the_brief_with_nothing_stuck_is_unchanged`, `stuck_leads_due_and_lists_the_rest`, `a_full_stuck_open_and_lost_due_keeps_due_rows`, `due_with_full_stuck_stays_within_due_bytes`, `the_brief_leads_with_the_top_stall_for_the_person`, `a_stall_line_in_the_brief_is_escaped`, `due_json_has_a_stuck_array`, `due_json_hides_a_no_ai_item`, `due_json_with_nothing_stuck_is_unchanged`, `the_brief_on_an_unmigrated_store_shows_nothing_and_migrates_nothing`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain due brief mcp`. Every existing test passes unedited except the read list `crates/brain/tests/it/brief.rs:311` pins, which gains the stuck read: the one edit this task makes to an existing test.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): due and the brief lead with what is stuck"`

### Task 10: The daemon

**Files:**
- Modify: `crates/brain/src/daemon.rs` (the wait chain at `daemon.rs:797-810`; a `raise_stuck` thread beside `raise_slips` at `daemon.rs:918`; the event loop at `daemon.rs:820-831` collects paths under `rooms/` and `needs/`), `crates/brain/src/stuck/mod.rs` (`next_stuck_at`)
- Test: `crates/brain/src/stuck/mod.rs`, `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Consumes: `earliest_stuck_at` (T3), `stuck_io::saw` and `stuck_io::tick` (T6, T8)
- Produces: `pub fn next_stuck_at(earliest: Option<Timestamp>, now: Timestamp, failed_at: Option<Timestamp>, retry: SignedDuration) -> Option<SignedDuration>`: the wait until the earliest, never below zero; after a failed run no sooner than `retry` from the failure. The daemon passes `slips::EVERY` (a `std::time::Duration`) converted with `SignedDuration::try_from`. One thread runs `saw` on the gathered paths, then `tick`; while it runs, paths gather and its term is `Duration::MAX`, as `slipped` is. The earliest is read after each run. At start the daemon runs `saw` once over every `needs/` file and every post from the newest post taken (D23).

- [ ] **Step 1: Write the failing tests:** `next_stuck_at_waits_until_the_earliest_and_never_below_zero`, `a_failed_run_waits_before_trying_again`, `the_daemon_wakes_at_the_earliest_stuck_at` (an item put with `by` 3 s ahead before the scratch daemon starts, raised within the next seconds), `the_daemon_takes_needs_written_while_it_was_down`, `the_daemon_has_no_stuck_period`, `a_room_post_reaches_stuck_through_the_watcher`, `a_restart_raises_on_time_from_the_store`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck daemon`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the daemon sleeps to the earliest stuck_at"`

### Task 11: Docs

**Files:**
- Modify: `ARCHITECTURE.md`, `docs/usage.md`, `docs/rooms.md`

- [ ] **Step 1:** Merge `origin/main` (`git merge origin/main`, never a rebase).
- [ ] **Step 2:** Write the docs as Codebase care lists them.
- [ ] **Step 3: Commit.** `git commit -m "docs(stuck): architecture, usage and rooms"`
