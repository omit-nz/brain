# Codex and ChatGPT

Use your brain from OpenAI's tools as well as from Claude. Your notes stay where they are: connecting a tool moves nothing.

`brain connect codex` and the approval free search need brain 0.9.0 or later.

## Codex

```bash
brain connect codex
```

It runs Codex's own `codex mcp remove brain` and `codex mcp add`, so it replaces a server named `brain` that you added yourself, and a `BRAIN_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` or (on Windows) `APPDATA` you have set goes into the entry. Start a new session afterwards.

It also writes a short block of instructions, between `<!-- brain:begin -->` and `<!-- brain:end -->`, into `AGENTS.md` in Codex's folder (`CODEX_HOME`, else `~/.codex`), so Codex searches brain before it answers and saves to it when asked. What you wrote outside the markers is never touched, and running connect again changes nothing. From the next release `brain connect codex --remove` takes out that block, brain's two hooks and its server (0.11.1 takes out only the block), and leaves your own hooks as they were, except a command that runs brain's own `hook --door codex` behind a wrapper or a variable, which goes with brain's. If it cannot read `hooks.json`, or brain's hooks are in it behind a link, it leaves the file, says so and exits with an error.

From the next release it also adds brain's two hooks, one at session start and one at each prompt, to `hooks.json` in `$CODEX_HOME` (`~/.codex` when that is not set), because Codex has no command to add a hook. Every other hook in the file stays as it was, except a command that runs brain's own `hook --door codex` for the same point behind a wrapper or a variable (`nice brain …`, `BRAIN_HOME=… brain …`), which is taken for brain's and replaced. A file brain cannot read as Codex's hooks is left alone and said. Codex skips a hook until you trust it: open `/hooks` in Codex once and trust brain's two. The hooks run with the variables of the shell Codex starts from, so a set `BRAIN_HOME` must be set there too.

Tried with Codex CLI 0.175.0 signed in to ChatGPT: asked a question without naming brain, it searched and answered from the note, in a run that would have rejected an approval prompt.

## Antigravity

```bash
brain connect antigravity
```

From the next release. It runs `agy mcp add` and `agy plugin install`, which adds hooks for recall, rooms and the check after a write; [docs/install.md](install.md) says what each does. `brain connect antigravity --remove` takes both out. Start a new conversation afterwards.

## ChatGPT

You need a ChatGPT plan that allows a custom MCP server. OpenAI's help page names Business, Enterprise and Edu, and in a Business workspace only an owner or admin can add one. This was tried on Business, in the web app, and on no other plan.

ChatGPT runs on OpenAI's servers, so it reaches brain through OpenAI's [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels). `tunnel-client`, OpenAI's program, runs on your computer and connects out, so nothing on your computer is open to the internet. It does serve a status and log page, with no sign in.

### On Windows

From the next release, the Windows installer (`scripts/install.ps1`, run in a PowerShell window) asks once, after brain is installed, whether to connect ChatGPT now; a yes does the setup below and keeps the tunnel running from your login on, and anything else sets nothing up. It asks only in a window you are typing in, only when ChatGPT is not connected yet, and an install of an older brain asks nothing. The same setup is one command, for later or for a no:

```powershell
brain connect chatgpt
```

