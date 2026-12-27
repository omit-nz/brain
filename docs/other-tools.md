# Codex and ChatGPT

Use your brain from OpenAI's tools as well as from Claude. Your notes stay where they are: connecting a tool moves nothing.

`brain connect codex` and the approval free search need brain 0.9.0 or later.

## Codex

```bash
brain connect codex
```

It runs Codex's own `codex mcp remove brain` and `codex mcp add`, so it replaces a server named `brain` that you added yourself, and a `BRAIN_HOME`, `XDG_DATA_HOME` or `XDG_CONFIG_HOME` you have set goes into the entry. Start a new session afterwards.

It also writes a short block of instructions, between `<!-- brain:begin -->` and `<!-- brain:end -->`, into `AGENTS.md` in Codex's folder (`CODEX_HOME`, else `~/.codex`), so Codex searches brain before it answers and saves to it when asked. What you wrote outside the markers is never touched, and running connect again changes nothing. `brain connect codex --remove` takes only that block out and leaves the server in place.

Tried with Codex CLI 0.175.0 signed in to ChatGPT: asked a question without naming brain, it searched and answered from the note, in a run that would have rejected an approval prompt.

## ChatGPT

You need a ChatGPT plan that allows a custom MCP server. OpenAI's help page names Business, Enterprise and Edu, and in a Business workspace only an owner or admin can add one. This was tried on Business, in the web app, and on no other plan.

ChatGPT runs on OpenAI's servers, so it reaches brain through OpenAI's [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels). `tunnel-client`, OpenAI's program, runs on your computer and connects out, so nothing on your computer is open to the internet. It does serve a status and log page, with no sign in.

1. On platform.openai.com, under organization settings, make a tunnel and link it to your ChatGPT workspace.
2. Make an API key set to Restricted, with Tunnels: Read and Use, and nothing else.
3. Install `tunnel-client`. Save the key in a file only you can read. Run this first, then copy the key, paste it and press return; nothing shows as you paste:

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

- **What leaves.** What a tool call returns (matching notes, room posts and clients, past sessions and hours where those are on, and the work graph: the titles, states, tiers, owners, targets, dates, done checks, waits and reasons of its nodes, who closed them, and the rooms and people they wait on; up to 32,000 bytes a reply) goes to OpenAI, as anything typed into ChatGPT does, and so does what ChatGPT hands brain to save. For ChatGPT it travels through OpenAI's tunnel. No server of omit's is involved.
- **Who can reach it.** Codex: whoever is logged in to the computer. ChatGPT: brain asks for no sign in of its own, so whoever can use the tunnel or the plugin can do whatever brain's tools do: read all of the above, and change it, for example save or correct a note, post to a room, add or remove a client, move hours, stop sharing or turn background updating on. A post it makes in a room can close a node of the work graph that waits for an answer there; that node, and each one it releases, reads as closed by an agent, not answered by you ([work](work.md#who-closed-it)). If ChatGPT asks for approval, it asks whoever is using it, not you. Leaving the plugin unpublished may not be enough, since the tunnel belongs to the organization and workspace. Use this only where you are the one person with Tunnels Use and the right to add a custom server, and keep the key private.
- **When it works.** While the computer is awake and `tunnel-client` is running. Closing its window or logging out stops it; brain does not start it for you.
- **What OpenAI does with an answer.** Its pages do not say, for a custom server, whether answers are kept or trained on beyond your training data preferences.
