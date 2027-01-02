# Install and connect

Get brain onto your computer, then connect your AI.

## Install

An app registry may offer brain as a `.mcpb` download. That file is for a Mac (Apple silicon) only and needs `brain.pkg` first; on Linux and Windows, use the steps for your system below.

On a Mac (Apple silicon): download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. It installs for you alone, with no admin password, and macOS checks its Developer ID signature and notarisation before it runs ([Apple says how](https://support.apple.com/en-us/102445), and `pkgutil --check-signature brain.pkg` shows both). macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under.

Type the Terminal lines below rather than paste them if you rarely use Terminal: a recent macOS can answer a paste from a web page with "Possible malware, Paste blocked" ([Apple says why](https://support.apple.com/en-us/127377)).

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
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.ps1))) 0.14.0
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

- **You need:** Codex, with its `codex` command, or on a Mac the ChatGPT desktop app, which carries one (from the next release).
- **Do this:** run `brain connect codex`, then start a new session.
- **It worked when:** you see "Codex can now search your brain".
- **Undo:** run `brain connect codex --remove`. On 0.14.0 and earlier, also run `codex mcp remove brain`.

### ChatGPT

- **You need:** a plan that allows your own connector (Business, Enterprise or Edu; in Business, as owner or admin; we tried Business on the web). What brain returns goes to OpenAI.
- **Do this:** follow the [ChatGPT steps](other-tools.md#chatgpt). They take more than one command.
- **It worked when:** a new chat answers a question from your notes.
- **Undo:** stop `tunnel-client`, then remove the plugin and custom instructions in ChatGPT, delete the tunnel and key at OpenAI, and delete the saved key file.

### Other apps

- **You need:** a Mac or Linux, and an app that can run a local MCP server, such as Gemini CLI, Cursor, opencode or goose. This opens your whole brain to it.
- **Do this:** follow [the steps for your app](other-tools.md#other-apps).
- **It worked when:** the app shows a call to brain's search while it answers from your notes.
- **Undo:** remove the `brain` server from the app, as its steps say.

### Antigravity (next release)

- **You need:** Antigravity with its `agy` command, and the next brain release.
- **Do this:** run `brain connect antigravity`, then start a new conversation.
- **It worked when:** you see "Antigravity can now search your brain".
- **On 0.14.0 and earlier:** [add it by hand](other-tools.md#antigravity-by-hand). No connection has been seen that way yet. To undo that, run `agy mcp remove brain`.
- **Undo:** run `brain connect antigravity --remove`.

[How each connection works](connections.md): what brain adds to each app, its hooks and tools, and Gemini CLI.

## Removing brain

However you remove it, brain no longer stops a secret you paste into Claude Code.

On a Mac, run `brain uninstall` in a terminal. It lists what it will remove and what it keeps, and removes nothing until you answer yes. It takes out the login item and the daemon it runs, what `brain connect` added to Claude Code, Codex, Gemini CLI and Antigravity, a Zernio key and team sync's keys in your keychain, brain's program files and the call recorder (`brain-meet`), `~/.local/bin/brain` when it links to this install, and the installer's PATH line in `~/.zprofile`. It stops a running `brain remote`. While `brain meet` records a call or writes one up, it removes nothing and asks you to end that first. It removes nothing while brain is updating either. It looks for Claude Code and Codex in their usual folders, in the ones `CLAUDE_CONFIG_DIR` and `CODEX_HOME` name in that terminal, and in folders beside the usual ones, such as `~/.claude-work`, whose settings name this brain, and lists them all before you answer. A folder there whose name says it is a copy, such as `~/.claude.bak`, is left as it is and named. If you connected one in a folder it does not list, answer no and run it again with that variable set. Where two Codex folders link to one `AGENTS.md`, brain's lines stay in it while the other folder's `brain` server runs another program, when that folder's name says it is a copy and its settings do not name this brain, or when brain cannot tell. The PATH line stays while `~/.local/bin` holds anything else, because another program there, such as Claude Code's own `claude`, may rely on it. Your notes, brain's records, data and settings stay. If a step fails, do what it says and run the command it gives you again; brain's program files are the last thing to go. Anything you put in brain's `bin`, `claude-plugin` or `agy-plugin` folder stays, and `brain uninstall` names it. If you turned `brain memory trim on`, run `brain memory trim undo` first. Remove a Claude Desktop extension inside Claude Desktop.

By hand, disconnect your AI apps first. Check that what you stop or remove is this brain's and not another's: from `/`, outside any project, `claude mcp get brain` and `codex mcp get brain` show what each server runs, `claude plugin marketplace list` shows which folder the plugin comes from, and for Gemini CLI and Antigravity the `brain` entry in `~/.gemini/settings.json` and `~/.gemini/config/mcp_config.json` does.

- Claude Code: `claude mcp remove --scope user brain`, `claude plugin uninstall brain@brain`, `claude plugin marketplace remove brain`. Each sees one settings folder: if you also connected brain with `CLAUDE_CONFIG_DIR` set (`CODEX_HOME` for Codex), run them again with it set.
- Codex: `brain connect codex --remove`. Or `codex mcp remove brain`, then take the lines from `<!-- brain:begin -->` to `<!-- brain:end -->` out of `~/.codex/AGENTS.md` and the hooks that run this brain out of `~/.codex/hooks.json`.
- Gemini CLI: `gemini mcp remove --scope user brain`.
- Antigravity: `brain connect antigravity --remove`. Or `agy mcp remove brain` and `agy plugin uninstall brain`.
- A Zernio key, if you connected one: the `nz.omit.brain.feed` item in this computer's secret store (Keychain Access on a Mac, Credential Manager on Windows, your keyring on Linux). Each brain has its own: its account is `zernio-key.` and the first 16 characters of the SHA-256 of its data folder's path. On a Mac, `printf %s "<data folder>" | shasum -a 256` prints it; on Linux, `printf %s "<data folder>" | sha256sum`. Write the data folder out in full, with `$HOME` and never `~`, which the shell leaves as it is inside quotes. On Windows, in PowerShell: `-join ([Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes("$env:LOCALAPPDATA\omit\brain\data")) | % { $_.ToString('x2') })`.

Then:

- Mac: `~/Library/LaunchAgents/nz.omit.brain.plist` is this brain's only if the program it runs is in this brain's `bin` folder. If it is, delete it, running `brain stop` first when the `path` that `launchctl print gui/$(id -u)/nz.omit.brain` shows is that file. Delete `~/.local/bin/brain` only if `ls -l` shows it links into that `bin` folder. Then delete, in `~/Library/Application Support/nz.omit.brain`, the `bin`, `claude-plugin` and `agy-plugin` folders and the file `plugins/meet/brain-meet`. The rest of that folder is your records, settings and downloaded models. Delete the line ending `# added by brain.pkg` in `~/.zprofile` only if nothing else is in `~/.local/bin`.
- Linux: stop `brain daemon` where it runs, then delete `~/.local/bin/brain`, if `ls -l` shows it links into this brain's `bin` folder, and the `bin`, `claude-plugin` and `agy-plugin` folders in `~/.local/share/brain` (under `XDG_DATA_HOME` if you set it). The rest of that folder is your records and downloaded models; settings are in `~/.config/brain`.
- Windows: stop `brain daemon`, delete the folder the installer put brain in and take that folder off your user PATH. In `%LOCALAPPDATA%\omit\brain\data`, delete the `claude-plugin` and `agy-plugin` folders; the rest of that folder is your records and downloaded models. Settings are in `%APPDATA%\omit\brain\config`.
