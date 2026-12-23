# Work graph 1a, fix round 2 of the repo rules

Branch `work-graph-1a` at `14fb616`, one commit on `b2fa864`. Only
`crates/brain-repo-rules/tests/rules.rs` changed. No pull request opened. Nothing blocks.

## Fixes

1. `writing_work` keeps the dot as a word. It skips a schema only where it stands before the
   table being matched. `{:?}` and `{:}` count as a name, as `{}` does. Planted: the `.unwrap()`
   line, `"UPDATE work_nodes".to_owned()`, `{:?}.work_nodes`, `{:}.work_nodes`.
2. The list in the every-column rule splits at a double quote and a semicolon too. Planted:
   `concat!("SELECT *", " FROM work_nodes")` and `SELECT *;`.
3. The quotes around a single name come off before a RETURNING list is cut. Planted:
   `RETURNING "id", *` in a raw string and with escaped quotes. A control,
   `RETURNING "id"` followed by `at * 1000` in the Rust after it, must pass.
4. Done, it was a small change. `work_tables()` reads the names from the `brain-work`
   migrations, and the test asserts the five are among them. The control
   `hasher.update(work_id); fn update(work_dir: &Path) {}` must pass.

Added beyond the ask:

- `work_` alone still counts as a table in the write rule. Matching whole names would
  otherwise have let `DELETE FROM work_{}` through, which the prefix caught. Planted.
- The column list also splits at a backslash and reads `\n` and `\t` as spaces. Without that,
  `SELECT *\` carried on to the next line passed, and so did `SELECT id,\n* FROM`. Planted.

## Red, then green

- Plants on the old rules: 72 run, 70 passed, 2 failed (`no_core_code_reads_extensions`,
  `only_the_work_applier_writes_work_tables`). The first missed all six column lines then
  planted. The second stops at its first miss, the `{:?}` line; the guards below show the others.
- After the fixes: 72 run, 72 passed.
- 16 of 16 guards, each broken alone, turned one test red (71 passed, 1 failed):

| Guard broken | What went red |
| --- | --- |
| the dot pops its word while splitting | the `.unwrap()` line |
| no schema skip | `store.work_nodes` |
| `{}` not a name | `{}.work_nodes` |
| `{:}` not a name | `{:}.work_nodes` |
| `{:?}` not a name | `{:?}.work_nodes` |
| `work_` prefix in place of the names | the `hasher.update(work_id)` control |
| `work_` alone not a name | `DELETE FROM work_{}` |
| no table read from the migration | the check for the five names |
| list not split at a quote | the `concat!` line |
| list not split at a semicolon | `SELECT *;` |
| list not split at a backslash | `SELECT *\` over two lines |
| names keep their quotes | both `RETURNING "id", *` lines |
| escaped quotes kept | the escaped `RETURNING` line |
| `\n` kept | `SELECT id,\n*` |
| `\t` kept | `SELECT id,\t*` |
| RETURNING list not cut | both RETURNING controls |

The `\n` plant was made stricter and the `\t` plant added after the first green run, so those
two were seen red by their broken guards, not on the old rules.

## Whole workspace at `14fb616`

Linux, uid 1000 in its own clone, with the ONNX Runtime from `scripts/fetch-ort.sh` and the
pinned model.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 424.183s] 3526 tests run: 3526 passed, 14 skipped
```

The commit went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync`
feature.

## Known limits, left as they are

- A RETURNING list still ends at the first quote that is not around a single name, so
  `concat!("... RETURNING", " *")` passes. This is from reading the code, not a planted line.
- Rust that calls `update` on a variable named exactly as a table, `x.update(work_nodes)`, is
  still flagged. Also from reading the code.
