# brain-serve

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-note`, `brain-platform`, `brain-release`.

## Process

A verified release is cut into one Markdown file a passage and indexed in a folder of its own (`Built`), and a question is answered by `brain_index`'s search over that folder with the cross-encoder judging; `brain-serve` holds no ranking. The passage a hit names is read from the release's own cut, never from the index, so an answer is word for word from one release. A question over 120 tokens or a limit outside 1 to 10 is refused here, so every door refuses alike. The process below is shared with other crates.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-serve`
