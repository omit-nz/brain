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

`reads` lists folders of the notes, never the whole of them, a private folder or the inbox. `work = ["add"]` lets it add steps.

`main.js` is an ES module that exports `run`. This one makes a step of each line in a meeting note that starts with "I will":

```js
export async function run(brain) {
  for (const note of await brain.newNotes("meetings"))
    for (const line of note.lines.filter((l) => l.startsWith("I will")))
      await brain.work.add({ title: line, ref: note.id + line });
}
```

`brain.newNotes(folder)` gives the notes that are new or changed since the last run that ended well: `{ id, path, title, lines, hash }`. A note kept from AI is never among them.

`brain.work.add({ title, ref })` adds one step. A `ref` that has added a step adds no other, so make it from the note's id and what the step is about. It gives the new step's id, or nothing where the ref was used.

A run has 10 seconds, 64 MB, at most 100 new steps and 500 characters a title. There is no `import`, no `console` and no timer. A run that fails or has a step refused reads its notes again next time.

## Turning one on

1. Write the two files.
2. Call `plugin_turn_on`. A window on the person's screen says what the plugin reads and does, and asks them. Windows are macOS only for now.
3. Call `plugin_run` each time it should run. Nothing runs it on a timer.

The yes holds for the two files exactly as they were. Change either and they are asked again. `plugin_remove` takes back the yes and moves the folder to `plugins-removed/`.
