# Secret guard: keep a pasted secret out of an AI chat

Date: 2026-12-22. Status: design, built in #423.

## Goal

A person who pastes a secret into an AI app has it taken out before the prompt is sent, where the app allows that. Where it does not, brain says so. brain stores no secret it can recognise. Every check runs on the person's computer and nothing is sent anywhere. The best outcome is still that nobody ever needs to paste a kit.

## Vision

- 2, never in the way: the check is a few patterns in process, and a false alarm costs one repeat.
- 3, no commands: the guard is on once the app is connected, and replacing a kit is a request in chat followed by windows.
- 4, order: this is a privacy hole, so it may jump the order.
- 5, local first: all checks are local, and no file the person made is edited.
- 8, say only what a release does: an app with no working guard is named as unguarded.
- 9, model agnostic: one detector, with a thin adapter per app.
- Bent: 2, slightly. A stopped prompt is in the way on purpose.

## Container check

The existing container is brain's detector and brain's prompt hook, and both stay. A mod is added because a command hook cannot change the text or refill the box. No cache, daemon or protocol is added.

## 1. What each app allows

| App | Can change the text | Can stop it | What brain does | Evidence |
|---|---|---|---|---|
| Claude Code (terminal, Desktop Code tab, VS Code panel) | Yes, with a mod (2.1.287 or later) | Yes | Mod: stop, then refill the box with the secret taken out. One Enter sends. | Measured on 2.1.354 in the terminal; other two from docs |
| Claude Code, mods off or older | No | Yes, command hook | Stop. Clean text goes to the clipboard. | Measured on 2.1.354 |
| Codex CLI and app | No | Yes, command hook the person trusts | Stop. Clean text goes to the clipboard. | Docs and 0.179.0 source. Not measured. |
| Gemini CLI | No | Yes, `BeforeAgent` deny | Same. brain installs no Gemini hook today, so this is new. | Docs only. Not measured. |
| Antigravity | No | Not shown. `PreInvocation` can end the turn, after the message is already in the conversation. | No guard claimed until measured. | Docs only |
| Claude Desktop chat, claude.ai, ChatGPT, phone apps | No prompt hook | No | No prompt guard. See Layers. | brain reaches these only as tools |
| Cowork | Unclear | Unclear | No guard claimed. Reports say plugin hooks miss messages before the first tool call. | Third party reports only |

### Claude Code, measured

Fake key, isolated config, a local listener in place of the API.

- A blocked prompt (command hook) made no request at all. A harmless control prompt did.
- Nothing reached prompt history, the transcript or the paste cache, typed or pasted. The docs say it can, so treat this as true of 2.1.354 only and keep it as a release check.
- A blocked or dropped prompt returns to the input box with the secret still in it. `suppressOriginalPrompt` keeps it out of the block message.
- Mod, `prompt.submit` returns `drop`: filling the box before returning leaves the original text under the clean copy. Filling 500 ms after returning leaves only the clean text.
- Mod, rewrite with `next({...e, text})`: the request and history held only the clean text.
- A mod runs before command hooks. After a drop they do not run; after a rewrite they see the clean text. So other plugins' prompt hooks do not get the secret.

### The mod

`guard.js` sits in the plugin `brain connect claude-code` already writes, named under `modules` beside the existing `hooks` in `hooks.json`.

1. `prompt.submit` passes `e.text` on stdin (never as an argument) to `brain hook guard`.
2. Nothing found: `next(e)`.
3. Typed by the person: `drop` with a message that says only that it was stopped and nothing was sent, then wait until the box holds the dropped text and replace it with the clean text. Say afterwards which happened: the clean text is in the box, or the person must delete the text there.
4. Not typed (another session, a scheduled prompt): rewrite, never fill their box.
5. The check fails or times out: let the prompt through, as brain's hooks do. One exception: the mod itself holds the marker pattern of section 2 and stops those without the binary. The two share test vectors. The check always answers, so silence counts as failed.

The alternative to step 3 is to rewrite and send with no keypress. It is not chosen: the person should see what was taken out before anything goes, and a false alarm then sends nothing.

