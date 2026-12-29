# Codex, ChatGPT and other apps

Use your brain from other AI tools as well as from Claude. Your notes stay where they are: connecting a tool moves nothing.

`brain connect codex` and the approval free search need brain 0.9.0 or later.

## Codex

```bash
brain connect codex
```

It runs Codex's own `codex mcp remove brain` and `codex mcp add`, so it replaces a server named `brain` that you added yourself, and a `BRAIN_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` or (on Windows) `APPDATA` you have set goes into the entry. Start a new session afterwards.

It also writes a short block of instructions, between `<!-- brain:begin -->` and `<!-- brain:end -->`, into `AGENTS.md` in Codex's folder (`CODEX_HOME`, else `~/.codex`), so Codex searches brain before it answers and saves to it when asked. What you wrote outside the markers is never touched, and running connect again changes nothing. From the next release `brain connect codex --remove` takes out that block, brain's two hooks and its server (0.14.0 and earlier take out only the block), and leaves your own hooks as they were, except a command that runs brain's own `hook --door codex` behind a wrapper or a variable, which goes with brain's. If it cannot read `hooks.json`, or brain's hooks are in it behind a link, it leaves the file, says so and exits with an error.

From the next release it also adds brain's two hooks, one at session start and one at each prompt, to `hooks.json` in `$CODEX_HOME` (`~/.codex` when that is not set), because Codex has no command to add a hook. Every other hook in the file stays as it was, except a command that runs brain's own `hook --door codex` for the same point behind a wrapper or a variable (`nice brain …`, `BRAIN_HOME=… brain …`), which is taken for brain's and replaced. A file brain cannot read as Codex's hooks is left alone and said. Codex skips a hook until you trust it: open `/hooks` in Codex once and trust brain's two. With a `BRAIN_HOME` set when you connect, the server's command and both hooks name that folder, so they use it wherever Codex or the ChatGPT app starts them.

Tried with Codex CLI 0.175.0 signed in to ChatGPT: asked a question without naming brain, it searched and answered from the note, in a run that would have rejected an approval prompt.

## Antigravity

```bash
brain connect antigravity
```

From the next release. It runs `agy mcp add` and `agy plugin install`, which adds hooks for recall, rooms and the check after a write; [docs/connections.md](connections.md) says what each does. `brain connect antigravity --remove` takes both out. Start a new conversation afterwards.

## ChatGPT desktop app

This gives the ChatGPT app your whole brain. It can read every note, your private notes and your clients' notes too, and it can add and change notes. What it reads goes to OpenAI, under your own ChatGPT account. If you have promised a client that their data stays away from OpenAI, do not connect it.