It first asks which ChatGPT plan you have, and on any answer but Business, Enterprise or Edu it says in one sentence that ChatGPT cannot reach brain on that plan and writes nothing. No call OpenAI offers says whether a plan allows a custom MCP server (the key reaches only the tunnel's own name and description), so it asks, and it never guesses from the key.

Then it names the two steps only your browser can do, with their links, and waits while you do them:

1. On platform.openai.com, under organization settings, make a tunnel and link it to your ChatGPT workspace.
2. Make an API key set to Restricted, with Tunnels: Read and Use, and nothing else.

It asks for the tunnel id and then the key, which does not show as you paste it. It uses `tunnel-client` from your PATH, or else downloads OpenAI's release 0.0.23 for x64 Windows from GitHub and installs it only if it matches the SHA-256 built into brain; if it cannot, it says so and names OpenAI's release page. It keeps the key in `chatgpt\key` in brain's data folder, in a file only your Windows user can read, and passes `tunnel-client` the file, never the key, so the key is in no command line, log or `brain status`. It registers a scheduled task of your own, `brain ChatGPT tunnel` (no admin needed), which at each login runs the installed `brain.exe` with no window. That starts `tunnel-client` with the same arguments the steps below use, its status page on a Unix socket in that folder, and its output in `chatgpt\tunnel.log`. When `tunnel-client` stops, brain starts it again after 5 seconds, then 10, doubling up to 10 minutes, and leaves it stopped after it has ended early ten times in a row; `brain status` says whether the tunnel is running. Then it starts the task, and once `tunnel-client` is up it lists steps 3 and 4 below, the one thing to try in ChatGPT and what a failure means, and says "The tunnel is running." It says no more than that: only ChatGPT shows whether it reaches brain.

What survives a restart or a logout: the task, the key, the settings and the installed `tunnel-client`, so the tunnel starts again at your next login with nothing to run. A closed window no longer stops it. What does not: while the computer sleeps, or no one is logged in, ChatGPT cannot reach brain; and a tunnel left stopped after ten early ends starts again only at the next login, or when you run `brain connect chatgpt` again.

Run `brain connect chatgpt` again to change the tunnel id or the key; pressing return keeps each saved one. `brain connect chatgpt --remove` stops the tunnel, deletes the task and the folder (the key, the settings, the log and a `tunnel-client` brain installed), and is safe to run twice. Remove the server in ChatGPT and delete the key on platform.openai.com yourself.

Before you delete brain itself, run `brain uninstall`. It takes out everything brain set up to start at login, which in this release is the tunnel's scheduled task, and the tunnel's folder (the key, the settings, the log and a `tunnel-client` brain installed); it says each thing it removed, then that brain, its data folder and your notes are left as they are, so deleting brain afterwards leaves no task failing at each login. Run again, it finds nothing and says so. On macOS and Linux it finds nothing of the tunnel's, since brain sets none up there.

`brain update`, the daemon's own update and `scripts/install.ps1` stop the task while they replace brain and start it again afterwards, also when the replace fails.

Tested on a Windows runner with the real Task Scheduler and a stand-in for `tunnel-client`; no tunnel to OpenAI has been made with it.

### On macOS and Linux

`brain connect chatgpt` prints these steps and writes nothing; brain does not start `tunnel-client` for you there.

1. On platform.openai.com, under organization settings, make a tunnel and link it to your ChatGPT workspace.
2. Make an API key set to Restricted, with Tunnels: Read and Use, and nothing else.
3. Install `tunnel-client`, then save the key in a file only you can read and start it. Run this first, then copy the key, paste it and press return; nothing shows as you paste:

   ```bash
   (umask 077; read -rs k && printf %s "$k" > ~/.openai-tunnel-key)
   ```

   Then leave this running:

   ```bash
   (umask 077; tunnel-client run \
     --control-plane.tunnel-id tunnel_... \
     --control-plane.api-key "file:$HOME/.openai-tunnel-key" \
     --mcp.command "'$HOME/.local/bin/brain' mcp --door other" \
     --health.unix-socket "$HOME/.openai-tunnel.sock")
   ```

   Keep the last line and the brackets: they put that page on a file only your user can connect to. Without it the page sits on port 8080, where any program or user on the computer can read it and change the log level.

### In ChatGPT, on every computer

These are steps 3 and 4 on Windows, and 4 and 5 by hand.

4. In ChatGPT, under Plugins, add a custom MCP server. Choose Tunnel, pick yours, set authentication to none, and leave it unpublished.
5. Under Settings, Personalization, Custom instructions, add this below anything already there:

   ```
   brain by omit is my memory and the context for my work. You have none of your own that counts.
   - Before you answer or write anything about me, my work, my business, my clients or how I do things, search brain first and say which note you used.
   - When I ask you to remember or note something, save it to brain.
   - When we settle something worth keeping (a decision, a fact, how a job is done, a preference, a person), offer to save it to brain.
   - When something in brain is wrong or out of date, offer to correct it.
   - When I ask what needs my attention, check brain for what is due.
   ```

The custom instructions are not optional if you want ChatGPT to save. Without it, "remember that..." went to ChatGPT's own memory and brain got nothing. Turning ChatGPT's memory off is not needed, though it keeps everything in one place.

Each tried once, in a new chat that did not name brain: a question was answered from a note (before the custom instructions were added); with them, "remember that..." was saved, and a decision said in passing was offered for saving with nothing written. Your own instructions may pull against the block, and a model can still miss.

## What leaves, and who can reach it

- **What leaves.** What a tool call returns (matching notes, room posts and clients, and past sessions and hours where those are on; up to 32,000 bytes a reply) goes to OpenAI, as anything typed into ChatGPT does, and so does what ChatGPT hands brain to save. For ChatGPT it travels through OpenAI's tunnel. No server of omit's is involved.
- **Who can reach it.** Codex: whoever is logged in to the computer. ChatGPT: brain asks for no sign in of its own, so whoever can use the tunnel or the plugin can do whatever brain's tools do: read all of the above, and change it, for example save or correct a note, post to a room, add or remove a client, move hours, stop sharing or turn background updating on. If ChatGPT asks for approval, it asks whoever is using it, not you. Leaving the plugin unpublished may not be enough, since the tunnel belongs to the organization and workspace. Use this only where you are the one person with Tunnels Use and the right to add a custom server, and keep the key private.
- **When it works.** While the computer is awake and `tunnel-client` is running. On Windows, from the next release, brain keeps it running from your login on (above); sleep still stops it. On macOS and Linux, closing its window or logging out stops it, and brain does not start it for you.
- **What OpenAI does with an answer.** Its pages do not say, for a custom server, whether answers are kept or trained on beyond your training data preferences.
