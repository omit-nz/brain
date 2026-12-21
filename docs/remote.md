# Reach your brain from claude.ai

From the next release. Not in a release yet, and not yet tried against claude.ai itself, a real Tailscale Funnel or Cloudflare.

Use brain from Claude in a browser or on your phone. Your notes stay on your computer: brain answers each search from there, while your computer is on and `brain remote on` is running.

## Turn it on

You need Tailscale on this computer, signed in, with MagicDNS and HTTPS turned on for your tailnet, and Funnel allowed.

1. In a terminal: `brain remote on --tailscale`. It prints your brain's address and a pairing code, and keeps running.
2. In claude.ai, add a custom connector with that address, which ends in `/mcp`.
3. Claude opens a brain page asking whether to let it in. Type the pairing code from step 1 and press Allow.

Leave the terminal open; it shows each tool an app calls. Ctrl-C there, or `brain remote off` from another terminal, turns it off. If the terminal is closed instead, brain stops answering at once, but Tailscale Funnel stays on until you run `brain remote off`.

Each app you connect uses up the pairing code, and brain prints the next one. A code also runs out after ten minutes, or after five wrong tries, and brain prints a new one.

## What it can do

By default, Claude can search your notes, search the folder you chose to share, and list what is due. It cannot change anything.

`brain remote on --tailscale --writes` lets it also save new notes to your inbox and correct notes, after you agree in the chat.

No other brain tool is reachable from outside.

## What leaves your computer

- The words Claude searches for, and what brain answers with: the notes that match, including private ones, the closest notes when nothing answers, matching lines of past sessions and, when asked, room posts. They go to Claude and so to Anthropic, as anything you show Claude does. `search_company` answers from shared notes only.
- A note or a room post tagged `no-ai` is never sent, and neither is the short brief brain gives a session at its start.
- Nothing else: your notes folder, the index and every other note stay here.
- With Tailscale Funnel, the connection is encrypted all the way to this computer; Tailscale's servers carry it without reading it.
- brain's daily count of its own use counts these calls as another app's, with no note or question in it; `brain usage off` stops it.

## Turn it off

`brain remote off`. Every app signed in is signed out at once, and Tailscale Funnel is turned off. Next time, add the connector again with the new code.

`brain remote status` says whether it is on.

## Another tunnel

Any tunnel you run that serves `https://<your name>` on port 443 and forwards to `http://127.0.0.1:8787` works: `brain remote on --url https://<your name>`. With Cloudflare Tunnel or ngrok, that company can read what passes, your notes in the replies included; with Tailscale Funnel no one in between can. A Cloudflare rule that blocks AI bots also blocks Claude.

`--port` picks another local port. To sign in another app, `--allow-redirect <its sign-in callback>`, an https address with no user name, `#`, space, `;` or comma.

## Limits

- claude.ai reaches port 443 only, and a name with an IPv4 address. Whether a Tailscale Funnel name has one is not known yet.
- A restart of `brain remote on` signs every app out.
- Up to 120 requests a minute for each connected app, and 20 a minute for each sign-in step.
- If Tailscale already serves something on this computer, brain leaves it alone and will not start with `--tailscale`.
