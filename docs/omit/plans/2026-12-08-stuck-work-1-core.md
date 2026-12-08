# Stuck work, slice 1 (core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps every open item, works out from events alone when one has stopped, and raises it in chat: the brief, `due` and one line in a live session. It never polls.

**Architecture:** The rules, limits, ties, evaluation and the stall line live in the library (`brain::stuck`, reachable from `brief.rs`, the binary and `tests/it`). Thin binary adapters (`crates/brain/src/stuck_io.rs`) turn room posts, need files and reader stamps into plain values, and write the posts. The store is six tables in `activity.db`, written only through `Activity` methods in `brain-index`. One function, `stuck_io::saw`, takes changed vault paths; the daemon's watcher, a hidden command and the replay harness all call it, so every row is driven the way the daemon drives it. The daemon gains one sleep term and one thread.

**Tech Stack:** Rust (the workspace's toolchain), SQLite through `db::open` and `db::open_current`, `jiff` times, `serde_json`. New: `proptest` as a workspace dev-dependency of `brain`, and `cargo-mutants` (27.1.0, a tool, not a dependency).

**Spec:** `docs/omit/specs/2026-12-08-stuck-work-design.md`

Review 1 (`.omit/reviews/cold-plan-1.md`) is folded in. Its blockers and most importants sat in the store, the event inputs and the module layout, so those are rewritten whole as the decision list below, not patched row by row. Two scope calls were settled by the chief of staff (8 Dec 13:57, at the recommendations): I10 is decision D9, and I17 is Task 1.

## Decisions

One row, one rule, one test. A task that builds a row names it; the test is written in that task. Ordered so each row rests only on rows above it.

**Layout**

- D1. `stuck` is split. The library module `crates/brain/src/stuck/` (`pub mod stuck` in `lib.rs`) holds `rules`, `limits`, `ties`, `item` (records and need values), `eval` (facts and `stuck_at` over the store), `tick` (deciding raises, no I/O beyond the store) and `line` (the words). The binary's `stuck_io.rs` reads posts, need files and reader stamps, normalises names with `asks::name`, writes posts with `room::write`, and calls the library with plain values. test: `the_library_names_no_binary_module` (a source scan: no file under `crates/brain/src/stuck/` says `crate::room`, `crate::asks` or `crate::slips`). T2.
- D2. `room::names` moves to the library as `brain::words::names`, unchanged, and its callers (`room_watch.rs:46, 47, 52`) and its test (`room.rs:801`, `names_matches_whole_words_only`) move with it. T2.
- D3. Every clock is passed in. No file under `stuck/` or `stuck_io.rs` says `Timestamp::now` or names a network or model word. test: `stuck_reaches_no_network_model_or_clock` in `crates/brain-repo-rules/tests/rules.rs`, a sibling of `people_reach_no_model_or_network` that runs `reaches_out` over those files and also refuses `Timestamp::now`. T2.

**The table**

- D4. A rule row is data: `Rule { reason, when: fn(&Item, &Facts) -> Option<Timestamp>, limit: Limit, moved_by: &'static [Move], raised_to: To, words: &'static str, action: &'static str }`. `when` returns the clock start when the condition holds; `Limit` is `Learned(floor)`, `At` (the start is the due time itself) or `Fixed(d)`. `evaluate` loops over the table it is given; no code outside the table matches on `Reason`. test: `every_reason_is_a_row_and_evaluate_names_none` (a scan of `crates/brain/src/**` outside `crates/brain/src/stuck/rules.rs` and `#[cfg(test)]` modules for `Reason::`). T2.
- D5. The rows, in the spec's order (spec:72-81). `Move` is `Read`, `Progress`, `Close`, `Next`, `By`, `NeedNaming`, `Answer`, `Line`:

  | reason | when (start) | limit | moved_by | raised_to | words | action |
  | --- | --- | --- | --- | --- | --- | --- |
  | OwnerStopped | owner is a session: max(`moved_at`, owner's last read) | Learned(2 h) | Read, Progress, Close | Owner | `its owner {owner} stopped reading` | `restart {owner} or hand it on` |
  | WaitsOnPerson | `next: person`, not `asked`, no `ask_went`, not a need: `moved_at` | Learned(1 h) | NeedNaming, Progress, Close | Person | `waits on {me}, and nobody asked` | `say what happens next` |
  | AskWent | `ask_went` is set: that time | Fixed(0) | Close, NeedNaming | Person | `its ask closed while it stayed open` | `ask again or close it` |
  | SetToMove | `next: anyone`: `moved_at` | Learned(6 h) | Progress, Next, Close | Owner | `set to move and has not` | `look at why it has not moved` |
  | PastDate | `by` is set: `by` | At | Close, By | Next | `its date {by} has passed` | `close it or set a new date` |
  | Replaced | `replaced_at` is set: that time | Learned(24 h) | Close | Owner | `replaced by {by_key}, still open` | `close it` |
  | AskedLongAgo | a need, unanswered: its end | At | Answer | Person | `asked {said}, unanswered` | `answer it or let it go` |
  | SourceSilent | a `source:` item: `moved_at` | Fixed(3 h) | Line | Person | `{source} has sent nothing` | `check the source` |

  One test per row: test: `each_row_raises_at_its_start_plus_limit` (a table-driven test over all eight, built from `RULES`, never restating a number). T2.
- D6. `To::Owner` with no owner, and `To::Next` with `Next::Party(p)`, go to the person in chat, the party named in the line. Only a session owner gets a post. test: `a_party_raise_goes_to_chat_naming_the_party`. T7.

**Items and facts**

- D7. A **need** item is `need:<file stem>`. `open` is true while the file says `status: open`, and also when it was closed with `closed_by: expired`: an expired need is unanswered, so it stays open for stuck work until answered or reopened (spec Settled 3). `next: person`. `by` and the end come from D8. A need ties itself. test: `an_expired_need_stays_open_and_raises_asked_long_ago_once`, test: `an_answered_need_closes_its_item`. T6.
- D8. A need's `by` (`2026-12-10 18:00`, no zone) and `review` (`2026-12-11`, a day) are civil times in the system time zone (`TimeZone::system()`, as `reindex.rs:150` reads today). The end is the start of the day after `review`, matching the needs spec's "expires when `review < today`". A `by` that does not parse is dropped and the need kept. Library functions take a `&TimeZone`; the adapter passes the system one. test: `a_needs_spec_by_and_review_parse_in_the_zone` (the needs spec's own example, under `Pacific/Auckland` and under `UTC`), test: `a_need_with_a_bad_by_is_kept_without_one`. T6.
- D9. A **session** item is `session:<asks::name>`. It is open while it owns an open item, has no owner, `next: owner` and no `by`, so no row matches a session item itself in this slice (slice 5 gives it goal dates). Sessions are tied only by what they post: a post's author is a session, and names of sessions inside other posts tie nothing. A live owner keeps an item; a post naming the item moves ownership to its author only when the current owner has read nothing for `asks::LIVE` (`asks.rs:96`) or there is none. test: `a_session_item_alone_raises_nothing`, test: `a_live_owner_keeps_an_item_named_by_another_session`, test: `a_stopped_owners_item_goes_to_the_next_poster`, test: `a_session_named_in_text_owns_nothing`. T5, T6.
- D10. A post by brain moves nothing: `Message` gains `stuck_of` beside `slip_of` (`room.rs:309-323`, read at `room.rs:371-373`) and one predicate, `Message::brains_own(&self) -> bool` (`slip_of`, `stuck_of` or `copy_of` set). Every reader of `slip_of` uses it, so a stuck post is treated as a slip is: search leaves it out (`room.rs:606`), a watch never counts it as the reader's own (`room_watch.rs:31`) and delivers it to the session it names (`room_watch.rs:50`), slips never take it for an answer (`slips.rs:138`) or an ask (`slips.rs:85`), and `stuck_io` skips it. test: `brains_own_stuck_post_moves_nothing`, test: `a_stuck_post_is_left_out_of_search`, test: `a_stuck_post_is_no_ask_and_no_answer_to_slips`, test: `a_watch_delivers_a_stuck_post_to_the_session_it_names`. T6.
- D11. A **source** item is `source:<name>`, made by the first `take` from that source; every line from it is a `Line` move. T6.
- D12. A record's `rev` is an RFC 3339 time or a whole number, the same type for every revision of a record, compared as such. A lower `rev`, a `rev` of the other type, or the held `rev` with other content is refused; the held `rev` with the same content changes nothing (sources spec Ruling 2). An unknown field anywhere in the line is refused, and nothing else of that line is taken. `no_ai` is a top-level record field. test: `a_lower_rev_is_refused`, test: `a_rev_of_another_type_is_refused`, test: `the_held_rev_with_other_content_is_refused`, test: `the_held_rev_again_changes_nothing`, test: `a_record_with_unknown_fields_is_refused`, test: `a_no_ai_record_is_kept_as_no_ai`. T6.
- D13. Two times per item: `last_event_at` (any event, shown only) and `moved_at` (moving events only). `when` reads `moved_at`, never `last_event_at`. A record moves its item only when `open`, `next`, `owner`, `by` or `progress` changed. test: `a_record_changing_only_why_does_not_move`, test: `a_record_changing_only_names_or_replaces_does_not_move`, and one per moving field, test: `a_record_changing_open_moves`, `a_record_changing_next_moves`, `a_record_changing_owner_moves`, `a_record_changing_by_moves`, `a_record_changing_progress_moves` (written as one table-driven test named `each_moving_field_alone_moves`). T6.
- D14. `Facts` for an item: `owner_read` (the owner's last read, given at tick only), `asked` (a need tied to it, itself included, says `status: open`), `ask_went` (no tied need is open and another tied need closed or expired: the latest such close), `replaced_at` (the earliest first-seen of an open item that replaces it), `need_end`, `said`. All but `owner_read` are read from the store (D16). T2 (the type), T5 (the reads).

**The store**

- D15. Migration `NNNN_stuck` (NNNN is the next free number on the executing branch, 0006 at `079ad77`). Tables: `work` (`key` primary, `source`, `open`, `owner`, `next`, `by`, `progress`, `why`, `no_ai`, `rev`, `hash`, `first_seen`, `moved_at`, `last_event`, `last_event_at`, `anchor`, `stuck_at`), `names` (`name`, `key`), `ties` (`key`, `other`, `kind` in `replaces | need | post`, `at`, primary key all three of the first), `waits` (`rule`, `source`, `waited`, `at`), `stuck` (`id`, `at`, `anchor`, `keys`, `reason`, `others`, `raised_to`, `action`, `limit`, `waited`, `posting`, `posted`, `shown`, `cleared`, `cleared_by`), `cases` (the spec's columns). Indexes: `work(stuck_at) WHERE open = 1 AND stuck_at IS NOT NULL`, `names(name)`, `ties(other)`, and a partial unique index on `stuck(anchor) WHERE cleared IS NULL`. The spec keys the unique index on anchor and reason (spec:132); one open stall per anchor is the stricter form of spec:139 and Call 2 ("raised as one stall"), and keeps the spec's property. `others` holds the piece's other reasons. T3.
- D16. Every event recomputes `stuck_at` for the item it names and for every item one tie away, in both directions, in the same transaction. That is the only recompute rule: a need closing reaches the items it ties, a `replaces` reaches the replaced item, a close reaches the items it replaced, a post reaches the items it names. test: `a_closed_need_raises_its_tied_item_on_the_next_tick`, test: `a_replacing_record_makes_the_replaced_item_due`, test: `closing_the_replacer_clears_replaced`. T6.
- D17. `stuck_at` is the earliest start-plus-limit over the rows whose condition holds and whose reason is not already in the piece's open stall; NULL when there is none. So a raised item does not hold the daemon's wait at zero. test: `a_raised_item_does_not_hold_the_wait_at_zero`. T7.
- D18. A piece is the items joined by ties; its anchor is the key with the oldest `first_seen`, and it does not change when a younger key joins. When a tie joins two pieces, the younger piece's rows take the older anchor; if both had open stalls, the younger stall's reasons join the older one's `others` and the younger row is cleared with `cleared_by: joined <anchor>`. test: `anchor_stays_when_a_newer_key_joins`, test: `two_pieces_joining_keep_one_open_stall`. T5, T6.
- D19. A piece raises its highest reason and lists the rest in `others`. A new reason on a piece with an open stall joins it, and becomes `reason` when it is higher. A moving event for the stall's `reason` clears the stall (spec:150), and a reason still holding raises again on the next tick as a new raise; a moving event for a reason in `others` drops it from `others`. test: `two_reasons_on_one_piece_are_one_stall`, test: `a_higher_reason_arriving_takes_the_open_stall`, test: `clearing_the_top_reason_raises_the_next_anew`. T7.
- D20. On a moving event for an item that had a start, the wait from that start to the event is recorded for each row whose condition held, once per event (keyed by row, item and event), so a re-read post or a remove-and-create adds no second wait. test: `a_moving_event_records_one_wait_per_held_row`, test: `the_same_event_twice_records_one_wait`. T6.
- D21. Hooks never migrate. The brief and the live-session line read stalls through a new `Activity::open_current` over `db::open_current` (`db.rs:85`); a store that is `Updating` shows no stalls. Only the daemon and the `brain` commands migrate, as today. A store migrated by this build is refused as `Newer` by the 0.8.0 migration list. test: `activity_from_a_newer_brain_is_refused_as_newer`, test: `a_hook_on_an_unmigrated_store_shows_nothing_and_migrates_nothing`. T3, T9.

**Entry points**

- D22. `stuck_io::saw(dirs, vault, config, rels: &[String], now) -> Result<()>` takes vault-relative paths: a file under `rooms/` is a post (a missing one changes nothing, since a post is an event), a file under `needs/` is a need, and a missing need file closes its item with `cleared_by: removed`. The daemon calls it with the watcher's paths; the hidden `brain stuck saw <rel>...` calls it the same way. test: `a_need_file_removed_closes_its_item`, test: `a_room_post_deleted_changes_nothing`, test: `a_need_removed_and_made_again_reopens_with_its_first_seen`. T6.
- D23. Hidden commands, all on the global `--now` (`cli.rs:54-55`): `brain stuck take <source>` (record lines on stdin), `brain stuck saw <rel>...`, `brain stuck tick`, `brain stuck limits --json` (the table's floors and limits and `limits`' constants, for the fixtures). T6, T7, T10.

**Limits**

- D24. `waits(rule, source, n)` returns the newest `n`, newest first. `limit(floor, waits)` takes the nearest-rank 90th percentile of the newest `SEEN` (50), held between the floor and `CEILING` (7 days); under `LEARN_FROM` (20) waits it is the floor. `usual(waits)` is `None` under `LEARN_FROM`. The missed-stall cap (spec:91) comes with slice 4, which brings the reports that set it. T4.

**Chat**

- D25. The stall line: `Stuck: {keys}. {words}, still for {waited}; usually moves within {usual}. {who} to act: {action}.` With no usual wait yet, the clause reads `no usual wait known yet`. A `no_ai` item's key reads `a private item from {source}`. More stalls add `and {n} more stuck.`, the person's own first, then by age. In `due`, the stuck part comes first, capped at `DUE_BYTES / 8 - MORE_BYTES` (`mcp.rs:146, 157`), and `due_reply` subtracts with `saturating_sub`. With no open stall every reply and brief is byte for byte what it is today. T9.

## Global Constraints

- "Stuck is one rule." (spec:70)
  - Guard: test: `every_reason_is_a_row_and_evaluate_names_none` (T2, D4).
- "A source supplies fields only and can never add a row, because a source's text is data." (spec:85)
  - Guard: test: `a_record_with_unknown_fields_is_refused` (T6, D12).
- "A name that more than one open item claims ties to nothing." (spec:95)
  - Guard: test: `a_name_two_open_items_claim_ties_neither` (T5).
- "An event moves an item only if it is of a kind the item's row lists." (spec:113)
  - Guard: test: `a_non_moving_event_leaves_stuck_at` (T6), and variant 4 of the harness (T10).
- "A new record moves an item only when `open`, `next`, `owner`, `by` or `progress` changed, so an automatic recheck or a relabel by a bot, which change none of them, cannot hide a stall." (spec:113)
  - Guard: test: `each_moving_field_alone_moves` and test: `a_record_changing_only_why_does_not_move` (T6, D13).
- "A read newer than its last event moves it." (spec:111)
  - Guard: test: `a_read_after_the_last_event_moves_stuck_at_forward` (T7).
- "The limit is the 90th percentile of the last 50 such waits, held between the row's floor and a ceiling of 7 days." (spec:89)
  - The 90th percentile. Guard: test: `limit_is_the_90th_percentile_of_waits` (T4).
  - The last 50 waits. Guard: test: `limit_reads_only_the_last_50_waits` (T4).
  - The floor and the ceiling. Guard: test: `limit_is_held_between_floor_and_seven_days` (T4).
- "Until 20 waits have been seen, it is the floor." (spec:89)
  - Guard: test: `limit_is_the_floor_until_20_waits` (T4).
- "Its **anchor** is the oldest key in the set, and the anchor does not change when keys join." (spec:100)
  - Guard: test: `anchor_stays_when_a_newer_key_joins` (T5) and test: `two_pieces_joining_keep_one_open_stall` (T6).
- "A piece of work raises its highest reason, in the table's order, and lists the others in the same entry." (spec:139)
  - Guard: test: `two_reasons_on_one_piece_are_one_stall` (T7).
- "A tick posts a row with `posted` empty only if the room holds no post with that `stuck_of`, so a crash never posts twice." (spec:144)
  - Guard: test: `a_crash_between_posting_and_posted_posts_once` (T7).
- "A stall **clears** on a moving event for its row, recorded with the event that did it." (spec:150)
  - Guard: test: `a_moving_event_clears_the_open_stall_and_records_the_wait` (T7).
- "Only an event of the right kind moves an item." (spec:34)
  - Guard: test: `a_post_saying_done_closes_nothing` (T6).
- An item marked `no_ai` is named only as a private item from its source (spec line 148, whose sentence quotes the words).
  - Guard: test: `a_no_ai_item_is_named_only_as_private` (T9).
- "**Quiet when nothing is stuck.** Every `due` reply and brief is byte for byte what it is today." (spec:47)
  - `due`. Guard: test: `due_with_nothing_stuck_is_unchanged` (T9), and the existing `due.rs` and `mcp.rs` tests pass unedited.
  - The brief. Guard: test: `the_brief_with_nothing_stuck_is_unchanged` (T9).
  - The live-session line. Guard: test: `a_prompt_with_nothing_stuck_adds_nothing` (T9).
- "**One clock.** Stuck work adds one term to the daemon's sleep, the earliest `stuck_at`, and no period of its own." (spec:48)
  - Guard: test: `the_daemon_wakes_at_the_earliest_stuck_at` (T8) and test: `earliest_stuck_at_skips_closed_and_unset` (T3).
- "`next_stuck_at` is a pure function." (spec:48)
  - Guard: test: `next_stuck_at_waits_until_the_earliest_and_never_below_zero` (T8). The daemon calls it (D17, T8).
- "brain keeps one clock, and it fires only to notice an event that did not come." (spec:31)
  - Guard: test: `stuck_reaches_no_network_model_or_clock` (T2, D3).
- No em or en dashes, no emojis, no Claude attribution, in code, docs or commits.
  - Guard: the repo rule's dash scan (`crates/brain-repo-rules/tests/rules.rs:749-756` reads `scripts/*.sh` only); T10 adds `scripts/stuck-replay.py`, `scripts/stuck-replay.test.py` and `scripts/stuck-mutants.sh` to its list. Commits: the repo's commit-msg hook.

### Codebase care

- Layering: `ARCHITECTURE.md` "Layers". Store methods in `brain-index` (`crates/brain-index/src/activity/stuck.rs`, a child module of `activity.rs` so it reaches `conn`); rules and decisions in the `brain` library; file and room I/O in the `brain` binary (D1).
- Patterns to follow:
  - The tick thread and its hidden command follow `raise_slips` (`crates/brain/src/daemon.rs:918-935`) and `SlipsAction::Tick` (`crates/brain/src/cli.rs:481`).
  - A crash-safe post follows `slips::post` (`crates/brain/src/slips.rs:270-326`): keep the room before the write, look for the back-reference before writing again, clear the room when the write fails. `stuck_io` calls `room::write` with `&[(room::STUCK_OF, &id)]` directly; `slips::post` is not widened, so the slips posts cannot change.
  - A standing context at a hook point follows `BRIEF` (`crates/brain/src/brief.rs:15-19`), registered in `hook.rs:86`.
  - Migrations follow `crates/brain-index/migrations/activity/0005_slips.sql`, listed in `MIGRATIONS` (`crates/brain-index/src/activity.rs:17-23`).
  - Activity tests live in `crates/brain-index/tests/it/activity.rs`.
- Invariants:
  - One open stall per anchor (D15, D19). Prevents a piece raised twice. Binds: T3, T6, T7.
  - The rule table is data (D4). Prevents a reason becoming a code path. Binds: T2, T6, T7, T9.
  - Only moving events move `moved_at` (D13). Prevents a recheck hiding a stall. Binds: T6, T7.
  - Every event recomputes its item and the items one tie away (D16). Prevents a row that never fires. Binds: T6, T7.
  - Times come from the passed clock (D3). Prevents the replay and the daemon disagreeing. Binds: T2 to T8.
  - brain's own posts move nothing (D10). Prevents a raise clearing itself. Binds: T6, T7.
  - Hooks never migrate (D21). Prevents a running older daemon losing its store mid-session. Binds: T3, T9.
- Registry classes: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": D21, with its two tests. "A derived copy names every later change of its source": `work` rows derive from need files, posts and records. Edited: a need file's new frontmatter is a new event (D7, D13); a post edited is read again and adds no second wait (D20). Removed: D22. Returned or moved: the debouncer keeps no rename pairing (`daemon.rs:854-869`, `NoCache`), so a move is a remove and a create; the item keeps its key by stem, reopens with its first `first_seen`, and records no second wait (D20, D22). A record has no file; a lower or equal `rev` is D12. The person edits no copy: the store is not in the vault.
- Docs that move with the code: `ARCHITECTURE.md` (the stuck thread, the library and adapter split, the six tables), `docs/usage.md` (what `activity.db` now holds, that it stays on the machine, and the D21 refusal), `docs/rooms.md` (brain's stuck posts beside its slips), the README's planned line (Vision 8). T11.

## Review Focus

1. A session name that is also an ordinary word ("cfo", "gym") in a post. Expected: a name in text ties only items whose `names` list it, and a session item has no names, so the word ties nothing (D9). Pinned in T5: test: `a_common_word_ties_no_session`.
2. A need file edited by hand to a malformed `by`. Expected: kept with no `by`, no panic (D8). Pinned in T6: test: `a_need_with_a_bad_by_is_kept_without_one`.
3. The clock going backwards (a restored store, a changed zone). Expected: nothing raised before its start, and `stuck_at` never earlier than `moved_at`. Pinned in T7: test: `a_tick_before_the_last_event_raises_nothing`.
4. Thousands of open items. Expected: a tick reads only due rows and their one-tie neighbours. Pinned in T3: test: `due_work_reads_only_rows_past_stuck_at` (10,000 rows, 3 due, `EXPLAIN QUERY PLAN` uses the index).
5. The `due` byte budget with all three parts full. Expected: no underflow, the stuck part within its cap with `and N more stuck.`, the due rows keep their share. Pinned in T9: test: `a_full_stuck_open_and_lost_due_keeps_due_rows`.

## Second executor

none

## Not Built

- Pushed sources (the running program, heartbeats, restarts): slice 2. `brain stuck take` feeds the same `stuck::item::take` the program will.
- Asks found in sessions: slice 3.
- The feedback loop (`report_miss` kinds, cases from sessions, scrubbing, the fix run) and the missed-stall cap on limits (spec:91): slice 4. So Done means 5 and the "session reports a missed stall" part of Done means 6 wait for it. The `cases` table is made here, since the real set is held in its shape.
- Goal dates in handoffs, acting on a stall, the phone: slices 5 to 7. A session item has no `by` until slice 5 (D9).
- The second half of Done means 4, "Over a replayed real week, raises come to at most 10% more than the cases": a real week of events needs a pushed source (slice 2), since in slice 1 every non-brain item is a hand-written `take` line. The slice 2 plan carries it.
- The needs-in-brain build itself: this slice reads need files in that spec's shape and writes none.

## Live check

- The chat rehearsal (Done means 6, without the feedback part): headless sessions over a scratch brain show the brief line, the `due` section and the live-session line once when a stall is due, and none when nothing is stuck. T11.

## Handoffs

- The chief of staff: the needs spec now says an expired need is raised as stuck (Task 1, on `worktree-needs-in-brain-spec`), for whoever plans needs in brain.
- The chief of staff: the omit-side plan that maps code-host webhooks onto `item` (spec "A source that pushes") is needed before slice 2.

## Library contract

none (no third-party library is wrapped; `proptest` is used only in tests)

---

### Task 1: The needs spec says an expired need is raised as stuck

**Files:**
- Modify: `/Users/robin/dev/brain/.claude/worktrees/needs-in-brain-spec/docs/omit/specs/2026-12-06-needs-in-brain-design.md` on branch `worktree-needs-in-brain-spec`, in its worktree `/Users/robin/dev/brain/.claude/worktrees/needs-in-brain-spec`

- [ ] **Step 1:** Check no session is working in that worktree (`git -C <worktree> status`, and the lane rooms). If one is, post the change to it instead and ledger the handoff.
- [ ] **Step 2:** In "The daemon pass", say that the close writes `status: done`, `closed_by: <closer>` and `closed: <day>`, and that an expired need is raised once as stuck by stuck work (its Settled 3): the expiry close is the event that raises it, so the pass needs no order with stuck work's tick. In "Done means" 5, add that each need it expires is raised as stuck.
- [ ] **Step 3: Commit there.** `git -C <worktree> commit -am "spec: needs, an expired need is raised as stuck (stuck work Settled 3)"`

### Task 2: The library module, the rule table and `words`

**Files:**
- Create: `crates/brain/src/stuck/mod.rs`, `crates/brain/src/stuck/rules.rs`, `crates/brain/src/words.rs`
- Modify: `crates/brain/src/lib.rs` (`pub mod stuck; pub mod words;`), `crates/brain/src/room.rs` (drop `names`, its test moves), `crates/brain/src/room_watch.rs:46-52` (call `brain::words::names`), `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain/src/stuck/rules.rs`, `crates/brain/src/words.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Produces:
  - `pub struct Item { key: String, source: String, open: bool, owner: Option<String>, next: Next, by: Option<Timestamp>, progress: Option<Timestamp>, replaces: Vec<String>, names: Vec<String>, why: Option<String>, no_ai: bool, moved_at: Timestamp, first_seen: Timestamp }`
  - `pub enum Next { Owner, Person, Anyone, Party(String) }`
  - `pub enum Reason` (eight, in table order, `Ord`), `pub enum Move`, `pub enum Limit`, `pub enum To`, `pub struct Rule` (D4)
  - `pub struct Facts { owner_read: Option<Timestamp>, asked: bool, ask_went: Option<Timestamp>, replaced_at: Option<Timestamp>, need_end: Option<Timestamp>, said: Option<Timestamp> }` (D14)
  - `pub static RULES: [Rule; 8]`
  - `pub fn evaluate(rules: &[Rule], item: &Item, facts: &Facts, limit: impl Fn(Reason) -> SignedDuration) -> Vec<(Reason, Timestamp)>`: each row whose `when` holds, with its `stuck_at`.
  - `brain::words::names(text: &str, name: &str) -> bool`, moved unchanged.

- [ ] **Step 1: Write the failing tests:** test: `each_row_raises_at_its_start_plus_limit`, test: `every_reason_is_a_row_and_evaluate_names_none`, test: `the_library_names_no_binary_module`, test: `stuck_reaches_no_network_model_or_clock` (with planted `Timestamp::now()` and `reqwest::get` cases that it must catch), and `names_matches_whole_words_only` moved into `words.rs`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::rules words` and `cargo nextest run -p brain-repo-rules stuck_reaches`. Expected: compile errors or failures.
- [ ] **Step 3: Implement** the types, the table (D5) and `evaluate`; move `names`.
- [ ] **Step 4: Run the tests and see them pass.** Same commands, plus `cargo nextest run -p brain room_watch room`. Expected: all pass.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): the rule table as data, in the library"`

### Task 3: The store

**Files:**
- Create: `crates/brain-index/migrations/activity/NNNN_stuck.sql`, `crates/brain-index/src/activity/stuck.rs`
- Modify: `crates/brain-index/src/activity.rs` (`MIGRATIONS`, `mod stuck;`, `Activity::open_current`)
- Test: `crates/brain-index/tests/it/activity.rs`

**Interfaces:**
- Consumes: none from earlier tasks (`brain-index` cannot name `brain`; rows are plain columns).
- Produces, on `Activity` (D15):
  - `WorkRow` (the `work` columns, `names: Vec<String>` from `names`), `Tie { key, other, kind: &str, at }`, `NewStuck { at, anchor, keys, reason, others, raised_to, action, limit, waited }`, `Stuck` (every `stuck` column), `NewCase` (the spec's `cases` columns but `id`).
  - `put_work(&self, w: &WorkRow) -> Result<()>`, `work(&self, key) -> Result<Option<WorkRow>>`, `open_work_named(&self, name) -> Result<Vec<WorkRow>>`, `piece(&self, anchor) -> Result<Vec<WorkRow>>`, `due_work(&self, now) -> Result<Vec<WorkRow>>`, `earliest_stuck_at(&self) -> Result<Option<Timestamp>>`
  - `tie(&self, t: &Tie) -> Result<()>`, `ties_of(&self, key) -> Result<Vec<Tie>>` (both directions)
  - `add_wait(&self, rule, source, waited, at, event: &str) -> Result<()>` (unique on rule, item and event, D20), `waits(&self, rule, source, n) -> Result<Vec<SignedDuration>>` (newest first, D24)
  - `raise(&self, s: &NewStuck) -> Result<Option<i64>>` (`None` when the anchor has an open stall), `join_reason(&self, id, reason, top: bool)`, `drop_reason(&self, id, reason)`, `open_stuck(&self) -> Result<Vec<Stuck>>`, `clear_stuck(&self, id, at, by)`, `rekey_stuck(&self, from_anchor, to_anchor, at)` (D18), `mark_stuck_posting(&self, id, room: Option<&str>)`, `mark_stuck_posted(&self, id, at)`, `mark_stuck_shown(&self, id, at)`, `add_case(&self, c: &NewCase)`
  - `Activity::open_current(path: &Path) -> Result<Activity>` over `db::open_current` (D21).

- [ ] **Step 1: Write the failing tests:** test: `a_second_raise_of_one_anchor_is_none`, test: `a_cleared_stall_can_be_raised_again`, test: `due_work_reads_only_rows_past_stuck_at`, test: `earliest_stuck_at_skips_closed_and_unset`, test: `ties_of_reads_both_directions`, test: `waits_come_newest_first`, test: `the_same_event_twice_records_one_wait`, test: `activity_from_a_newer_brain_is_refused_as_newer` (a store migrated by this list, opened with the first five migrations, is `Newer`).
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain-index activity`. Expected: they fail.
- [ ] **Step 3: Implement** the migration and the methods.
- [ ] **Step 4: Run the tests and see them pass.** Same command. Expected: pass, and the 14 existing activity tests unchanged.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): six tables in activity.db"`

### Task 4: Learned limits

**Files:**
- Create: `crates/brain/src/stuck/limits.rs`
- Test: the same file

**Interfaces:**
- Produces: `pub const CEILING: SignedDuration` (7 days), `pub const SEEN: usize` (50), `pub const LEARN_FROM: usize` (20), `pub const PERCENTILE: f64` (0.9); `pub fn limit(floor: SignedDuration, newest_first: &[SignedDuration]) -> SignedDuration`; `pub fn usual(newest_first: &[SignedDuration]) -> Option<SignedDuration>` (D24).

- [ ] **Step 1: Write the failing tests:** test: `limit_is_the_floor_until_20_waits` (19 waits of 10 h, floor 2 h: 2 h), test: `limit_is_the_90th_percentile_of_waits` (20 waits of 1 to 20 h: 18 h, nearest rank), test: `limit_reads_only_the_last_50_waits` (the 10 oldest of 60 are 100 h and are ignored), test: `limit_is_held_between_floor_and_seven_days`, test: `usual_is_none_under_20_waits`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::limits`
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run, then commit.** `git commit -m "feat(stuck): limits learned from the last 50 waits"`

### Task 5: Ties, names, anchors and facts

**Files:**
- Create: `crates/brain/src/stuck/ties.rs`, `crates/brain/src/stuck/eval.rs`
- Test: the same files

**Interfaces:**
- Consumes: `Item`, `Facts` (T2); `Activity` ties, names and work reads (T3); `words::names` (T2)
- Produces:
  - `pub fn named_in(text: &str, act: &Activity) -> Result<Vec<String>>`: keys of open items whose `names` appear in `text` at word edges; a name more than one open item claims gives nothing.
  - `pub fn anchor(keys: &[(String, Timestamp)]) -> String`: the oldest `first_seen` (D18).
  - `pub fn owner_after(current: Option<&str>, current_read: Option<Timestamp>, poster: &str, now: Timestamp) -> Option<String>` (D9).
  - `pub fn facts(act: &Activity, item: &Item, owner_read: Option<Timestamp>) -> Result<Facts>` (D14).

- [ ] **Step 1: Write the failing tests:** test: `a_name_two_open_items_claim_ties_neither`, test: `a_common_word_ties_no_session`, test: `a_name_inside_a_longer_word_does_not_match` (`#110` in `#1100`), test: `anchor_stays_when_a_newer_key_joins`, test: `a_live_owner_keeps_an_item_named_by_another_session`, test: `a_stopped_owners_item_goes_to_the_next_poster`, test: `a_session_named_in_text_owns_nothing`, test: `facts_read_asked_ask_went_and_replaced_from_ties`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck::ties stuck::eval`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): ties only by stated names, and facts from the store"`

### Task 6: Events in

**Files:**
- Create: `crates/brain/src/stuck/item.rs`, `crates/brain/src/stuck_io.rs`, `crates/brain/tests/it/stuck.rs`
- Modify: `crates/brain/src/main.rs` (`mod stuck_io;`), `crates/brain/src/cli.rs` (hidden `Command::Stuck` with `take` and `saw`), `crates/brain/src/room.rs` (`STUCK_OF`, `Message::stuck_of`, `Message::brains_own`, and its use at `room.rs:606`), `crates/brain/src/room_watch.rs:31, 50`, `crates/brain/src/slips.rs:85, 138`, `crates/brain/tests/it/main.rs` (`mod stuck;`)
- Test: `crates/brain/tests/it/stuck.rs`, `crates/brain/tests/it/room.rs`, `crates/brain/tests/it/slips.rs`, `crates/brain/tests/it/room_watch.rs`

**Interfaces:**
- Consumes: T2 to T5
- Produces:
  - `pub fn take(act: &Activity, source: &str, line: &str, now: Timestamp) -> Result<Taken>` in `stuck::item`; `Taken` is `Moved | Unmoved | Refused(String)` (D11 to D13).
  - `pub fn on_post(act: &Activity, author: &str, body: &str, event: &str, now: Timestamp, owner_read: &dyn Fn(&str) -> Option<Timestamp>) -> Result<()>` and `pub fn on_need(act: &Activity, key: &str, need: Option<&Need>, event: &str, now: Timestamp) -> Result<()>` in `stuck::item`; `Need { status, closed_by, by, review, said, names }`, `None` for a removed file (D7, D8, D22). Each records waits (D20) and recomputes (D16).
  - `stuck_io::saw` (D22), behind `brain stuck saw` and `brain stuck take` (D23).

- [ ] **Step 1: Write the failing tests** (all named in D7 to D13, D16, D20, D22): `an_expired_need_stays_open_and_raises_asked_long_ago_once`, `an_answered_need_closes_its_item`, `a_needs_spec_by_and_review_parse_in_the_zone`, `a_need_with_a_bad_by_is_kept_without_one`, `a_session_item_alone_raises_nothing`, `brains_own_stuck_post_moves_nothing`, `a_stuck_post_is_left_out_of_search`, `a_stuck_post_is_no_ask_and_no_answer_to_slips`, `a_watch_delivers_a_stuck_post_to_the_session_it_names`, `a_lower_rev_is_refused`, `a_rev_of_another_type_is_refused`, `the_held_rev_with_other_content_is_refused`, `the_held_rev_again_changes_nothing`, `a_record_with_unknown_fields_is_refused`, `a_no_ai_record_is_kept_as_no_ai`, `each_moving_field_alone_moves`, `a_record_changing_only_why_does_not_move`, `a_record_changing_only_names_or_replaces_does_not_move`, `a_non_moving_event_leaves_stuck_at`, `a_post_saying_done_closes_nothing`, `a_closed_need_raises_its_tied_item_on_the_next_tick`, `a_replacing_record_makes_the_replaced_item_due`, `closing_the_replacer_clears_replaced`, `two_pieces_joining_keep_one_open_stall`, `a_moving_event_records_one_wait_per_held_row`, `a_need_file_removed_closes_its_item`, `a_room_post_deleted_changes_nothing`, `a_need_removed_and_made_again_reopens_with_its_first_seen`. The `tests/it` ones drive `brain stuck take` and `brain stuck saw` with `--now`.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck room slips room_watch`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass**, with every existing `room`, `slips` and `room_watch` test unedited.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): records, room posts and need files move items"`

### Task 7: The tick, raising and the post

**Files:**
- Create: `crates/brain/src/stuck/tick.rs`
- Modify: `crates/brain/src/stuck_io.rs` (`tick` and the post), `crates/brain/src/cli.rs` (`brain stuck tick`)
- Test: `crates/brain/tests/it/stuck.rs`, `crates/brain/tests/it/slips.rs`

**Interfaces:**
- Consumes: T2 to T6
- Produces:
  - `pub fn tick(act: &Activity, rules: &[Rule], now: Timestamp, owner_read: &dyn Fn(&str) -> Option<Timestamp>) -> Result<Vec<Raise>>` in `stuck::tick`: reads `due_work(now)`, moves forward what a newer read moved, raises or joins per D17 and D19, and returns the raises that need a post (`Raise { id, owner, text }`).
  - `stuck_io::tick(dirs, vault, config, now) -> Result<usize>`: loads `asks::Readers` once, calls `stuck::tick`, and posts each raise to the owner's home room (its newest reading, `room.rs:140`) while it is live, else `config.rooms.slips`, else nowhere, crash-safe as `slips::post` is (Codebase care).

- [ ] **Step 1: Write the failing tests:** before anything else, test: `a_slip_post_is_this_whole_file` (asserts one whole slip file, so the slips path is pinned); then `a_stopped_owner_is_raised_once_after_its_limit`, `not_raised_one_second_before_the_limit`, `a_read_after_the_last_event_moves_stuck_at_forward`, `a_raised_item_does_not_hold_the_wait_at_zero`, `two_reasons_on_one_piece_are_one_stall`, `a_higher_reason_arriving_takes_the_open_stall`, `clearing_the_top_reason_raises_the_next_anew`, `a_moving_event_clears_the_open_stall_and_records_the_wait`, `a_crash_between_posting_and_posted_posts_once`, `a_tick_before_the_last_event_raises_nothing`, `a_party_raise_goes_to_chat_naming_the_party`, `a_raise_posts_to_the_live_owners_home_room`, `a_raise_for_a_stopped_owner_posts_to_the_slips_room`, `with_no_slips_room_a_raise_is_chat_only`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck slips`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the tick raises a piece once and posts to its owner"`

### Task 8: The daemon

**Files:**
- Modify: `crates/brain/src/daemon.rs` (the wait chain at `daemon.rs:797-810`; a `raise_stuck` thread beside `raise_slips` at `daemon.rs:918`; the event loop at `daemon.rs:820-831` collects paths under `rooms/` and `needs/`), `crates/brain/src/stuck/mod.rs` (`next_stuck_at`)
- Test: `crates/brain/src/stuck/mod.rs`, `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Consumes: `Activity::earliest_stuck_at` (T3), `stuck_io::saw` and `stuck_io::tick` (T6, T7)
- Produces: `pub fn next_stuck_at(earliest: Option<Timestamp>, now: Timestamp, failed_at: Option<Timestamp>) -> Option<SignedDuration>`: the wait until the earliest, never below zero; after a failed tick, no sooner than `slips::EVERY` from the failure, so an error never spins the loop. One thread runs `saw` on the collected paths, then `tick`; while it runs, paths gather and its term is `Duration::MAX`, as `slipped` is. The earliest is read after each run.

- [ ] **Step 1: Write the failing tests:** test: `next_stuck_at_waits_until_the_earliest_and_never_below_zero`, test: `a_failed_tick_waits_before_trying_again`, test: `the_daemon_wakes_at_the_earliest_stuck_at` (a scratch daemon, a need with an end 3 s out, raised within the next seconds), test: `a_room_post_reaches_stuck_through_the_watcher`, test: `a_restart_raises_on_time_from_the_store`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain stuck daemon`.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the daemon sleeps to the earliest stuck_at"`

### Task 9: Raising in chat

**Files:**
- Create: `crates/brain/src/stuck/line.rs` (the words and `STUCK_LINE`)
- Modify: `crates/brain/src/mcp.rs` (`due_reply` at `mcp.rs:214`), `crates/brain/src/cli.rs` (`due --json` gains `stuck`), `crates/brain/src/brief.rs`, `crates/brain/src/hook.rs:86` (register `STUCK_LINE`)
- Test: `crates/brain/tests/it/due.rs`, `crates/brain/tests/it/brief.rs`, `crates/brain/tests/it/hook.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Consumes: `Activity::open_current`, `open_stuck`, `mark_stuck_shown`, `waits` (T3); `limits::usual` (T4); `RULES` words and actions (T2)
- Produces: `pub fn stall_line(s: &Stuck, usual: Option<SignedDuration>, me: &str) -> String` and `pub fn stuck_part(stalls: &[Stuck], cap: usize, ...) -> String` (D25); `pub const STUCK_LINE: Standing` at `Point::Prompt`, which says the top stall raised to the person that is not yet `shown`, once, and marks it.

- [ ] **Step 1: Write the failing tests:** `due_with_nothing_stuck_is_unchanged`, `the_brief_with_nothing_stuck_is_unchanged`, `a_prompt_with_nothing_stuck_adds_nothing`, `stuck_leads_due_and_counts_the_rest`, `a_full_stuck_open_and_lost_due_keeps_due_rows`, `a_no_ai_item_is_named_only_as_private`, `a_raise_with_no_usual_says_none_known_yet`, `the_brief_leads_with_the_top_stall_for_the_person`, `a_live_session_hears_a_stall_once`, `due_json_has_a_stuck_array`, `a_hook_on_an_unmigrated_store_shows_nothing_and_migrates_nothing`.
- [ ] **Step 2: Run, implement, run.** Run: `cargo nextest run -p brain due brief hook mcp`, every existing test unedited.
- [ ] **Step 3: Commit.** `git commit -m "feat(stuck): the brief, due and a live session say what is stuck"`

### Task 10: The harness, properties and mutants

**Files:**
- Create: `scripts/stuck-replay.py`, `scripts/stuck-replay.test.py`, `scripts/stuck-mutants.sh`, `crates/brain/tests/fixtures/stuck/` (one `.jsonl` per row, each row again in three domains that are not software: a client quote waiting on a signature, a supplier order, a contractor booking), `crates/brain/tests/fixtures/stuck/seeds/`, `crates/brain/tests/it/stuck_props.rs`
- Modify: `Cargo.toml` (`proptest` in `[workspace.dependencies]`), `crates/brain/Cargo.toml` (`proptest.workspace = true` under dev-dependencies), `crates/brain/tests/it/main.rs` (`mod stuck_props;`), `crates/brain/src/cli.rs` (`brain stuck limits --json`), `.github/workflows/ci.yml` (a step beside `slips-replay.test.py` at `ci.yml:49-51`: `python3 -I scripts/stuck-replay.test.py target/debug/brain`), `crates/brain-repo-rules/tests/rules.rs:749-756` (the dash scan reads the three new scripts)

**Interfaces:**
- Consumes: `brain stuck take`, `saw`, `tick`, `limits` (D23)
- Produces: `stuck-replay.py <brain> [--cases <file>]` prints each fixture's twelve variants as pass or fail and exits non-zero on any fail. Fixtures carry posts and need files as files laid into the scratch vault and fed by `saw`, records by `take`. They read every number through `brain stuck limits --json`.

- [ ] **Step 1: Write the fixtures and the twelve variants** as the spec's Proof lists them. Variant 7 (a restart) holds in the harness because each step is its own process; T8's `a_restart_raises_on_time_from_the_store` covers a live daemon.
- [ ] **Step 2: Write the properties**, 10,000 cases a run (`PROPTEST_CASES` respected), in process through the library over a scratch `Activity`, each its own test: `never_two_open_stalls_for_one_anchor`, `earliest_stuck_at_matches_brute_force`, `every_raise_has_a_passed_limit_and_no_later_move`, `a_moving_event_clears_its_raise`, `prefix_then_rest_equals_one_replay`, `a_learned_limit_stays_in_bounds`. A failing seed is saved under `seeds/` and replayed as a fixed case.
- [ ] **Step 3: Write the table mutation test**, test: `each_rule_mutation_turns_a_case_red`: for each row of `RULES`, three mutated tables (its condition never holds; one `moved_by` entry dropped, for each entry; its floor or fixed limit set to zero), each run through `evaluate` over that row's fixtures in process, and each must change at least one verdict.
- [ ] **Step 4: Write `scripts/stuck-mutants.sh`**: `cargo mutants --test-tool nextest --file 'crates/brain/src/stuck/**' --timeout 120 -- -E 'test(stuck)'` with `ORT_DYLIB_PATH` set as `scripts/test.sh` sets it, failing when a mutant survives. It is run before the final review, not in CI.
- [ ] **Step 5: Run all of it.** Run: `python3 -I scripts/stuck-replay.test.py target/debug/brain`, `cargo nextest run -p brain stuck_props each_rule_mutation`, `sh scripts/stuck-mutants.sh`. Expected: all pass, no mutant survives; add a test for each survivor and ledger the count and run time.
- [ ] **Step 6: Commit.** `git commit -m "test(stuck): the replay harness, properties and mutants"`, naming `proptest` in the body.

### Task 11: The real set, docs and the live check

**Files:**
- Create: `~/.claude-bot/private/stuck-cases-2026-12-08.jsonl` (private, outside the repository): the 8 December count (`~/.claude-bot/reports/2026-12-08-stuck-work.md`) as `take` lines and files for `saw`, each with its expected reason.
- Modify: `ARCHITECTURE.md`, `README.md` (the planned line), `docs/usage.md`, `docs/rooms.md`

- [ ] **Step 1: Replay the real set.** Run: `python3 -I scripts/stuck-replay.py target/debug/brain --cases ~/.claude-bot/private/stuck-cases-2026-12-08.jsonl`. Expected: every case raised under its reason. Ledger the count.
- [ ] **Step 2: Docs**, as Codebase care lists them.
- [ ] **Step 3: The live check.** Headless sessions over a scratch brain, five runs each: a stall due, and nothing stuck. Ledger `Live check: chat rehearsal: <counts>`.
- [ ] **Step 4: Commit.** `git commit -m "docs(stuck): architecture, usage, rooms and the planned line"`
