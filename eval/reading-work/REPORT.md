# Report: reading work test set

Built under `eval/reading-work/`. The repository had no place for evaluation data in the tree:
`scripts/` holds runners, and the search cases are private and kept outside it.

- Three made up weeks (coach, lawyer, shop owner), each with messages, mail, meeting notes, an AI
  chat and an answer key: 40 items, of which 3 are withdrawn, and 16 traps.
- `score.py`, standard library only, and `score.test.py`.
- `python3 -I eval/reading-work/score.test.py` passes, 11 tests.

Not done:

- The tests are not wired into CI. The step would be
  `- run: python3 -I eval/reading-work/score.test.py` beside the other script tests in
  `.github/workflows/ci.yml`.
- No reader has been run against the set.
- One author wrote the text and the keys, and nobody else has checked the keys' labels. Made up
  text cannot prove a reader works on real people.
