# Paid parts: how a paying customer gets them, keeps them current and loses them

Status: design, 8 Dec 2026. Nothing here is built. Written against `origin/main` at `6e2f813`. One spec review, folded.

## Why

Robin, 8 Dec 18:59: "we need to figure out a way to do the distribution for the paid parts of the brain in a way that's scalable and not a pain in our ass".

brain is open source and stays so. omit is paid for setup, upkeep and the update channel. Some parts are paid and closed: the full awareness packs, and the omit plugin a client runs in their own Claude Code. Today there is no way to get those onto a customer's machine without a person doing it, and the omit plugin installs only with a GitHub token for omit's private repository. That does not scale past a handful of customers, and a token on a client's machine is a key to omit's source.

## Vision

The numbers are the principles of `VISION.md`.

- **1, joins what they use.** Paid parts arrive inside the brain they already run, and the plugin lands in the Claude Code they already use. Nothing new to install.
- **2, never in the way.** Fetching rides brain's existing daily update check. Every request to omit runs in the daemon, off any hook or session, with a timeout. A failed fetch leaves what is installed running.
- **3, no commands for the person.** The normal path is their AI's tool or brain's setup offering it, then one plain question in a window, "Turn on omit's paid parts on this Mac? You'll sign in once.", then a sign-in page. After that, nothing.
- **5, local first.** Nothing about notes leaves the machine. What a machine sends is listed under What leaves, below, and added to `docs/usage.md`.
- **8, say only what a release does.** This is designed and not built.
- **9, model agnostic.** A pack is content brain holds, not a model's feature; which surfaces show it is the pack design's (checked-notes: hooks first). Only the omit plugin is Claude Code's, because it is a Claude Code plugin.
- Robin, 8 Dec: events, never watchers. Payment state reaches omit by Stripe's webhooks. A machine learns it at the update check it already makes and when a part is first wanted; nothing polls for entitlement on a timer of its own.
- **Bent:** none. Principle 6's "archives instead of deleting" is about the person's data; a removed paid part is omit's content, and nothing of the person's is removed (Lapse, below).

## What this design is held to

- brain is open source, company layer included (Robin, 24 Nov). The daemon's code stays public.
- Full awareness packs are paid and not open source (Robin, 27 Nov). Levels are flat, never per seat.
- brain is local first. omit holds no copy of notes.
- An unapproved later-work doc in omit's private repository (`docs/superpowers/specs/2026-11-27-omit-brain-later.md`, branch `worktree-brain-amendment-spec`, line 120) sketched this: "packs are signed content with a download of their own that checks the customer is paying, they update without a new release, and they never ship in a public one." This design makes that buildable. It does not take up the same line's level check on open operations (Not goals).
- omit's client kit spec (8 Dec, a draft) recommends pinned tarballs over a registry because a registry puts omit's token in a client's hands. The same reason rules tokens out here.

## Done means

1. A customer whose payment is current turns paid parts on once per machine, and from then on gets every paid part their plan includes, kept current, with no other step by them, by Robin or by a lane.
2. A new customer costs omit no hand work beyond billing them with omit's brain price.
3. Every paid part is signed by omit before it leaves omit, and a machine installs nothing whose signature does not verify against a key compiled into brain.
4. No customer machine ever holds a GitHub token or any credential to omit's source, and the credential it does hold opens nothing but its parts.
5. When payment lapses, paid parts stop updating at the machine's next check, and stop loading within a bounded time even on a machine that stays offline. Notes and every page written for the customer stay as plain files.
6. A machine offline for less than that bound keeps working as before.
7. The cost to run is flat in customer count up to at least 1,000 customers (Costs, below).

## Not goals

