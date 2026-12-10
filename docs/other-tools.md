# Codex and ChatGPT

Use your brain from OpenAI's tools as well as from Claude. Your notes stay where they are: connecting a tool moves nothing.

`brain connect codex` and the approval free search are in the code but not yet in a release. 0.8.0 has neither.

## Codex

```bash
brain connect codex
```

It registers brain with the Codex CLI and changes nothing else; start a new session afterwards. On 0.8.0, run `codex mcp add brain -- "$(command -v brain)" mcp --door other` instead.

Tried with Codex CLI 0.175.0 signed in to ChatGPT: asked a question without naming brain, it searched and answered from the note, with no approval prompt.

## ChatGPT

You need a ChatGPT plan that allows a custom MCP server. OpenAI's help page names Business, Enterprise and Edu. This was tried on Business, in the web app, and on no other plan.

ChatGPT runs on OpenAI's servers, so it reaches brain through OpenAI's [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels). `tunnel-client`, OpenAI's program, runs on your computer and connects out. Nothing listens for incoming connections.

1. On platform.openai.com, under organization settings, make a tunnel and link it to your ChatGPT workspace.
2. Make an API key set to Restricted, with Tunnels: Read and Use, and nothing else.
3. Install `tunnel-client`, put the key in `CONTROL_PLANE_API_KEY`, and leave this running:

   ```bash
   tunnel-client run \
     --control-plane.tunnel-id tunnel_... \
     --control-plane.api-key env:CONTROL_PLANE_API_KEY \
     --mcp.command "/usr/bin/env -u CONTROL_PLANE_API_KEY $(command -v brain) mcp --door other"
   ```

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

With step 5, each tried once, in a new chat that did not name brain: a question was answered from a note, "remember that..." was saved, and a decision said in passing was offered for saving and not written until agreed. Your own instructions may pull against the block, and a model can still miss.

## What leaves, and who can reach it

- **What leaves.** What a tool call returns (the notes that match, up to 32,000 bytes a reply) goes to OpenAI, as anything typed into ChatGPT does, and so does what ChatGPT hands brain to save. For ChatGPT it travels through OpenAI's tunnel. No server of omit's is involved.
- **Who can reach it.** Codex: whoever is logged in to the computer. ChatGPT: brain asks for no sign in of its own, so whoever can use the tunnel or the plugin can search your notes. Link the tunnel only to your own organization and workspace, keep the key private, and do not publish the plugin to a workspace with other people in it.
- **When it works.** While the computer is awake and `tunnel-client` is running. Closing its window, logging out or sleep ends it; brain does not start it for you.
- **What OpenAI does with an answer.** Its pages do not say, for a custom server, whether answers are kept or trained on beyond your training data preferences.
