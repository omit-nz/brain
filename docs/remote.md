# Reach your brain from claude.ai

From the next release. Not in a release yet, and not yet tried against claude.ai itself, a real Tailscale Funnel or Cloudflare.

Use brain from Claude in a browser or on your phone. Your notes stay on your computer: brain answers each search from there, while your computer is on and `brain remote on` is running.

## Turn it on

You need Tailscale on this computer, signed in, with MagicDNS and HTTPS turned on for your tailnet, and Funnel allowed.

1. In a terminal: `brain remote on --tailscale`. It prints your brain's address and a pairing code, and keeps running.
2. In claude.ai, add a custom connector with that address, which ends in `/mcp`.
3. Claude opens a brain page asking whether to let it in. Type the pairing code from step 1 and press Allow.

Leave the terminal open; it shows each tool an app calls. Ctrl-C there, closing it, or `brain remote off` from another terminal turns it off, Tailscale Funnel included.

Each app you connect uses up the pairing code, and brain prints the next one. A code also runs out after ten minutes, or after five wrong tries, and brain prints a new one.

## What it can do

By default, Claude can search your notes, search the folder you chose to share, and list what is due. It cannot change anything.

`brain remote on --tailscale --writes` lets it also save new notes to your inbox and correct notes, after you agree in the chat.

No other brain tool is reachable from outside.

## What leaves your computer

- The words Claude searches for, and what brain answers with: the notes that match, including private ones, the closest notes when nothing answers and, when asked, room posts. They go to Claude and so to Anthropic, as anything you show Claude does. `search_company` answers from shared notes only.
- A note or a room post tagged `no-ai` is never sent, nor is a note that corrects or supersedes one, directly or through others, whatever their dates, or one that corrects or supersedes a note brain cannot find, such as a `supersedes` link that names a folder. A note changed since brain last read it is held back the same way until brain has read it again. Such notes are left out before a search matches, so they take no place in its results. The statistics that rank words still cover every note, so the words of those left out can change the order of what is sent and, where a limit cuts it short, which notes are sent.
- An app cannot correct a note that one of those corrects or supersedes: its correction would replace one it was never shown. Nor can it correct any note while a correction that no app saved since `brain remote on` started (or one an app saved that is tagged `no-ai`), or a note that says it supersedes another, has not been read by brain yet, or while a file in your notes folder cannot be read. With brain stopped, `brain index` reads them. A refusal shows an app that something it was not shown stands in the way, though not what.
- A note an app saves gets a random ending to its file name, so the name says nothing of the notes already there. brain numbers the file names of other inbox notes of one name, so a note in your inbox is named to the app by its id, with no path. A number on such a file name can still reach the app, in the title of a note with none of its own and in a correction's `[[link]]` to it, and it stays when the note is filed out of the inbox.
- Past sessions are left out, even with reading of them switched on: a session may have read or been told what a `no-ai` note holds, and what was said then carries no tag.
- Nothing else: your notes folder, the index and every other note stay here.
- With Tailscale Funnel, the connection is encrypted all the way to this computer; Tailscale's servers carry it without reading it.
- brain's daily count of its own use counts these calls as another app's, with no note or question in it; `brain usage off` stops it.

## Turn it off

`brain remote off`. Every app signed in is signed out at once, and Tailscale Funnel ends with it. Next time, add the connector again with the new code.

If brain is killed or crashes, or your `tailscale` command is a script around the real one, Funnel can stay up with nothing behind it. End the `tailscale funnel <port>` process or restart the computer; `--tailscale` will not start until then.

`brain remote status` says whether it is on.

## Another tunnel

Any tunnel you run that serves `https://<your name>` on port 443 and forwards to `http://127.0.0.1:8787` works: `brain remote on --url https://<your name>`. With Cloudflare Tunnel or ngrok, that company can read what passes, your notes in the replies included; with Tailscale Funnel no one in between can. A Cloudflare rule that blocks AI bots also blocks Claude.

`--port` picks another local port; with `--tailscale` the system picks one unless you do. To sign in another app, `--allow-redirect <its sign-in callback>`, an https address in plain ASCII with a host name (a full IPv4 address if it ends in a number; a browser takes no IPv6 address here), a port from 1 to 65535 with no leading zero if it names one, and only the characters a URI path takes (a `%` only before two hex digits), with no user name, query, `#`, `;`, comma or single quote. An app calls brain from its own servers: brain answers no CORS preflight, so one that runs only in a browser cannot sign in.

## Limits

- claude.ai reaches port 443 only, and a name with an IPv4 address. Whether a Tailscale Funnel name has one is not known yet.
- A restart of `brain remote on` signs every app out.
- A connection lasts at most five minutes, and 32 can be open at once.
- Up to 120 requests a minute for each app signed in, renewing its sign-in included, and 20 a minute for each sign-in step. Up to 32 apps can sign in while it runs.
- If the reply that renews an app's sign-in is lost on the way, brain ends that sign-in, since it cannot tell a retry from a stolen copy. Sign in again with the code on screen.
- After brain updates, restart `brain remote on`.
- If Tailscale already serves something on this computer, brain leaves it alone and will not start with `--tailscale`.
