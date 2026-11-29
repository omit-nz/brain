---
description: Set brain up on this computer, or change how it is set up
argument-hint: "[auto|guided]"
---

Set brain up with the person. $ARGUMENTS

1. Call brain's `setup` tool and read what it says.
2. Pick the mode. If they named auto or guided above, use it. If brain is already set up, use guided. Otherwise ask: auto (recommended) takes brain's defaults, guided asks about each choice. When you ask this, say what auto does with memory and past sessions, in the words of step 4, and offer going without reading past sessions; their answer then settles step 4.
3. For guided, ask in chat, one at a time: their name, the folder their notes go in (a full path), whether brain keeps copies of Claude Code's auto-memory, whether the day's usage counts go to omit, and whether brain reads their past Claude Code sessions, and how many days until a note is checked again (90 unless they say). Say with that last one that a turn that looks like it holds a key is left out, but the check is best effort. If they want sessions read, ask how many days to keep (90 unless they say), which project folders to leave out, and whether to read what agents said too, giving the count of agent files that `'{{brain}}' transcripts status` prints. Where they have no preference, do not pass that flag, and brain keeps what is there or its default. A no is an answer, not a missing preference: pass `--memory off`, `--usage off` or `--sessions off` for it.
4. In auto, ask before you run anything, then end your turn: say that unless they have said no, brain keeps private copies of Claude Code's auto-memory, and reads their past Claude Code sessions on this computer as soon as setup finishes; `brain transcripts off` stops the reading, and the check that leaves keys out is best effort. Ask: go, or go without reading past sessions? Run nothing until they answer, even if they asked not to be asked. Going without means adding `--sessions off`. Skip this only if they have already answered about sessions.
5. Run one command, and let them approve it: `'{{brain}}' setup --auto`, adding `--me '<name>'`, `--vault '<full path>'`, `--memory on|off`, `--usage on|off`, `--sessions on|off`, `--session-days <n>`, `--leave-out '<folder>'` (once for each), `--review-days <n>` and `--agent-sessions on|off` only for what they answered or asked for. Keep each answer inside single quotes, writing a `'` in it as `'\''`. It asks nothing itself. If it says it needs their name, ask for it and run it again with `--me`.
   If they ask not to be reminded instead, run `'{{brain}}' setup reminders off`.
6. Tell them what brain said it did. If brain was not set up before this and setup ran, then start the guided first run: call brain's `tutorial` tool with step 1 and do what it says. They can stop whenever they like.