- Tamper-proofing. The checks are plain code in a public repository. Someone who removes them keeps only the last copy they had. The closed part is the content and its updates.
- Gating open code. Paid levels whose operations are open code (Keep's judged operators, say) are the levels design's. This design gates paid parts only. Its entitlement record can carry a level name for that design to read.
- Pack contents and how packs load. The checked-notes spec (branch `spec/checked-notes`) owns that; what it must change is under Packs, below.
- Pricing, and which plan includes which part. Robin's, outside this repository.
- Sync's relay entitlement. It can read the same record; the relay is its own design.
- Sign-in windows on Windows and Linux. macOS first, as `share` did; elsewhere the person runs one command until those systems have a window.

## Today

brain:

- Updates come from `https://api.github.com/repos/omit-nz/brain/releases` through `self_update`, with no token (`crates/brain/src/update.rs:403-413`). The daemon checks after its first pass and every 24 hours (`crates/brain/src/daemon.rs:59`, `:683-690`).
- An install takes a lock (`update.rs:196-207`), verifies a zipsign signature against the keys it is given (`update::verify`, `update.rs:155`), on macOS checks `brain` and its runtime library against omit's Apple team with identifier `nz.omit.brain` (`update.rs:90-127`, `:217-244`), and replaces the install folder whole. The listing and unpacking around those checks is brain's own archive layout (`configure`, `update.rs:246-275`), so another kind of archive cannot go through it as it stands.
- `brain connect claude-code`, run in the person's terminal, writes a marketplace folder at `<data>/claude-plugin` and installs `brain@brain` from it (`crates/brain/src/connect.rs:76-101`, `crates/brain/src/plugin.rs:13`). The marketplace's `plugins` list has one entry (`plugin/marketplace.json`). An update rewrites the folder (`plugin.rs:91-102`).
- The daemon runs under launchd with only `HOME` set (`crates/brain-platform/src/service.rs:47`), so it cannot find `claude` on a PATH.
- Each install has an identity: the usage key in `<data>/usage.key` (`crates/brain/src/usage.rs:380-397`).
- One window asks a yes or no (`brain_platform::dialog`), and `share` shows the pattern: a tool leaves a request, the daemon asks, only a yes acts (`crates/brain/src/share.rs`).
- Nothing in brain knows a plan, level, licence, account or sign-in.

omit, in its private repository:

- omit core at `api.omit.nz` issues device tokens to non-browser clients: `GET /auth/device` with a PKCE challenge and a loopback redirect `http://127.0.0.1:<port>/cb`, then `POST /v1/devices/token` returns `{ token, deviceId }`. Today it signs in by passkey, for omit's team only, and the token stands for the whole person.
- Clients sign in to core by mailed link, which gives a browser session only.
- core serves gated downloads from R2: the desk app's updater reads `/desk/latest.json` and `/desk/builds/<version>/<file>` from the `omit-releases` bucket, behind a device token.
- core takes Stripe webhooks at `POST /hooks/:sourceId`, verified, and stores them. Nothing maps a Stripe customer to a company.
- Customers pay by Stripe Checkout through omit's portal, or by invoice raised in Stripe.
- The omit plugin is plain files in the private repository, pulled with a read token, and its Rust tool is fetched from the private repository's releases with the same token.
- What has to be true of the plugin and of omit's terms before anything is sold is tracked in omit's private repository (Order, step 1).

## Words

- **paid part**: one closed thing a plan includes. Two kinds today: a pack, and the omit plugin.
- **entitlement**: which paid parts a company may fetch, and until when. Held by omit core.
- **lease**: the date until which a machine may keep loading its paid parts without reaching omit.
- **parts token**: a device token from core that opens the parts routes and nothing else.

## Three shapes

### Shape A, recommended: core holds the entitlement, the daemon fetches parts at its update check

omit core keeps one entitlement per company, set by Stripe's webhooks. A machine signs in once through core's existing device flow and keeps a parts token. At the update check it already makes, brain's daemon asks core which parts it may have, downloads any that changed from R2 through core, verifies omit's signature and installs them with the same checks it installs itself with.

It reuses core's device sign-in, core's R2 download routes, core's Stripe intake, brain's signature check, lock and whole-folder swap, and brain's plugin marketplace folder. It adds an entitlement record and one Stripe event handler in core, client sign-in and a scope on the device flow, two parts routes, a signing step in omit's build, and in brain a parts installer, one window, one tool and a second marketplace entry.

### Shape B: a signed licence file mailed on payment

On each paid invoice, core mails a licence file, signed by omit, naming the company, its parts and an expiry. brain reads the file when the person opens it, and downloads parts by a self-verifying link, as omit's paid PDF downloads work today.

It needs no sign-in and less of core. But every renewal is a mail the person must act on, every month, for every customer; the expiry is the only way a lapse lands; and opening a file into a command-line program needs a file type that only an app can register. It fails principle 3 and Done 1.

### Shape C: a licensing vendor (for example Keygen)

A hosted licensing API holds licences and machine activations and can host downloads. Stripe events still have to reach it with a company attached, so the mapping work is Shape A's. It adds an account, a vendor in the path of every customer's update, a fee per active licence at the vendor's published rates (keygen.sh/pricing, not quoted here), and a second identity system beside core's. It saves only the entitlement record and the parts routes, which are small.

Ruled out without a shape: a GitHub token per customer, or GitHub Packages. Each puts a credential to omit's repositories on client machines and needs a person to issue and revoke it.

## Shape A in detail

### What is closed and where it lives

Paid parts are built in omit's private repository and never committed to this one. A part is a folder: a pack's folder as the pack design defines it, or the omit plugin's folder with its binaries. A part carries no metadata file of its own: its name, kind, version and the lowest brain it needs live in the parts index (below), so a pack keeps the one `pack.toml` the pack design gives it.

The omit plugin's client edition is built from omit's plugin with its tools inside it, so it never fetches from omit's private releases.

### How it is built and signed

A workflow in omit's private repository, on its self-hosted release runner, in an environment only `main` can use:

1. Builds each part whose source changed. A part's version follows brain's semver rule (`docs/release.md`, The version).
2. On macOS, signs every Mach-O file in a part with omit's Developer ID, as `scripts/sign-macos.sh` does for brain.
3. Packs the folder as `<name>-<version>.tar.gz` and signs it with zipsign, the archive's file name as the signing context, as brain's releases are signed, with a **parts key**: a second ed25519 key. Its private half lives in 1Password `Omit-Infra` and that workflow's environment; its public half is committed here as `crates/brain/src/keys/parts.pub` by pull request. A leak of one key forges nothing signed by the other.
4. Uploads the archive to the `omit-releases` R2 bucket under `brain-parts/<name>/<version>/`, then rewrites `brain-parts/index.json`: each part's name, kind, versions, the lowest brain each needs, size and SHA-256. The index is written last, so a failed step publishes nothing.

Rotating the parts key works as the release key's rotation does (`docs/release.md`, The signing key): a brain release first carries both public halves (`update::verify` already takes a list), parts are signed by both while installs move, then the old half goes. The scripts that make and rotate it live in omit's private repository, since its secret never reaches this repository's environment.

### Turning paid parts on, once per machine

1. The person's AI calls a new tool, `turn_on_paid`, when they ask (omit's welcome mail tells them to ask their AI to "turn on omit's paid parts"), or `brain setup` offers it once as one of its questions. The tool leaves a request, as `share` does.
2. The daemon opens one window: "Turn on omit's paid parts on this Mac? You'll sign in once." A no is kept in `<data>/paid-asked`, and nothing asks again until the person or their AI does.
3. On yes, the daemon listens on a loopback port for up to 15 minutes and opens `https://api.omit.nz/auth/device?challenge=<PKCE>&redirect=http://127.0.0.1:<port>/cb&name=brain&scope=brain-parts` in their browser.
4. A client signs in on that page with a six-digit code mailed to them, typed on the same page, so the browser that finishes is the one the loopback is waiting on, wherever they read the mail. (A mailed link, opened on a phone, would finish on the phone.)
5. Core redirects to the loopback with a one-time code, and the daemon exchanges it at `POST /v1/devices/token` for a token scoped `brain-parts`, kept in `<data>/omit-device`, owner only. Core accepts that token on the parts routes and refuses it everywhere else.

