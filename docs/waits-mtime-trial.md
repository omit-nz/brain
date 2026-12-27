# Can an older file time replace the waits in mcp.rs?

For two of the four waits, yes. For the other two, no: the note that has to be earlier there is a correction, and brain orders a correction by the time in its id, not by its file time.

| Wait | Test in `crates/brain/tests/it/mcp.rs` | Result |
|---|---|---|
| 1, line 657 | `ids_that_say_no_time_leave_one_days_notes_ordered_by_file_time` | Holds. Wait removed |
| 2, line 777 | `a_note_written_later_that_day_outranks_a_correction` | Does not hold. Wait kept |
| 3, line 790 | `a_file_time_is_the_earlier_of_made_and_last_written` | Does not hold. Wait kept |
| 4, line 813 | `a_note_rewritten_with_its_time_kept_is_not_redated` | Holds. Wait removed |

Line numbers are those of the starting commit, `bc7115d0b8`. Everything here ran on Linux only.

## Which time the code compares

Both, as the earlier of the two. `named_select` in `crates/brain-index/src/search.rs` reads:

```sql
MIN(COALESCE(NULLIF(n.birth_ns, 0), n.mtime_ns), n.mtime_ns)
```

So an old modification time alone makes a file old, whatever its creation time. It cannot make a file newer, because the creation time still caps it.

That time is only used for a note with no v7 id. `Named::written` in `crates/brain-index/src/recent.rs` takes the time inside a v7 id first and falls back to the file time. The ids in wait 1 are v4, and `older.md` and `later.md` have no id, so those go by file time. A correction is written by brain with a v7 id, so its file time is never looked at. Times are compared in milliseconds.

## Why each holds or not

**Wait 1 holds.** Both notes go by file time. `b.md` gets an old modification time, so `a.md` is later.

**Wait 4 holds.** `older.md` goes by file time and gets an old one. The correction goes by its id, which is minted now. The test then sets a far later creation time in the store, and still checks that the modification time wins.

**Waits 2 and 3 do not hold.** The correction is the earlier note, and setting its file time changes nothing. `later.md` is the one that goes by file time, and a modification time cannot move it later than its creation.

A plain repeat run does not show this. With the wait removed, and with or without the older time, waits 2 and 3 passed 100 of 100 runs. In wait 2 the time between the correction's id and `later.md` was 22 to 26 ms over 60 runs with no wait, so the order was right only because this machine took that long. What shows it is making the files in the wrong order on purpose, 20 ms apart, and asking the set time to put them right:

| Files made in the wrong order, then an older time set | Passed |
|---|---|
| Wait 1 | 100 of 100 |
| Wait 2 | 0 of 100 |
| Wait 3 | 0 of 100 |
| Wait 4 | 100 of 100 |

In 2 and 3 the run gave `0-inbox/correction-plan.md` where the test wants `later.md`.

## The diff

`set_changed` was already in `crates/brain/tests/it/main.rs`. It calls `File::set_modified`.

Wait 1:

```diff
-    std::thread::sleep(std::time::Duration::from_millis(20));
+    crate::set_changed(&h.vault.path().join("b.md"), "2026-01-05T09:00:00Z");
     h.put("a.md", &first);
```

Wait 4:

```diff
-    std::thread::sleep(std::time::Duration::from_millis(20));
+    crate::set_changed(&h.vault.path().join("older.md"), "2026-01-05T09:00:00Z");
     corrected(&mut Mcp::start(&h), "plan.md", "the plan is Friday");
```

Waits 2 and 3: no change.

`crates/brain-repo-rules/waits.toml` goes from 4 to 2 for this entry, because the wait check is red while a removed wait is still listed. No assertion changed.

## The tests still fail when the code is broken

Each break was made in a separate checkout, run, and undone. "Before" is the test with its wait, "after" is the test with the set time.

| Break in the code under test | Wait 1 before | Wait 1 after | Wait 4 before | Wait 4 after |
|---|---|---|---|---|
| None | pass | pass | pass | pass |
| File time ignored | fail | fail | pass | pass |
| File time order reversed | fail | fail | pass | pass |
| Creation time only | pass | pass | fail | fail |
| Later of the two times | pass | pass | fail | fail |
| Modification time only | pass | pass | pass | pass |

Each changed test catches what it caught before. With the file time ignored, test 1 says `left: "b.md", right: "a.md"`.

The last row is a gap that was there before: none of the four tests fails when the code reads the modification time only. Whether a test elsewhere does was not checked.

## What was run

On Linux x86_64, kernel 6.18, 4 cores, debug build:

- The two changed tests, 250 runs each on ext4 and 250 each on tmpfs, 6 at a time: 1000 of 1000 passed.
- The trial variants of all four, 100 runs each on ext4: the wait removed, the wait replaced, and the wrong order above. These variants are not in the branch.
- The breaks above, one run each.
- After the change: every `mcp` test in the `it` test binary of `brain`, and all of `brain-repo-rules`. 137 and 169 passed, none failed. Two in `brain-repo-rules` are marked ignored and did not run.

## What was not run

- **macOS and Windows.** There was no such machine, and CI runs on a pull request, the merge queue or a push to main, so pushing this branch starts nothing.
- **The rest of the workspace's tests.** The change touches two tests and the list of waits.

What the code says to expect on those two, not tested:

- **Windows**: brain stores a creation time of 0 there, so only the modification time counts, and that is what the tests set. `set_changed` opens the file for writing, as Windows needs.
- **macOS**: brain reads the creation time as on Linux and takes the earlier of the two. If the system also moves the creation time back to match, the earlier of the two is the same.

## What to do next

1. Take the change for waits 1 and 4 once a pull request has run it on macOS and Windows.
2. Correct the reason in `waits.toml` for the two that stay. It says two files must be created on different clock ticks. What they need is a file time at least one millisecond after the time in the correction's id.
3. The figures in `docs/no-arbitrary-waits.md` (402 listed, 22 stay, 4 of them here) are from before this change and were left alone. Two fewer now.

There may be another way for waits 2 and 3: put an older v7 id in the correction file after brain writes it. It passed 100 of 100 for each, in the right order and in the wrong one. The cost is that the test no longer uses the id brain minted, so it would not notice brain minting an id with a wrong time. That is a looser test, so it was not done.