### The command hook (backstop and other apps)

`brain hook prompt`, already installed for Claude Code and Codex, runs the guard first, before any reflex records the prompt. On a hit it returns `decision: block` (Claude Code also gets `suppressOriginalPrompt`), puts the clean text on the clipboard and says: "Clear the box, paste, press Enter." This also replaces a secret that was on the clipboard. It stays inside the 250 ms budget with no daemon and no network.

Codex writes prompt history when the person submits, before the hook answers (source, `input_submission.rs`). The message says that the text is still in Codex's history on this computer. brain does not edit that file.

### Sending a false alarm anyway

A prompt that begins `send anyway:` is let through, prefix and all. Stopping it is the default and nothing is remembered: repeating the same prompt stops it again, so doing what the message says can never send the secret. A kit, invite or ticket that carries its marker is never let through.

## 2. What is caught

One detector in `brain-note`, extending `SECRETS` and `holds_secret`. It gains a function that returns the spans to replace with `[secret removed]` and their kinds. A name and value split over lines fires `holds_secret` with no span to place; like every name and value match it is left out of storage and not stopped at send.

### brain's own, exact

| Secret | Marker | Without the marker |
|---|---|---|
| Recovery kit | `brain-kit1:` | 12 or more dashed base32 groups of four |
| Invite | `brain-invite1:` (replaces `brain1-`) | `brain1-` and hex |
| Ticket | `brain-ticket1:` | 32 base64url characters, a dot, 86 more |

Every form a person can copy, save or print starts with the marker. Parsers strip it before decoding (the kit reader turns `1` into `I`) and accept a kit typed without it. It is outside what is signed or hashed. The sync plan was asked on 22 December to carry these into its kit page. The formats are unreleased, so nothing old needs migrating.

A kit copied in part, under 12 groups and with no marker, passes.

### Common keys and cards

- brain's current fixed shapes, private keys, passwords in addresses and bearer tokens.
- A short list of fixed-prefix rules brain lacks, from the gitleaks default rules that CI already runs (v8.28.0): SendGrid, Shopify, PyPI, DigitalOcean, Linear and Postman. Google OAuth client secrets (`GOCSPX-`), which gitleaks has no rule for. Each with a test. No gitleaks binary ships.
- Card numbers: 13 to 19 digits, a known issuer range and a passing Luhn check. New.

### Two levels

- Stop at send: brain's three, fixed shapes, private keys, cards.
- Leave out of storage only: a name given a value (`password: ...`), today's rule. It is too loose to interrupt someone for.

### False alarms, measured

44,634 distinct prompts typed or pasted into Claude Code on one developer's Mac, 6.6 MB. Counts only. Hits were not inspected, so real secrets are among them and each rate is an upper bound.

| Rule | Prompts hit | Rate |
|---|---|---|
| Current fixed shapes, bearer and address passwords | 20 | 0.045% |
| Name and value only (not stopped at send) | 76 | 0.17% |
| Card, issuer and Luhn | 0 | 0% |
| Card, Luhn alone (rejected) | 12 | 0.027% |
| Kit groups | 0 | 0% |

gitleaks default 8.30.1 on the same text gave 42 findings, 32 from its generic key rule, so that rule is not ported. The ported rules and the marker-less ticket and invite shapes need the same measurement before they ship. One developer's prompts are not everyone's.

## 3. What is already saved

Today:

| Store | What happens to a pasted secret |
|---|---|
| Past sessions (`brain.db`, `cache.db`) | A turn `holds_secret` matches is left out. A kit, invite or ticket matches nothing, so it is kept up to 90 days by default and can be searched. |
| Traces (`traces.db`) | Scrubbed by `omit-agent-trace`, which does not know brain's shapes. 30 days. |
| Questions in tool calls and the gap log | Kept as asked. |
| `capture`, `correct`, room posts | No check found. |
| The person's notes | Indexed as written. Memory copies that match get a stub. |

Change:

