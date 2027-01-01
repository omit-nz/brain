# Script plugins

Not in a release yet.

A script plugin is a small script brain runs for the person. It reads the new notes in the folders they allowed and adds steps to their work list. It cannot reach the network, their files or anything else.

It is two files in `plugins/<name>/` in brain's data folder. `<name>` is small letters, digits and dashes.

`plugin.toml` says what it may do. These are the only keys:

```toml
api = 1
name = "follow-ups"
reads = ["meetings"]
work = ["add"]
```

`reads` lists up to 10 folders of the notes, named from the top of the notes folder, never the whole of them, a private folder or the inbox. A private or inbox folder inside a listed one is left out. `work = ["add"]` lets it add steps.

`main.js` is an ES module that exports `run`. This one makes a step of each line in a meeting note that starts with "I will":

```js
export async function run(brain) {
  for (const note of await brain.newNotes("meetings"))
    for (const line of note.lines.filter((l) => l.startsWith("I will")))
      await brain.work.add({ title: line, ref: note.id + line });
}
```

`brain.newNotes(folder)` gives the notes that are new or changed since the last run that ended well: `{ id, path, title, lines, hash }`. A note kept from AI is never among them. One run hands over at most 4 MB of notes and leaves the rest for the next; a note larger than that, or of more than about 260,000 lines, is never given, and the run says how many.

`brain.work.add({ title, ref })` adds one step. Both are text. A `ref` that has added a step adds no other, so make it from the note's id and what the step is about. It gives the new step's id, or nothing where the ref was used.

A step is theirs once added: it stays if its note is later changed, removed or kept from AI.

A run has 10 seconds, 64 MB, at most 100 new steps and 500 characters a title. Past 100, `add` adds nothing and the run says more are waiting. There is no `import`, no `console` and no timer. A run that fails or has a step refused reads its notes again next time.

## Turning one on

1. Write the two files.
2. Call `plugin_turn_on`. A window on the person's screen says what the plugin reads and does, and asks them. Windows are macOS only for now.
3. Call `plugin_run` each time it should run. Nothing runs it on a timer.

The yes holds for the two files exactly as they were. Change either and it is off until `plugin_turn_on` asks them again. `plugin_remove` takes back the yes and moves the folder to `plugins-removed/`.
