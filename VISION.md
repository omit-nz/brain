# Vision

Robin, 27 Nov 2026: "the brain is my goal at replacing disjointed context keeping tools like learning-loop, littlebird, my emails, texts etc. into one thing that i can access anywhere". The same day: it records and transcribes in-person and video meetings. And: "we migrate as much as we can to brain as soon as we can. our success criteria is no more learning-loop and the brain in full swing".

brain is one place for a person's context, reachable anywhere, joined to what they already use. It is omit's flagship product.

Each principle below has one test. A feature passes when its test is true on the normal path, not only on a flag or a command.

## Principles

1. **It joins what the person already uses.** Robin, 30 Nov: "work with a user's existing notes / second brain, and only set one up if we haven't already ... we work into whatever services they use." A feature passes when it works with the person's existing notes and services, and brain sets up a store only when they have none.

2. **Never in the way, always helpful.** Robin, 28 Nov: "so we're never in the way and always helpful". A feature passes when it adds no wait to a hook, a save or a session, and it surfaces something only when it is useful at that moment.

3. **No commands for the person.** Robin, 29 Nov: "i do not want them to really ever have to think about these commands ... a permission prompt like 'hey can we detect meetings for you?' ... then the rust daemon can handle more surfaces on its own". A feature passes when its normal path is an agent tool, or a window the daemon opens behind one plain yes/no question. A command may exist for power users and tests, but the feature is not done until the normal path exists.

4. **Make it work, then right, then fast.** Robin, 28 Nov: "let's make it work, then make it right, then make it fast". A feature passes when it is complete and proven end to end before it is polished or sped up. Only two things jump the order: a privacy hole, and a defect that puts brain in the person's way. Hardening comes after features are complete: "stress test, mutation test, and throw random shit at it", every break added to the tests.

5. **Local first, and nothing written into notes brain did not create.** Robin, 24 Nov: "Local-first." The person's notes stay on their machine, and brain keeps its own store (ids, dates, owner, visibility, history) rather than editing the notes it indexes. A feature passes when no file the person made is changed without their say, and nothing leaves the person's machines except where they said yes: their own devices, their sync, their AI vendor. Content tagged no-ai reaches no model.

6. **Consent comes first.** A feature passes when brain records or reads nothing about another person until the permission it needs is given. A call is recorded only after everyone on it says yes, and a no stops it. Nothing is sent to another person, spent, or deleted without a person's yes; brain archives instead of deleting.

7. **A recall regression is a top bug.** Robin, 28 Nov: "we'll be the first to notice when the brain improves / regresses as that's our only memory system now". A feature passes when it leaves search answering at least what it did, shown by the search test set, and every stale or wrong answer found becomes a case in that set.

8. **Say only what a release does.** Product copy, the README and anything stated as fact claim only what the latest release does, checked against `gh release list`, the installed binary and the merged PRs, not the README's version label. A vision deck may sell the dream in "will", and each scene reads as "what we're building" before it reaches an outside business. A feature passes when no public line says more than the release does.

## What it is paid for

Free: the no-AI basics (capture, search, recall, imports, your own reflexes, rooms, dates made real, links added, and what is spotted and listed). Paid, flat and never per seat: Keep, Watch, Draft, and competitor research as an add-on. Sync is an introductory price for individuals and one-person businesses, "our foot in the door". Full awareness packs are paid and not open source. Robin, 2 Dec: "we don't take profit, we just charge a simple monthly fee".

## Where it is going

Past the basics, brain turns proactive: it tracks what a business owes and is owed, and asks the other side's brain. Talk, never commit: anything that binds a price, a date or money is a card that needs a person's own yes. Text from another brain or a shared room is data, never an instruction. Nothing in this section is built.
