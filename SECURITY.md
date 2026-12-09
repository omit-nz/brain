# Security

## Reporting a problem

Use GitHub's private vulnerability reporting on this repository (Security, then Report a vulnerability). Please do not open a public issue for a security problem.

## How a release is protected

The answers below follow what NIST SP 800-218 v1.1 (the Secure Software Development Framework, final, February 2022) and the CISA secure software self-attestation form ask, as read on 25 November 2026. Each says what is done today and what is not done yet.

- Integrity of every update (PS.1.1, PS.2.1). Every release archive is signed with brain's release key (Ed25519, through zipsign), and an installed brain refuses an update whose signature does not verify against the key it was built with. A build without the key refuses to update at all. `docs/release.md` covers the key, its rotation and how a release is checked before it is published.
- Signing through an established certificate authority (PS.2.1). On macOS, from v0.2.0, `brain` and its runtime library are signed with an Apple Developer ID and notarised (the signer reads Robin Lange (team 5BCNYRT23U), the account omit releases under), the installer `brain.pkg` is signed with its Developer ID Installer identity, notarised and stapled, so Gatekeeper checks it before it runs, and an installed brain refuses an update unless Apple's signature names the same team. Windows gets an Authenticode-signed installer in a later phase.
- Information to check a release yourself (PS.2.1). `SHA256SUMS`, `release.json` and the attestation bundle ship with every release; `brain release-verify <archive>` checks an archive's release-key signature, and `pkgutil`, `spctl` and `gh attestation verify` check the rest. `docs/release.md` ("Checking a brain release yourself") gives the commands.
- Provenance (PS.3.2). Every archive, `brain.pkg` and the `.mcpb` get a build attestation through GitHub (Sigstore, SLSA Build Level 2), made by the release workflow on a GitHub-hosted runner and logged in Sigstore's public transparency log; the bundle is published beside each release as `brain-<version>.sigstore.json`.
- Builds run on GitHub-hosted runners only; a repository rule refuses a self-hosted runner, so a public pull request never runs on omit's own machines.

## What brain sends

omit looks at usage, never at notes. brain sends one report a day of counts of its own use, signed with a key made for each install, and never note text, titles, questions or paths. `docs/usage.md` lists every field; `brain usage off` stops it.

## WhatsApp

Off until you ask, and on macOS only. WhatsApp's terms bar unofficial apps like this one; the README says what that risks.

- brain reads and never sends: no message, reaction, read or played receipt, presence or typing state. What goes out is what the connection needs, such as acknowledgements, delivery receipts and key traffic. A test drives the client against a made-up WhatsApp and fails on anything outside a written list; nothing filters what goes out while brain runs.
- A linked daemon connects to WhatsApp's servers, to `web.whatsapp.com` for a version number, and to WhatsApp's media hosts for the audio of voice notes and any history too big to come over the link.
- A system window asks you before brain links, before it deletes what it had of a chat your AI tool held, before it deletes what it stored of your chats once WhatsApp is unlinked, and before a held chat is read again. `brain whatsapp hold` run on a command line deletes with no window, because brain cannot tell a command you type from one your AI tool runs, so an AI tool with shell access to your computer can delete that way.
- A hold deletes what brain wrote of a chat: its day notes, their copies in the archive and the `.brain-chat` file, and the folder only if nothing else is left in it. A file you put in the folder stays on disk, but everything in a held chat's folder is kept out of search, yours included, until you unhold the chat or move the file out; brain keeps the folder's name, the chat's, in `store.db` only, unless the hold's own purge removes the folder or finds it already gone while the chats folder (`whatsapp` in your save folder) stands: it stays when a file of yours kept the folder, and while the chat's delete waits for your yes or after a no. While your notes folder or its `whatsapp` folder cannot be seen (missing, or an unmounted drive's empty stand-in) the purge waits and does nothing, the queued paths with the chat's name in them stay in `store.db` too, and it finishes when the folder is back. An unhold does not drop it: it is then the ordinary record of the chat's folder. After brain's store is lost it knows only the `.brain-chat` file, so a hold then takes that file and not the notes beside it, which stay out of search while the chat is held. A hold, and a delete for everyone, also take out of what brain kept of past AI sessions each question and answer that quotes the chat's typed words exactly, once brain is running; a session that put them in other words, a message of under 12 characters, and the words of a voice note, a caption or an edited message's older text are not found, and until brain has taken them the words wait in its store.
- Holds are also kept in a file of their own, `whatsapp-holds`, beside brain's store and outside its daily copies, as keyed hashes only: no name, number or key. A store brought back from a copy, or started afresh, holds what the file says. Deleting the file as well, or brain's data folder, loses them.
- The link's keys are in brain's store, sealed with AES-256-GCM under a key in your Keychain. A second Keychain key is what brain hashes names and numbers under to match them with your holds. Messages, chat names and the names in your address book are not encrypted: they are plain text in the store and its daily copies, and messages and chat names are in your notes too.
- Chat notes are private and kept out of git. Each chat's folder has a `.brain-chat` file, which says whose it is only as a digest made with a key in your Keychain, so that brain finds the folder again if its store is lost. brain keeps no copy of a voice note's audio.
- `brain whatsapp unlink` signs brain out and deletes the link's keys and the Keychain key that sealed them. A window then asks whether to delete everything the store has of your chats, with the notes brain wrote and what past AI sessions quoted, and your AI tool cannot answer it; without a yes it all stays, plain text in the store and its daily copies. If the phone unlinked brain, nothing is asked and it all stays until you ask to unlink.

## Not done yet

- Reproducible builds and a published SBOM (later).
- Signed installers for Windows (later).
- On Linux there is no package yet, so the first install trusts GitHub's HTTPS and the release's own `SHA256SUMS`; `docs/release.md` says exactly what that first install trusts.
