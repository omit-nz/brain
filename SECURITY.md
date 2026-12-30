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

From the next release, `brain feed zernio connect` and `brain feed zernio pull` send your Zernio key and read requests to Zernio (`zernio.com` and `api.zernio.com`), only when you run them. Each request is a GET for your accounts, your posts or their numbers, with the key in its `Authorization` header; a redirect is not followed, so the key goes to no other host. Nothing else in brain starts a pull.

## What brain listens on

From the next release, the daemon listens on one port, on `127.0.0.1` alone, at a port the system picks: never on another address, so no other computer can reach it and no firewall rule opens it. A repository rule refuses any listener bound to anything but loopback. It serves brain's page, which shows brain's status once that view is built, and the one script that page loads, `session.js`, with no session; `/session`, which spends a launch code once for a session; and `/alive`, which answers a live session with its proof. Every other route needs a live session. A launch code is 32 random bytes, good once for a minute, and is made only over the private channel, the control endpoint: a socket only this user can open (a pipe on Windows). Asked to open a view, the endpoint writes the code into a launch file in the data folder that only this user can read, and the file goes once the code is used or a minute has passed; if the daemon stops before that, the code is dead at once and the file stays until the next daemon starts. When `brain open` runs at a terminal and the page does not load within a minute, it asks for a fresh code and prints the address holding it, at that terminal only. Sessions live in the daemon's memory and end when it stops.

Also from the next release, `brain remote on` listens on `127.0.0.1` alone for as long as you run it. Other computers reach it only through a tunnel you own and point at it.

## Not done yet

- Reproducible builds and a published SBOM (later).
- Signed installers for Windows (later).
- The local web host (from the next release): its request parser is capped and tested but not fuzzed; its Origin check is untried in any browser until a real browser test (Chrome and Edge) comes, and in Firefox and Safari after it; and its views have had no outside review.
- On Linux there is no package yet, so the first install trusts GitHub's HTTPS and the release's own `SHA256SUMS`; `docs/release.md` says exactly what that first install trusts.