- Past sessions: extending `holds_secret` covers new reading, and the existing scrub on a version change drops stored rows that now match (`secure_delete` is on, the log is truncated). Turns are dropped whole, as now. The scrub keeps the kind and date of what it dropped, never the text, for the leak notice.
- Traces and the gap log: brain masks with its own detector before it hands text over, and on upgrade purges runs holding the new shapes.
- `capture`, `correct` and room posts refuse text with a send-level hit and say why. This is the only help in apps with no hook, and it comes after the model has seen the text.
- Notes: never edited. A send-level hit is masked in what brain returns, and `brain status` names the file.
- The AI app's own session files are not brain's to change.

## 4. After a real one is pasted

The message depends on whether it left the computer.

Stopped:

> brain took your recovery kit out before it was sent. Press Enter to send the rest.

Already sent (found in a past session on upgrade, refused by a tool, or in an app with no guard), shown once at session start and in `due`:

> Your recovery kit was pasted into a chat on 22 December, so the AI service has it. Replace it now: ask brain to "make a new recovery kit".

| Kind | What to tell them |
|---|---|
| Recovery kit | Make a new one. |
| Invite | Approve no computer you do not know. Both codes are still needed to join. |
| Ticket | It cannot be revoked today and works until it expires. Tell whoever runs your relay. |
| API key or token | Revoke it where it was made and create a new one. |
| Card | Ring your bank and have it replaced. |
| Password | Change it, and anywhere else you used it. |

The message never repeats the secret.

### A replaceable kit

The sync design already has `ReplaceRecovery` and runs it when an owner is removed. It needs two authorities. A person needs it on its own: a `new_kit` action that shows the new kit, takes the old kit typed in a brain window (or a second owner's yes), commits `ReplaceRecovery` and then rotates the folder keys.

Limits to state in `docs/limits.md`: what a thief fetched before the replacement stays fetched; the relay ticket inside the old kit is not revoked; a team with one owner who has lost the old kit cannot replace it.

This action belongs to the sync plan. This spec sets the need, not the task.

## Layers

The prompt guard is one layer and covers some apps. These are the others, judged on 22 December 2026. None of them stops a paste into a phone app.

| Layer | Stops | Misses | Cost to the person | Already exists | Verdict |
|---|---|---|---|---|---|
| A. brain never shows its secrets as text to copy | A kit reaching the clipboard at all | A kit typed out, photographed, or pasted from the file they saved it to. Invites and tickets, which are made to be sent. | None, or less than today | Saving to a file or password manager | Do it, in the sync plan's kit page |
| B. Prompt guard (sections 1 and 2) | Send-level secrets in Claude Code, Codex and Gemini CLI | Every app with no hook | One repeat on a false alarm | brain's hooks and detector | First slice: Claude Code |
| C. Leak notice | Nothing. It shortens how long a leaked secret stays good. | Chats brain never sees | None | Past-session reading and export import | Second |
| D. Mac clipboard watch | A paste into any Mac app or site, if it acts before the paste | Typing, drag and drop, file upload, phones, a fast paste | A system permission to read everything they copy; their clipboard changes under them | Small tools, none ready | Third, after a probe |
| E. Browser extension | A paste or send on claude.ai and ChatGPT | Desktop and phone apps, typing outside the page | Installing something that can read their chats | Several open source ones | Do not build yet |

### A. brain's secrets

The kit goes to a file or password manager without appearing as selectable text, and is typed back only in brain's window. Where brain must put a secret on the clipboard (an invite), it marks it `org.nspasteboard.ConcealedType` so clipboard managers that honour the convention skip it, writes it for this Mac only so it does not reach a phone by Universal Clipboard, and clears it after 90 seconds if nothing else has been copied since (1Password's default). Marking and clearing are writes; that they raise no prompt is inferred, not tested.

### C. Leak notice

brain already sees past Claude Code, Codex and Antigravity sessions, and the ChatGPT, Claude and Gemini exports a person imports. Both already leave out text that looks like a key, and the import lists what it left out. The change: on a send-level hit, record the kind, the app and the date (never the text), and show section 4's "already sent" message at session start and in `due`, with the one step that replaces the secret. It does not see live claude.ai or ChatGPT chats. An export is something the person has to ask for and import, so for phone and web chats this can be weeks late.

