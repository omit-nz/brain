# Reading work out of everyday text

A made up test set for a reader that picks orders, promises and agreed work out of what people
write. Three people who write no code, each with one week in March 2027: a coach (`coach/`), a
lawyer (`lawyer/`) and a shop owner (`shop-owner/`). Every name is invented.

**Made up text cannot prove a reader works on real people.** One author wrote both the text and the
keys, so the phrasing is tidier and more regular than real messages. A good score here can catch a
reader that is biased towards the way developers write, and nothing more. Any claim about real
people needs real text, with its writer's yes, read on their own machine.

## What is in it

Each folder holds team or shop messages, mail, meeting notes, a chat with an AI assistant and
`key.json`. Give a reader the `.txt` files only. A blank line separates one message or note from
the next.

A key item has:

- `kind`: `order` (someone asked or told the owner to do it), `promise` (the owner offered it
  unasked) or `agreed` (settled between people in talk or in a meeting).
- `owner`: who owes it, by first name or surname as the text has it, or `assistant`.
- `due`: a date, `null` when none was said, or `{"from", "to"}` for a date said loosely.
- `state` at the end of the week: `open`, `done` or `withdrawn`.
- `quotes`: the exact words it rests on, each with its file.

`traps` are words a reader must not turn into work. The hard cases are tagged in `cases`:
`maybe`, `joke`, `done_in_talk`, `taken_back`, `twice`, `loose_date` and `gives_orders`.

## Scoring

    python3 -I eval/reading-work/score.py found.json

`found.json` is a list of what a reader found:

    [{"source": "coach/mail.txt", "quote": "Please have Juno at the courts",
      "kind": "order", "owner": "Bram", "due": "2027-03-13", "state": "open"}]

It exits 0 with nothing missed or wrong, 1 otherwise, and 2 when the key or the input is bad.

- A found item matches a key item when its quote is in the named file, stays inside one message
  and holds at least half of one of the key item's quotes. Each key item is matched once.
- **Missed**: an `open` or `done` key item with no match. A withdrawn one may be left out.
- **Wrong**: words not in the source, a quote running past one message, a trap, something not in
  the key, the same item said again, or a match with the wrong kind, owner, due date or state.
- A loose date takes any day in its range. `null` is wrong there.

The kind of an item is the least certain label. Read the reasons before comparing two readers on
the count alone.

## Tests

    python3 -I eval/reading-work/score.test.py

They check that every quoted phrase in every key is in its source exactly once, and that the scorer
fails on a planted miss and a planted wrong item.