The desktop app can run brain on your computer, with no tunnel. [Install brain](install.md#install) and run `brain setup` first. Then, from the next release:

1. Run `brain connect codex`. On a Mac with no `codex` command, it uses the one inside the ChatGPT app. On Windows it needs the `codex` command.
2. Quit the ChatGPT app and open it again.
3. Start a new chat that runs on your computer.

Tried with brain 0.14.0 on one Mac on a Business plan, with the settings written by hand, and on Windows Server 2025 on a free plan, with the app's own `codex` put on PATH by hand. On each, a new chat on the Codex side and one on the ChatGPT side found the right note without being told to search, and a note was saved. Not tried: Windows 11, a Mac that never had the `codex` command. On Windows nothing indexes notes you edit by hand unless `brain daemon` is running. ChatGPT on the web or a phone cannot reach brain this way; that is what [the tunnel](#chatgpt) is for. To disconnect, run `brain connect codex --remove`, then quit the app and open it again.

## ChatGPT

You need a ChatGPT plan that allows a custom MCP server. OpenAI's help page names Business, Enterprise and Edu, and in a Business workspace only an owner or admin can add one. This was tried on Business, in the web app, and on no other plan.

ChatGPT runs on OpenAI's servers, so it reaches brain through OpenAI's [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels). `tunnel-client`, OpenAI's program, runs on your computer and connects out, so nothing on your computer is open to the internet. It does serve a status and log page, with no sign in.

This gives the ChatGPT app your whole brain. It can read every note, your private notes and your clients' notes too, and it can add and change notes. What it reads goes to OpenAI, under your own ChatGPT account.

1. On platform.openai.com, under organization settings, make a tunnel and link it to your ChatGPT workspace.
2. Make an API key set to Restricted, with Tunnels: Read and Use, and nothing else.
3. Install `tunnel-client`, then save the key in a file only you can read and start it.

   On Windows, in PowerShell, one script does this step: it asks for the key without showing it, saves it in a file only you can read, and starts the tunnel. Give it your tunnel id, and after that, if `tunnel-client.exe` is not on your PATH, its path in quotes:

   ```powershell
   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/omit-nz/brain/main/scripts/chatgpt-tunnel.ps1))) tunnel_...
   ```

   Run the same line to start it again; it uses the saved key. On Windows the status page is on no network port: it is a Unix socket in `.openai-tunnel` in your user folder, which the script locks to you, so it has no page to open in a browser. The script's tests use a stand-in for `tunnel-client`, and no tunnel to OpenAI has been made with it.

   On macOS and Linux, do it by hand. Run this first, then copy the key, paste it and press return; nothing shows as you paste:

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

Step 5 is not optional if you want ChatGPT to save. Without it, "remember that..." went to ChatGPT's own memory and brain got nothing. Turning ChatGPT's memory off is not needed, though it keeps everything in one place.

Each tried once, in a new chat that did not name brain: a question was answered from a note (before step 5 was added); with step 5, "remember that..." was saved, and a decision said in passing was offered for saving with nothing written. Your own instructions may pull against the block, and a model can still miss.

## What leaves, and who can reach it

- **What leaves.** What a tool call returns (matching notes, room posts and clients, past sessions and hours where those are on, your work graph, and from the next release the due notes, named memory indexes and money totals described under [Other apps](#other-apps); up to 32,000 bytes a reply, plus about 9,000 more on the first call from the next release) goes to whoever runs the model of the app that asked: OpenAI for ChatGPT and Codex, Google for Antigravity, as anything typed into the app does, and so does what the app hands brain to save. For ChatGPT on the web it travels through OpenAI's tunnel. No server of omit's is involved.
- **Who can reach it.** Codex: whoever is logged in to the computer. ChatGPT: brain asks for no sign in of its own, so whoever can use the tunnel or the plugin can do whatever brain's tools do: read all of the above, and change it, for example save or correct a note, post to a room, add or remove a client, move hours, stop sharing or turn background updating on. If ChatGPT asks for approval, it asks whoever is using it, not you. Leaving the plugin unpublished may not be enough, since the tunnel belongs to the organization and workspace. Use this only where you are the one person with Tunnels Use and the right to add a custom server, and keep the key private.
- **When ChatGPT can reach it.** While the computer is awake and `tunnel-client` is running. Closing its window or logging out stops it; brain does not start it for you.
- **What OpenAI does with an answer.** Its pages do not say, for a custom server, whether answers are kept or trained on beyond your training data preferences.
- **Other apps.** For the apps under [Other apps](#other-apps), what a tool call returns goes to whoever runs the app's model, and whoever can use the app can do what brain's tools do.

## Other apps

An app that can run a local MCP server can use brain today. First [install brain](install.md#install) and run `~/.local/bin/brain setup`. These steps are for Mac and Linux; nothing here covers Windows.

**Read this before you connect one.** This opens your whole brain to the app: every note, private notes and client notes too, along with past sessions and hours where those are on, rooms, your client list and your work graph. From the next release the first call also brings the notes due for review and any memory indexes you have named, and money totals are open to it where you have turned them on. The app can change it: save and correct notes, post to rooms, edit clients and hours, stop sharing or turn background updating on. brain asks for no sign in of its own. What brain returns goes to whoever runs the app's model. An app that reads files can also read your notes folder itself, `#no-ai` notes included: that tag holds notes back from brain's tools, not from the disk. An app that runs commands can also change or delete those files and run `brain` itself. See [what leaves, and who can reach it](#what-leaves-and-who-can-reach-it).

Every app is given the same command: the installed brain with the arguments `mcp --door other`. Where an app reads a settings file, write the path out in full, because `~` and `$HOME` are not expanded there. This prints it:

```bash
echo "$HOME/.local/bin/brain"
```

In the examples below, put that path where they say `FULL_PATH`. If you have set `BRAIN_HOME`, `XDG_DATA_HOME` or `XDG_CONFIG_HOME`, these entries do not carry it, and the app may open a different brain. If a settings file already has other entries, add brain beside them and leave the rest. Restart the app, or start a new session, afterwards.

It worked when the app shows a call to brain's search while it answers a question from your notes. An answer alone is not proof, since an app that reads files can find the note without brain. To undo it, run the remove command under your app, or take the `brain` entry out of its settings file, remove the instruction block if you added it (see the next paragraph), then restart the app.

These apps get brain's tools and the short instructions its server sends, and no hooks. Some apps may not show those instructions to the model. If yours does not search brain unasked, try the block from [the ChatGPT steps](#chatgpt), step 5, in its rules or custom instructions. That block has not been tried in these apps.

### What was tried

brain 0.14.0 on Linux (x86_64), with made up notes, on 28 December 2026. None of these was tried on a Mac or on Windows. "Called brain" means the app ran brain's search and got the note back, driven by a stand-in model that always asks for the search. It shows that the connection works, not that a real model will choose to search.

| App | Steps | What was seen | Still to try |
| --- | --- | --- | --- |
| Gemini CLI 0.74.1 | 2 | connected | a real model |
| Antigravity CLI 1.6.4 | 1 | the server is saved and listed as enabled | a connection and a conversation |
| Cursor CLI 2026.12.23 | 2 | connected, tools listed | a real model, the editor |
| opencode 1.19.6 | 1 | called brain | a real model |
| goose 1.64.0 | 1 | called brain | a real model |
| Cline CLI 3.0.77 | 1 | called brain | a real model, the editor extension |
| Continue CLI 1.5.47 | 1 | called brain | a real model, the editor extension |

### Gemini CLI

For brain 0.14.0 and earlier. From the next release use `brain connect gemini`, which replaces this entry.

```bash
gemini mcp add -s user brain "$HOME/.local/bin/brain" mcp --door other
```

Gemini CLI keeps the server off in a folder you have not trusted: `gemini mcp list` then says `Disabled`. Run `gemini` in the folder and trust it.

Undo: `gemini mcp remove -s user brain`.

### Antigravity, by hand

For brain 0.14.0 and earlier. From the next release use [`brain connect antigravity`](#antigravity), which replaces this entry. No connection or conversation has been seen this way yet.

```bash
agy mcp add brain -- "$HOME/.local/bin/brain" mcp --door other
```

Undo: `agy mcp remove brain`.

### Cursor

In `~/.cursor/mcp.json`:

```json
{"mcpServers": {"brain": {"type": "stdio", "command": "FULL_PATH", "args": ["mcp", "--door", "other"]}}}
```

If you use the command line tool, also run `cursor-agent mcp enable brain`, and to undo it run `cursor-agent mcp disable brain` and take the `brain` entry out of the file.

### opencode

In `~/.config/opencode/opencode.json`. This is the shape for opencode 1.x. It was not tried on 2.x, whose migration notes say the old shape is still read.

```json
{"mcp": {"brain": {"type": "local", "command": ["FULL_PATH", "mcp", "--door", "other"], "enabled": true}}}
```

### goose

In `~/.config/goose/config.yaml`:

```yaml
extensions:
  brain:
    type: stdio
    name: brain
    enabled: true
    cmd: "FULL_PATH"
    args: [mcp, --door, other]
    timeout: 300
```

### Cline

For the Cline command line tool. The editor extension keeps its own settings and was not tried.

```bash
cline mcp add brain --yes -- "$HOME/.local/bin/brain" mcp --door other
```

Undo: `cline mcp remove brain`.

### Continue

In `~/.continue/config.yaml`. A new file also needs the first three lines; a file you have already has its own. Continue uses MCP servers in agent mode.

```yaml
name: My Config
version: 1.0.0
schema: v1
mcpServers:
  - name: brain
    command: "FULL_PATH"
    args: [mcp, --door, other]
```
