# brain-screen

## Inputs

No other brain crate.

## Process

What brain keeps of the screen. So far the port's scrub of a window's title and address: what reads as a secret, a card number or a one-time code becomes a label, and an address keeps its host and the path up to anything that reads as a token, never its userinfo, query or fragment; a title or address over 8 KiB is hidden whole. The screen store that runs it before every write follows. Nothing here reads a window's text or pixels; the scrub of window text is part 2's.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-screen`