Every person core has for a company may turn parts on for any number of machines; pricing is flat. Core lists each company's machines for omit, and each person's own for them, and either can revoke one. omit's own team has no company in core, so its machines get no parts and keep the factory's plugin.

### How entitlement follows Stripe

Core holds one entitlement per company: the parts, a level name for the levels design, `paid_until` and why.

- **Which company.** Every Stripe customer omit bills will carry the company's core id in its metadata. Core gains one action on a CRM company that creates its Stripe customer that way, and the portal's checkout creates its customer through it. Existing paying customers get it once, by a backfill run over the handful there are. A Stripe event for a customer without it changes nothing and raises one item in core's needs-you list.
- **Which parts.** Each Stripe price omit sells for brain names its parts and level in its metadata (`brain_parts: watch-legal,omit-plugin`). Prices are set once per product. Invoices use the catalog price for brain, as subscriptions do; an invoice line for brain with no catalog price raises a needs-you item.
- **One rule for both ways of paying.** On `invoice.paid` with a brain price, `paid_until` becomes the later of what it was and the end of the paid period plus 30 days. The paid period is the line's `period.end` where Stripe sets one (subscriptions), else one month from payment (an invoice raised by hand for a month's service). Nothing else moves it. An unpaid invoice extends nothing, so cancelling, a failed card and an unpaid invoice all end the same way, 30 days after the last paid period. Thirty days is omit's terms' own line for suspending a build paid over time. Events can arrive in any order, since the rule takes the later date, and each is acted on once by its Stripe event id.
- A refund or a dispute does not end entitlement on its own; Robin can end one by hand in core.

