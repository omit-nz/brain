# Install and connect

Get brain onto your computer, then connect Claude.

## Install

On a Mac with Apple silicon and macOS 13 or later, install Claude Desktop from [claude.com/download](https://claude.com/download), then open Terminal on the Mac (Applications, Utilities), paste this one line and press Return:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/setup-mac.sh | bash -s -- 0.13.0
```

It says each of its six steps before it starts, and how long a wait is. It downloads `brain.pkg` and checks it against `SHA256SUMS` and its signature, installs it for you alone with no admin password, asks your name once and makes a new notes folder at `~/brain` with usage counts, past sessions and auto-memory off, then opens the brain extension in Claude Desktop. Click Install in the window Claude Desktop shows: that one click is yours, no script can make it. Last it checks itself and prints PASS or FAIL for each part. It changes nothing if `~/brain` is a folder brain did not make. Then ask Claude Desktop: what is in my brain?

Or, on a Mac, by hand: download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. It installs for you alone, with no admin password, and macOS checks its Developer ID signature and notarisation before it runs ([Apple says how](https://support.apple.com/en-us/102445), and `pkgutil --check-signature brain.pkg` shows both). macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under. From the next release the installer also adds `~/.local/bin` to the PATH in `~/.zprofile`, so a new Terminal window finds brain. Then:

1. Run `brain setup`, which makes your notes folder and starts the daemon. Until a later release points brain at notes you already keep, `brain setup` and `brain init` refuse a folder, other than the one already set up, that holds notes brain did not make, or an Obsidian folder with no notes yet.
2. For each learning-loop vault to bring in, run `brain import learning-loop --from <vault> --no-ll-config` (or `--ll-config <folder>` to keep its visibility rules). From the next release, add `--into <folder>` to give each vault its own folder, and use the same one every time; a different one copies the vault again.
3. Connect your AI app (below), then start a new session.
4. Run `brain status` (daemon up, index built, plugin written, note counts) and ask your AI a question your notes answer.

Or run `brain connect claude-code` first and then `/brain:setup` in Claude Code.

On Linux (x86_64), and for CI and scripted installs:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.sh | bash
```

On Windows (x86_64), in PowerShell:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.ps1))) 0.11.1
```

Name the version, as in the line above. It checks the archive against `SHA256SUMS` and the brain inside it checks the release signature, then the install folder goes on your user PATH. Open a new PowerShell window afterwards. It needs Windows 10 version 1803 or later on an x64 computer; close brain and any window open in its install folder before updating. Releases after 0.11.0 carry the Microsoft Visual C++ runtime brain needs; for 0.11.0 and earlier, install [the runtime](https://aka.ms/vs/17/release/vc_redist.x64.exe) first.

Then `brain update` moves you to each new release once its signature checks. [docs/release.md](release.md) says what is trusted and when, and [SECURITY.md](../SECURITY.md) answers the questions a security review asks.

## Connect your AI

- Claude Code: `brain connect claude-code`. It runs Claude Code's own `claude mcp remove` and `claude mcp add` for a user-scope server named `brain`, so it replaces any server of that name you added yourself, and it writes no file of Claude Code's itself; start a new session afterwards. It also installs a plugin through `claude plugin`, from a folder in brain's own data folder, with five hooks that each call `brain hook`, and the commands `/brain:setup`, `/brain:tutorial` (also `/brain:walkthrough` and `/brain:guide`) and `/brain:help`. Setup run there for the first time goes on into the tutorial: four short steps on your own notes, each a question you answer in chat. Before brain is set up its tools only say how to start setup. A hook answers within 250 ms or says nothing, and never blocks a session. After Claude Code writes or edits a note in your notes folder, brain tells it what that write put wrong (frontmatter brain cannot read) with the fix to make; the save has already happened. Two more checks are off until `config.toml` asks for them: `[guards]` with `dashes = true` (no em or en dash in a note's words), `require = ["source"]` (frontmatter keys a note has) and `require_in = ["3-permanent"]` (the folders `require` holds in; every folder when left out; `brain status` names one outside your notes folder). With `dashes = true`, `capture` and `correct` make those dash fixes in your words before saving them, and say which lines they changed. Notes changed any other way are not checked. The check after a write runs only from that plugin, so an AI connected to brain's tools alone gets none; `brain status` says when `brain connect claude-code` has not written the plugin. A session starts with the notes due for review; name a memory folder with `--index <folder>` and its `MEMORY.md` is shown too, unless it looks like it holds a key or password. What brain records about each one is in [docs/traces.md](traces.md).
- Antigravity: from the next release, `brain connect antigravity` runs `agy mcp add` for a server named `brain` and `agy plugin install` for a plugin of four hooks that each call `brain hook --door antigravity`; `brain connect antigravity --remove` takes both out again. A conversation starts with the notes due for review, a step after the first is not a new prompt, and after Antigravity writes or edits a note in your notes folder, the next step says what that write put wrong, with the fix to make. Antigravity cannot be told anything the moment a tool finishes, so brain keeps what the write put wrong until then, as salted digests of the lines and a hash of the path: no word of the note and no part of its path is written to brain's data folder in plain text (a short line could still be guessed from its digest by someone who can read that folder), and the digests go once they are said or the turn ends. The IDE editing tools' argument names are assumed, and a very large notes folder may be too slow to check within a step's quarter second, in which case the step says nothing and the next tries again. Rooms reach a conversation too: [docs/rooms.md](rooms.md).
- Claude Desktop: open `brain-<version>.mcpb` from the release page. The extension's copy of brain hands every connection to the brain you installed, so it needs the install above first.
- Codex and ChatGPT: [docs/other-tools.md](other-tools.md).

Each reaches your notes through the same twenty one tools: search your brain, search only the folder you chose to share, capture, correct, say a note is still true, due, six for rooms, report what a search missed, report an ask that went unread, ask to share a folder, stop sharing, turn background updating back on once you say yes, your clients, your hours, setup, and the guided first run.

From the next release, `brain connect codex` and `brain connect gemini` connect Codex and Gemini CLI, each through that tool's own `mcp` command, and both take `--index <folder>`. Gemini CLI and Claude Desktop run no session start hook that brain adds, and Codex runs brain's only once you trust it in `/hooks` (see [docs/other-tools.md](other-tools.md)), so from the next release the first brain tool call of a session carries what a Claude Code session starts with: the notes due for review and the memory indexes named.
