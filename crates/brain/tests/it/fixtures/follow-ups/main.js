export async function run(brain) {
  for (const note of await brain.newNotes("meetings"))
    for (const line of note.lines.filter((l) => l.startsWith("I will")))
      await brain.work.add({ title: line, ref: note.id + line });
}