### How updates arrive

Right after the daemon's existing check for a brain release, when it holds a parts token:

1. `GET https://api.omit.nz/v1/brain/parts`, `Authorization: Bearer <parts token>`, sending the brain version and the parts and versions it holds. Core answers with the parts the company may have now, each with the newest version this brain meets, its size and SHA-256, plus `lease_until`, `dropped` and `ended` (true when the company's entitlement has ended).
2. For each part that is new or newer, the daemon downloads `GET /v1/brain/parts/<name>/<version>`, streamed from R2 by core after it checks the token and entitlement again.
3. It installs it with a parts installer built from the updater's pieces, not through `configure`: take the update lock, check the size and SHA-256 core gave, verify the signature against `parts.pub` with `update::verify`, unpack into a folder beside the install, on macOS check every Mach-O file in it against omit's team (the release requirement without its identifier), then swap `<data>/parts/<name>` whole.
4. Core names what to take away: the answer's `dropped` lists parts the plan no longer includes, and `ended` means all of them. A part that is merely missing from the answer is kept, so a fault in core never wipes a customer's parts.

Requests run in the daemon with a 30-second timeout, and a failure prints one `update failed` line and leaves what is installed running, as a failed brain update does.

When a pack or the plugin is wanted and the lease has passed, the daemon asks core once, in the background, and the part loads when the answer comes. Nothing waits on it.

### Offline and lapse

- Core sets `lease_until` in each answer: the earlier of 30 days from now and the company's `paid_until`. brain keeps the date core gave in `<data>/parts-lease` and never makes one up.
- While the date is ahead, installed parts load with no network.
- When it passes without a renewal, brain stops loading paid parts and says once, in the next session and in `brain status`, that omit's paid parts are off until it reaches omit and the plan is current.
- When core answers `ended`, brain removes every part, uninstalls the plugin (below) and forgets the parts token.
- Notes, and every page or note a paid part helped write, stay as plain files where they are: "A business that stops paying keeps every note and every page written for it, as plain files. They stop being kept up to date." (later-work doc, line 118).
- The lease file is not signed. A date in open code, checked by open code, guards nothing a signature would add.

So a lapse reaches an online machine within a day of `lease_until`, and an offline one at `lease_until`.

### Packs

A fetched pack lives in `<data>/parts/<name>`, brain's own folder, never a folder the person made. For the checked-notes design that means:

- The yes to turn paid parts on is the yes for every pack the plan includes. The parts installer registers each in `packs.toml` with its folder, and removes it on removal.
- The parts installer is the one writer allowed in a paid pack's folder. The checked-notes guard that brain never writes in a pack folder holds for every pack the person added.
- The checked-notes spec takes those two lines as an amendment before either is built.

### The omit plugin in a client's own Claude Code

- `brain connect claude-code` records the absolute path of the `claude` it ran in `<data>/claude-path`, so the daemon, which has no PATH, runs that one.
- The plugin part installs to `<data>/parts/omit`. brain's marketplace file is written from what is installed: brain's own entry always, and `omit` when that part is present, so brain's entry is not a special case.
- When the part first arrives and the person has connected Claude Code, the daemon runs `claude plugin install omit@brain`. A person who has not connected gets it when they do. Updates and removal go the same way as brain's own plugin; how Claude Code picks up a new version from a folder marketplace (it keeps a versioned copy) is settled by a spike before the plan (Order, step 3).
- No GitHub token, `gh` or access to omit's repository is ever needed on the client's machine.
- Claude Desktop has no plugin of this kind and gets none.

### What leaves the machine

Added to `docs/usage.md`: at sign-in, the machine's name as `brain on <host>`; on each parts request, the parts token, the brain version, and each installed part's name and version. No note, path or count of notes.

### What a new customer does

1. Pays: the portal's checkout, or omit's invoice.
2. Installs brain if they do not have it: open `brain.pkg`.
3. Asks their AI to turn on omit's paid parts, says yes in one window, and types the code from their mail.

omit does nothing per customer beyond billing them, which it already does.

## Costs

Shape A runs on Cloudflare services omit already pays for: core's Worker on the Workers Paid plan, US$5 a month for the whole account with 10 million requests included, and R2 at US$0.015 per GB-month with free egress and 10 million reads a month included. Taking three machines per customer, one parts request a day each, and a part changing four times a month:

- **10 customers:** about 900 requests and 120 downloads a month. US$0 added.
- **100 customers:** about 9,000 requests and 1,200 downloads. US$0 added.
- **1,000 customers:** about 90,000 requests and 12,000 downloads, under 1 percent of what the plan includes. Storage is a few GB at most, inside R2's free 10 GB. US$0 added.
- **People:** none per customer at any of these sizes. What grows with customers is support.

Shape B costs the same to host, plus a mail per customer per month and a step for each person. Shape C adds the vendor's fee per active licence at every size and an account to keep. Stripe's own fees are the same in every shape.

## Code

brain, this repository:

- `crates/brain/src/parts.rs` (new): the parts request, the installer, removal, the lease file, the plugin install through the recorded `claude`.
- `crates/brain/src/update.rs`: the team requirement without an identifier, shared by brain's check and the parts installer.
- `crates/brain/src/keys/parts.pub`: the parts key's public half, the all-zero placeholder until it is made, which refuses every part.
- `crates/brain/src/daemon.rs`: the parts check after the update check; the background ask when a lapsed lease meets a wanted part.
- `crates/brain/src/plugin.rs`, `plugin/marketplace.json`: the plugin list written from what is installed.
- `crates/brain/src/connect.rs`: record `claude`'s path.
- The window and loopback exchange through `brain_platform::dialog`; the `turn_on_paid` tool; the setup question.
- `docs/usage.md`: What leaves the machine.

omit's private repository, in its own spec there: the entitlement record and the `invoice.paid` handler, Stripe customers made with the company id and the backfill, client sign-in by mailed code and the `brain-parts` scope, the two parts routes, the parts workflow and key scripts, the plugin's client edition.

## Order

1. omit's preconditions for selling the plugin and its terms for a paid-parts licence, tracked in omit's private repository. No part reaches a client before them.
2. core: Stripe customers with the company id, the backfill, the entitlement record and its `invoice.paid` rule, tested on recorded Stripe events.
3. Spike: how Claude Code takes a new version of a plugin from a folder marketplace, and that the daemon can run `claude` by its recorded path.
4. core: client sign-in by mailed code, the scope, the parts routes.
5. brain: parts key, installer and lease, proven against a local folder of signed parts and a stub core.
6. brain: the window, the tool, the setup question, the plugin entry. The checked-notes amendment lands before its pack registration is built.
7. The parts workflow, then the first part.

Steps 2, 3 and 5 can run side by side.

## Open questions

Open question: when payment lapses, does brain remove paid parts (this design), or keep their last version loading and only stop updates? Removing matches losing them when they stop paying. Keeping is less code, and is what omit's terms already give a client for Background IP in a deliverable whose copyright has passed, though a paid part is a subscription, not such a deliverable, and the new terms say which. Recommended: remove the parts, keep every note and page written with them.

Open question: is 30 days the right offline lease? Shorter ends a lapse sooner and strands a customer who travels; longer is kinder and lets a lapsed machine run longer. It is core's setting, so it changes without a brain release. Recommended: 30, the company-device figure from sync's leased keys.

Open question: may core's device flow sign in a client by mailed code, with a token scoped to parts (a change to core's sign-in)? Recommended yes: it is the sign-in clients already have, made to finish in the right browser, and the alternative is a second sign-in system for brain alone.
