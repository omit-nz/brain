# Walk guide: needs in brain

Spec: `docs/omit/specs/2026-12-06-needs-in-brain-design.md`. About 10 minutes. Nothing is built; you are checking the shape and making three calls.

1. Why it failed (spec "Why"). Of 72 items, 0 carried a check and 8 had no time. Does the cause match what you saw: a list nobody closes and a pane you do not open?
2. What a need is (spec "What a need is"). A file brain makes in `needs/`, with an end day. Nothing can be written without one, so the list empties by itself. Is that the behaviour you want, including that an unanswered need expires after 7 days?
3. Where you see it (spec "The tool", "One ask at a time"). Ask Claude "what needs me?" and get the top one in full plus a count; say "next" for the following one. Is one at a time right?
4. Who closes it (spec "The checks"). brain closes by end day or by a file appearing. The session you answer in closes the rest. A PR check stays with the omit sweep, which must re-assert or the need expires. Is that split acceptable?
5. The model step. Not in the first build.

Your calls (each has a recommendation in the spec, under "Calls for Robin"):

- Reflex now, or after a week of real counts? Recommend after.
- Default end 7 days, at most 30? Recommend yes.
- Only asks of you move out of the chief's pending list; its own watches stay? Recommend yes.
