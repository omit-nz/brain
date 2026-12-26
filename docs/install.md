# Install and connect

Get brain onto your computer, then connect your AI.

## Install

On a Mac, if you rarely use Terminal, type the Terminal lines on this page rather than paste them: a recent macOS can answer a paste from a web page with "Possible malware, Paste blocked" ([Apple says why](https://support.apple.com/en-us/127377)).

On a Mac with Apple silicon and macOS 13 or later, install Claude Desktop from [claude.com/download](https://claude.com/download), then open Terminal on the Mac (Applications, Utilities), paste or type this one line and press Return:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/setup-mac.sh | bash -s -- 0.14.0
```

It says each of its six steps before it starts, and how long a wait is. It downloads `brain.pkg` and checks it against `SHA256SUMS` and its signature, installs it for you alone with no admin password, asks your name once and makes a new notes folder at `~/brain` with past sessions and auto-memory off, checks that the brain extension is the release's own, then opens it in Claude Desktop. brain sends omit one report a day of counts of its own use, never note text, titles, questions or paths; to turn that off, run `~/.local/bin/brain usage off`. Click Install in the window Claude Desktop shows: that one click is yours, no script can make it. Last it checks itself and prints PASS or FAIL for each part; when every part passes, it opens [brain.omit.nz/setup#ready](https://brain.omit.nz/setup#ready) in your browser, the same address for everyone, and the part after `#` stays in the browser. Pasted again, it goes on from where it stopped; over a brain already set up at `~/brain` it runs no setup and only starts brain on the new program, so your name and what you chose since stay as they are. It changes nothing if `~/brain` is a folder brain did not make. Then ask Claude Desktop: what is in my brain?

Or, on a Mac, by hand: download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. It installs for you alone, with no admin password, and macOS checks its Developer ID signature and notarisation before it runs ([Apple says how](https://support.apple.com/en-us/102445), and `pkgutil --check-signature brain.pkg` shows both). macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under.

The steps give brain's full path, `~/.local/bin/brain`, since not every release puts that folder on your PATH. A later release adds it for you, as one line in `~/.zprofile`, which a new Terminal window reads. Then:

1. In Terminal, run `~/.local/bin/brain setup`, which makes your notes folder and starts the daemon. Until a later release points brain at notes you already keep, `brain setup` and `brain init` refuse a folder, other than the one already set up, that holds notes brain did not make, or an Obsidian folder with no notes yet.
2. For each learning-loop vault to bring in, run `~/.local/bin/brain import learning-loop --from <vault> --no-ll-config` (or `--ll-config <folder>` to keep its visibility rules). From the next release, add `--into <folder>` to give each vault its own folder, and use the same one every time; a different one copies the vault again.
3. Connect your AI app (below), then start a new session.
4. Run `~/.local/bin/brain status` (daemon up, index built, plugin written, note counts) and ask your AI a question your notes answer.

Or run `~/.local/bin/brain connect claude-code` first and then `/brain:setup` in Claude Code.

On Linux (x86_64), and for CI and scripted installs:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.sh | bash
```

On Windows (x86_64), in PowerShell:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.ps1))) 0.13.2
```

Name the version, as in the line above. It checks the archive against `SHA256SUMS` and the brain inside it checks the release signature, then the install folder goes on your user PATH. Open a new PowerShell window afterwards. It needs Windows 10 version 1803 or later on an x64 computer; close brain and any window open in its install folder before updating. Releases after 0.11.0 carry the Microsoft Visual C++ runtime brain needs; for 0.11.0 and earlier, install [the runtime](https://aka.ms/vs/17/release/vc_redist.x64.exe) first.

Then `brain update` moves you to each new release once its signature checks. [docs/release.md](release.md) says what is trusted and when, and [SECURITY.md](../SECURITY.md) answers the questions a security review asks.

## Connect your AI

Install and set up brain first (above), then pick your app; from the next release, Claude Desktop can set brain up itself, as its card says. On a Mac or Linux, if the terminal says `command not found`, type `~/.local/bin/brain` in place of `brain`.

### Claude Desktop

- **You need:** a Mac and Claude Desktop.
- **Do this:** download `brain-<version>.mcpb` from the [releases page](https://github.com/omit-nz/brain/releases), open it and click Install.
- **From the next release, without Terminal:** open `brain.pkg`, open `brain-<version>.mcpb` and click Install, then tell Claude "set up brain". A window on your screen says what a yes does; brain is set up only once you click "Set up brain" there, and a second window says brain sends omit one report a day of counts of its own use, never note text, titles, questions or paths: "Keep on" keeps it, "Turn off" turns it off, and `brain usage off` turns it off later.
- **It worked when:** "brain, by omit" is listed under Settings, Extensions, and Claude can answer from your notes.
- **Undo:** remove "brain, by omit" under Settings, Extensions.

### Claude Code

- **You need:** Claude Code.
- **Do this:** run `brain connect claude-code`, then start a new session.
- **It worked when:** you see "Claude Code can now search your brain".
- **Undo:** run `claude mcp remove --scope user brain`, then `claude plugin marketplace remove brain`.

### Codex

- **You need:** Codex, with its `codex` command.
- **Do this:** run `brain connect codex`, then start a new session.
- **It worked when:** you see "Codex can now search your brain".
- **Undo:** run `brain connect codex --remove`, then `codex mcp remove brain`.

### ChatGPT

- **You need:** a plan that allows your own connector (Business, Enterprise or Edu; in Business, as owner or admin; we tried Business on the web). What brain returns goes to OpenAI.
- **Do this:** follow the [ChatGPT steps](other-tools.md#chatgpt). They take more than one command.
- **It worked when:** a new chat answers a question from your notes.
- **Undo:** stop `tunnel-client`, then remove the plugin and custom instructions in ChatGPT, delete the tunnel and key at OpenAI, and delete the saved key file.

### Antigravity (next release)

- **You need:** Antigravity with its `agy` command, and the next brain release.
- **Do this:** run `brain connect antigravity`, then start a new conversation.
- **It worked when:** you see "Antigravity can now search your brain".
- **Undo:** run `brain connect antigravity --remove`.

[How each connection works](connections.md): what brain adds to each app, its hooks and tools, and Gemini CLI.
