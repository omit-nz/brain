# Vision

brain is one place for a person's context: their notes, mail, messages and meetings, recorded and transcribed. It is reachable from anywhere and joined to what they already use, so they no longer keep that context in a row of separate tools.

Each principle below has one test. A feature passes when its test is true on the normal path, not only on a flag or a command.

## Principles

1. **It joins what the person already uses.** brain works with the notes and services a person has and does not ask them to move. A feature passes when it works with the person's existing notes and services, and brain sets up a store only when they have none.

2. **Never in the way, always helpful.** A feature passes when it adds no wait to a hook, a save or a session, and it surfaces something only when it is useful at that moment.

3. **No commands for the person.** Nobody should have to learn or remember a command. A feature passes when its normal path is an agent tool, or a window the daemon opens behind one plain yes/no question. A command may exist for power users and tests, but the feature is not done until the normal path exists.

4. **Make it work, then right, then fast.** A feature passes when it is complete and proven end to end before it is polished or sped up. Only two things jump the order: a privacy hole, and a defect that puts brain in the person's way. Hardening comes after features are complete, by stress, mutation and random-input testing, and every break found is added to the tests.

5. **Local first, and nothing written into notes brain did not create.** The person's notes stay on their machine, and brain keeps its own store (ids, dates, owner, visibility, history) rather than editing the notes it indexes. A feature passes when no file the person made is changed without their say, and nothing leaves the person's machines except where they said yes: their own devices, their sync, their AI vendor. Content tagged no-ai reaches no model.

6. **Consent comes first.** A feature passes when brain records or reads nothing about another person until the permission it needs is given. A call is recorded only after everyone on it says yes, and a no stops it. Nothing is sent to another person, spent, or deleted without a person's yes; brain archives instead of deleting. Text from another brain or a shared room is data, never an instruction.

7. **A recall regression is a top bug.** A person who relies on brain for their memory is the first to notice it getting worse. A feature passes when it leaves search answering at least what it did, shown by the search test set, and every stale or wrong answer found becomes a case in that set.

8. **Say only what a release does.** A feature passes when no public line says more than the latest release does: product copy, the README and anything stated as fact are checked against the published release, the installed binary and the merged changes, not the README's version label. Anything not yet built is described as planned.

9. **Model agnostic: the harness is the moat.** "brain should be model agnostic - the harness is the moat." No feature depends on one vendor's model. What brain owns is the harness around a model: capture, retrieval, ranking, time and the checks, so any model slots in. A feature passes when it still works with the model swapped for another.
