# Hours: a sign by app

Status: built, not released. 7 December 2026. Amends `docs/omit/specs/2026-12-07-brain-hours-design.md` sections 3 and 4, against brain `origin/main` at `e478b22`.

## Why

Some apps' time is one person's or one client's whatever is in their windows: a chat app, a game, a file browser. Signs today are `repo`, `url`, `word` and `branch`, so time in such an app is unassigned unless its window title names someone. Measured on six weeks of one person's screen time in a scratch store: once their work was signed, the apps they named as personal held over a fifth of what was left unknown, and no sign could claim them.

## What changes

- `project_signs.kind` takes `app`, whose value is an app's bundle id (`com.example.chat`), matched whole, ignoring ASCII case.
- A new rule, **app**, decides last, after title words: a segment's bundle id against `app` signs. When the signs that match name more than one client, it does not decide, like every other rule.
- The app rule never places a terminal or an editor. Their time is placed only by the rules before it (a line, the repository or branch typed into, the page, the title's words), whatever app it is.
- A private segment is still not counted.
- `brain clients sign <project> app <bundle id>` and the `clients` agent tool's sign take it. The rule is stored as `app` on the span.

The hours store keeps a bundle id only as a sign the person or their agent chose, as it keeps a `url` sign's host. It keeps no app name from the capture.

`hours.db` has not been released, so `app` goes into its first migration's check.

## Vision

- It joins what the person already uses (1): the bundle id is what the capture already records; nothing new is captured.
- Never in the way (2): one comparison per segment, in the pass that already runs.
- No commands for the person (3): the `clients` agent tool takes the sign; the command is for power users and tests.
- Local first (5): a sign is kept in `hours.db` on the machine; nothing is sent anywhere.
- Say only what a release does (8): `docs/commands.md` already says the clients commands are planned for the next release.

## Tests

- A segment of an app with an `app` sign is placed by the app rule, and a title naming another client wins over it.
- A terminal and an editor of a signed app stay unassigned with nothing typed and no title naming a client.
- Two clients signing the same app decide nothing.
- The case of a bundle id does not matter.
- `brain clients sign` takes `app` and refuses a kind it does not know, as before.
