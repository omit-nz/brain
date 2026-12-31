# Coding standards

Rules a test cannot hold. What a test can hold lives in `crates/brain-repo-rules`.

- **Consent before a command is a question that ends the turn.** A plugin command file that needs a person to hear something before a command runs asks them and stops. A sentence the model is trusted to pass on is not consent. The live check measures what the person is told before they approve, over several runs.
- **A config or state change is safe while the last released daemon still runs.** A change that gives a new meaning or a new default to anything an older process rereads (`config.toml`, the ledger, the index's meta) says what the last released binary does with it, shown by a test or a recorded run against that release: it cannot see it (a new name), or it refuses it.
- **A derived copy names every later change of its source.** A change that writes a copy, stub or trace of a source lists what happens when the source is edited, removed, returned or moved, and when the person edits the copy, archive and trace purges included, with a test or a ruling for each.

## Working here

- **Care about the codebase.** Leave it better than you found it.
- `scripts/test.sh` runs the tests of the checkout it is in.
- No test and no live check starts brain in your own home folder. A test starts it with `confined` (`crates/brain/tests/it/main.rs`), a live check through `scripts/throwaway.py`, and each refuses unless brain's home, store and client config are inside the system's temporary folder, and says what to set.
- `git config core.hooksPath .githooks`, once in a clone, checks format and lint before a commit.
