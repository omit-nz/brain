---
description: Set brain up on this computer, or change how it is set up
argument-hint: "[auto|guided]"
---

Set brain up with the person. $ARGUMENTS

1. Call brain's `setup` tool and read what it says.
2. Pick the mode. If they named auto or guided above, use it. If brain is already set up, use guided. Otherwise ask: auto (recommended) takes brain's defaults, guided asks about each choice.
3. For guided, ask in chat, one at a time: their name, the folder their notes go in (a full path), whether brain keeps copies of Claude Code's auto-memory, and whether the day's usage counts go to omit. Where they have no preference, do not pass that flag, and brain keeps what is there or its default. A no is an answer, not a missing preference: pass `--memory off` or `--usage off` for it.
4. Run one command, and let them approve it: `'{{brain}}' setup --auto`, adding `--me '<name>'`, `--vault '<full path>'`, `--memory on|off` and `--usage on|off` only for what they answered or asked for. Keep each answer inside single quotes, writing a `'` in it as `'\''`. It asks nothing itself. Before they approve it, tell them that unless they have said no, it keeps private copies of Claude Code's auto-memory. If it says it needs their name, ask for it and run it again with `--me`.
   If they ask not to be reminded instead, run `'{{brain}}' setup reminders off`.
5. Tell them what brain said it did.
