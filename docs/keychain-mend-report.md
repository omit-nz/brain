# Login keychain test guard: mend report

Done. The patch is on `fix/keychain-tests-ci-only` as one new commit, `519a599da16186a9e32a4476bcaf11491b17be65`, on top of `abd02ec85e`. No pull request was opened and nothing was forced.

The patch applied clean. The resulting `secret.rs` is blob `c076668e17`, the same one the patch names.

Everything ran on Linux. The Mac and Windows code was linted for those targets, not run, so the Mac side of the door (the skip line, the failed GitHub job, the refusal in `Scratch::new`) has not been seen to run. A macOS CI job will be the first to run it, and a hosted one still does not take the refusal in `Scratch::new` or a person's own Mac.

## Green

| Check | Result |
| --- | --- |
| `cargo nextest run -p brain-platform --locked` | 230 passed, 12 skipped (ignored tests) |
| `cargo nextest run -p brain-repo-rules --locked` | 200 passed, 1 skipped |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean, and again in the commit hook |
| `cargo clippy -p brain-platform --tests --locked --target aarch64-apple-darwin` | clean |
| `cargo clippy -p brain-platform --tests --locked --target x86_64-pc-windows-msvc` | clean |

cargo-nextest was 0.9.152, the version CI pins, built from crates.io.

## Red

Each was made in a separate worktree, one at a time. With `secret.rs` restored, the three guard tests passed again.

### a. The two match arms swapped

`the_door_opens_only_on_a_hosted_runner` failed, the other two passed:

```text
panicked at crates/brain-platform/tests/it/secret.rs:123:9:
assertion `left == right` failed: None, actions false:
  left: false
 right: true
```

`None` has no line to print, so the swapped arm printed `SKIPPED {test}`.

### b. A statement after the call in `released_keys_are_found`

The statement was `let _ = 1;`. `the_two_login_keychain_bodies_are_reached_only_through_the_door` failed, the other two passed:

```text
panicked at crates/brain-platform/tests/it/secret.rs:167:9:
assertion `left == right` failed: released_keys_are_found is more than the door
  left: "where_the_keychain_is_thrown_away(\"released_keys_are_found\",look_for_released_keys);let_=1;"
 right: "where_the_keychain_is_thrown_away(\"released_keys_are_found\",look_for_released_keys);"
```

### c. The new tests on the `abd02ec85e` copy

`the_two_login_keychain_bodies_are_reached_only_through_the_door` failed, the other two passed:

```text
panicked at crates/brain-platform/tests/it/secret.rs:161:9:
assertion `left == right` failed: released_keys_are_found is more than the door
  left: "//Afoldernoinstallhas,andthefirsteightbytesoftheSHA-256ofitspath.letmutdirs=..." (the whole old body, cut here)
 right: "where_the_keychain_is_thrown_away(\"released_keys_are_found\",look_for_released_keys);"
```

One more line had to change for this. The old `where_the_keychain_is_thrown_away` was compiled only on macOS and Windows, so with only the tests added the copy did not build on Linux (`E0425: cannot find function`). Its `#[cfg(any(target_os = "macos", windows))]` line was taken out. The source test does not read that line.

The door test passes on the old copy on Linux. Its new case, a GitHub job that does not name its runner, can fail there only on a Mac.
