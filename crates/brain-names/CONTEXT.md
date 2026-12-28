# brain-names

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-platform`.

## Process

The one name matcher: which lines of a text name an entry of a list. It folds both sides alike into one form (characters that do not show dropped, look-alikes made plain with signs that spell letters kept as signs, accents off Latin, Greek and Cyrillic letters and marks on no letter dropped, stroke letters, ligatures and sharp s made plain by the one table the people names use too, lower case). A text is read two ways and no more: as written, and with its escapes written out once, without NUL bytes or a UTF-16 byte order mark. Bytes that are not UTF-8 are read as Latin-1. A text over `MOST_BYTES` is an error, which a guard refuses on. It stops a name sent by accident, not one hidden on purpose: a name escaped twice over is not read. It walks one trie of every entry over the text, so no list is too long for it. A caller picks the edge: anywhere, or whole words. `records = true` entries are made here from values the caller reads, and `--allow` (`Allow`, `Judge`) matches once without the allowed names and once for each of them over content with only its own copies blanked. `load` reads the sources of `names.toml` (list files, and files at a git ref by the `git` program) and the lists of one call, each source into one matcher; `brain names check` (`brain`'s `names`, dispatched before the command line is parsed) and the room guard call it. `remember` keeps a keyed fingerprint of each configured value in `names-seen` in the data folder, and `compare` says which are gone; the file ends in a keyed hash of the rest, so one cut short is damaged, and a link there cannot be read. `brain`'s `names_seen` turns what `compare` says into a refusal and the daemon's yes/no window, and only `accept`, on a yes, forgets. The room guard (`brain`'s `room_guard`) calls it: `expand` reads the `*` of a list path, and `Listed` matches a `names_lists` file at whole words as 0.13.0 matched it (`legacy`) and by the rule above, so a post that release refused is still refused.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-names`
