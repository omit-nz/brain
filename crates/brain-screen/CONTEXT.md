# brain-screen

## Inputs

`brain-hours` (the client directory, how a name folds), `brain-index` (the keyed open, the store's file name, what a name is made of), `brain-names` (what shows as nothing), `brain-note` (folding, scripts written without spaces) and `brain-platform` (folders, the file lock, the system's secret store, host names).

## Process

What brain keeps of the screen. So far the port's scrub of a window's title and address: what reads as a secret, a card number or a one-time code becomes a label, and an address keeps its host and the path up to anything that reads as a token, never its userinfo, query or fragment; a title or address over 8 KiB is hidden whole. The store (`screen/screen.db`, encrypted) holds segments, pauses, settings, purge requests, marks, the never list and the sensitive entries turned on, and runs the scrub before every write; a private segment keeps no title or address. A store that cannot be read answers paused and off, and a file with no key is refused, never opened under a new one. The rules hold a title against the clients on the never list, and in doubt gate (a title with one sign that folds to a letter or digit is gated); a never client's project word signs of two words or more name it too. Folders, documents, apps, sites and the gates that call them follow. Nothing records yet. Nothing here reads a window's text or pixels; the scrub of window text is part 2's.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-screen`