### D. Clipboard watch

- Apple says macOS will alert the person when an app reads the general pasteboard without a paste action. The controls shipped in macOS 15.4 under Privacy & Security, Paste from Other Apps. Whether the alert is on by default in 26 or 27 is not confirmed, so build as if it is.
- The calls that raise no alert (`detectPatterns`, `detectMetadata`) know addresses, numbers and the like, not secrets. brain would have to read the text, which in practice means asking for "always allow".
- Clearing or replacing needs no read, but clearing blind destroys harmless text.
- If built: act on brain's own markers at once; act on common keys only while a chat app is in front, since developers copy keys into terminals all day; say what was done.
- Telling which website is in front needs more than the app name that brain's screen probe reads.
- Probe, 22 December, macOS 27.0.1, a throwaway app that read no clipboard content: a new app reports `accessBehavior` always allow as shipped, and default (would ask) with Apple's preview setting turned on for it. So the alert appears to be off on this version; no read has confirmed that. The app could also tell which app was in front with no permission.
- Still to run, with the person at the Mac: the reads themselves, any dialog and how often, whether the concealed mark shows without a read, and clearing only while a chat app is in front.

### E. Browser extension

Secret Sanitizer, BeforeYouPaste, AirLock and Privacy Guardrail are open source and say they detect in the browser; none knows brain's markers, none was tested or read, and none covers Safari. Extensions that harvest AI chats have reached hundreds of thousands of installs, so brain names none until a pinned version's source has been read. That reading comes before any decision to build one.

### On a phone

Nothing brain can ship stops a paste into the ChatGPT or Claude app. iOS does not let a background app read the clipboard. A third party keyboard, or an Android accessibility service, could catch some, and asks far more trust than the risk earns. What helps: A keeps brain's secrets off the phone, and C finds a leak later, only through an imported export.

### Order

1. B for Claude Code through the command hook, proposed by Tuesday 29 December. The mod and its refill follow as their own plan, once the refill has been measured in the terminal, the Desktop Code tab and VS Code.
2. C, proposed by Thursday 7 January 2027: no permission, no new surface, and it is the only layer that reaches phone and web chats at all.
3. D if the probe shows a prompt a person would accept. The probe runs now; the order of C and D is set on its result.

A travels with the sync plan's kit page. The build dates are proposals until a build slot is given.

## Not covered

Files the model reads, tool output, images, attachments and files named with `@`. A secret written in prose with no known shape. Cloud sessions, unless the plugin reaches them.

## Not measured, so first in the plan

1. Codex: does a blocked prompt stay in the input box, and what reaches disk.
2. Gemini CLI: the same, and that `deny` sends nothing.
3. Antigravity: whether an ended turn's message goes out with the next one.
4. Claude Code: the refill in the Desktop Code tab and VS Code, with a long collapsed paste, and what Claude Code older than 2.1.287 does with `modules`.

## Done when

- A fake of each send-level kind, typed and pasted into Claude Code, is out of the request a local listener records, and out of history, transcript, traces, `brain.db` and `cache.db`.
- The same with mods off, through the command hook.
- A store seeded with a fake kit before the upgrade holds none after it.
- A harmless corpus passes unchanged, and the false alarm table is redone with the shipped rules.
- `brain status` says, per connected app, whether pasted secrets are guarded.
- All fixtures are made up and built at run time, so CI's gitleaks job stays clean.

## Rulings

Robin, 22 December, relayed by ea at 16:31:

- `password: something` is kept out of storage only, not stopped at send.
- `send anyway:` at the start of a prompt lets a false alarm through.
- The first slice stops the prompt and puts the clean text on the clipboard. The one Enter refill is its own plan.

Not put to Robin, taken on the lean: traces, the gap log, `capture` and room posts can still store a secret until a second plan lands. ea tells Robin.

Still open, for the refill plan: hold and show the clean text, or send it with no keypress.

For the refill plan: a script in `plugin/` breaks the repo rule `the_plugin_is_a_thin_door`, and the mod's own marker pattern is a second detector against section 2's one. That plan settles both.
