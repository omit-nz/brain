# Install and connect

Get brain onto your computer, then connect Claude.

## Install

On a Mac (Apple silicon): download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. It installs for you alone, with no admin password, and macOS checks its Developer ID signature and notarisation before it runs ([Apple says how](https://support.apple.com/en-us/102445), and `pkgutil --check-signature brain.pkg` shows both). macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under. The installer also adds `~/.local/bin` to the PATH in `~/.zprofile`, which zsh, the Mac's own default shell, reads in a new Terminal window. If your shell is bash, or you set `ZDOTDIR`, add it to the profile your shell reads. Then:

1. Run `brain setup`, which makes your notes folder and starts the daemon. Until a later release points brain at notes you already keep, `brain setup` and `brain init` refuse a folder, other than the one already set up, that holds notes brain did not make, or an Obsidian folder with no notes yet.
2. To bring in a learning-loop vault, run `brain import learning-loop --from <vault>`. Bring in one vault only: a second one replaces the first one's copy of any note at the same path.
3. Connect your AI app (below), then start a new session.
4. Run `brain status` (daemon up, index built, plugin written, note counts) and ask your AI a question your notes answer.

Or run `brain connect claude-code` first and then `/brain:setup` in Claude Code.

On Linux (x86_64), and for CI and scripted installs:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.sh | bash
```

Then `brain update` moves you to each new release once its signature checks. [docs/release.md](release.md) says what is trusted and when, and [SECURITY.md](../SECURITY.md) answers the questions a security review asks.

## Connect your AI

- Claude Code: `brain connect claude-code`. It runs Claude Code's own `claude mcp remove` and `claude mcp add` for a user-scope server named `brain`, so it replaces any server of that name you added yourself, and it writes no file of Claude Code's itself; start a new session afterwards. It also installs a plugin through `claude plugin`, from a folder in brain's own data folder, with five hooks that each call `brain hook`, and the commands `/brain:setup`, `/brain:tutorial` (also `/brain:walkthrough` and `/brain:guide`) and `/brain:help`. Setup run there for the first time goes on into the tutorial: four short steps on your own notes, each a question you answer in chat. Before brain is set up its tools only say how to start setup. A hook answers within 250 ms or says nothing, and never blocks a session. After Claude Code writes or edits a note in your notes folder, brain tells it what that write put wrong (frontmatter brain cannot read) with the fix to make; the save has already happened. Two more checks are off until `config.toml` asks for them: `[guards]` with `dashes = true` (no em or en dash in a note's words), `require = ["source"]` (frontmatter keys a note has) and `require_in = ["3-permanent"]` (the folders `require` holds in; every folder when left out; `brain status` names one outside your notes folder). With `dashes = true`, `capture` and `correct` make those dash fixes in your words before saving them, and say which lines they changed. Notes changed any other way are not checked. The check after a write runs only from that plugin, so an AI connected to brain's tools alone gets none; `brain status` says when `brain connect claude-code` has not written the plugin. A session starts with the notes due for review; name a memory folder with `--index <folder>` and its `MEMORY.md` is shown too, unless it looks like it holds a key or password. What brain records about each one is in [docs/traces.md](traces.md).
- Claude Desktop: open `brain-<version>.mcpb` from the release page. The extension's copy of brain hands every connection to the brain you installed, so it needs the install above first.
- Codex and ChatGPT: [docs/other-tools.md](other-tools.md).

Each reaches your notes through the same twenty two tools: search your brain, search only the folder you chose to share, capture, correct, say a note is still true, due, six for rooms, report what a search missed, report an ask that slipped, ask to share a folder, stop sharing, turn background updating back on once you say yes, your clients, your hours, what is open in the work graph, setup, and the guided first run.

## Removing brain

On a Mac, run `brain uninstall` in a terminal. It lists what it will remove and what it keeps, and removes nothing until you answer yes. It takes out the login item, what `brain connect` added to Claude Code and Codex, a Zernio key in your keychain, brain's program files and the call recorder (`brain-meet`), `~/.local/bin/brain` when it links to this install, and the installer's PATH line in `~/.zprofile`. The PATH line stays while `~/.local/bin` holds anything else, because another program there, such as Claude Code's own `claude`, may rely on it. Your notes, brain's records, data and settings stay. If a step fails, do what it says and run the command it gives you again; brain's program files are the last thing to go. Anything you put in brain's `bin` or `claude-plugin` folder stays, and `brain uninstall` names it. If you turned `brain memory trim on`, run `brain memory trim undo` first. Remove a Claude Desktop extension inside Claude Desktop.

By hand, disconnect your AI apps first. Check that what you stop or remove is this brain's and not another's: from `/`, outside any project, `claude mcp get brain` and `codex mcp get brain` show what each server runs, and `claude plugin marketplace list` shows which folder the plugin comes from.

- Claude Code: `claude mcp remove --scope user brain`, `claude plugin uninstall brain@brain`, `claude plugin marketplace remove brain`.
- Codex: `codex mcp remove brain`, and take the lines from `<!-- brain:begin -->` to `<!-- brain:end -->` out of `~/.codex/AGENTS.md` (`brain connect codex --remove` does this part).
- A Zernio key, if you connected one: the `nz.omit.brain.feed` item in this computer's secret store (Keychain Access on a Mac, Credential Manager on Windows, your keyring on Linux). Each brain has its own: its account is `zernio-key.` and the first 16 characters of `printf %s "<data folder>" | shasum -a 256`. Write the data folder out in full, with `$HOME` and never `~`, which the shell leaves as it is inside quotes.

Then:

- Mac: `~/Library/LaunchAgents/nz.omit.brain.plist` is this brain's only if the program it runs is in this brain's `bin` folder. If it is, delete it, running `brain stop` first when the `path` that `launchctl print gui/$(id -u)/nz.omit.brain` shows is that file. Delete `~/.local/bin/brain` only if `ls -l` shows it links into that `bin` folder. Then delete, in `~/Library/Application Support/nz.omit.brain`, the `bin` and `claude-plugin` folders and the file `plugins/meet/brain-meet`. The rest of that folder is your records, settings and downloaded models. Delete the line ending `# added by brain.pkg` in `~/.zprofile` only if nothing else is in `~/.local/bin`.
- Linux: stop `brain daemon` where it runs, then delete `~/.local/bin/brain`, if `ls -l` shows it links into this brain's `bin` folder, and the `bin` and `claude-plugin` folders in `~/.local/share/brain` (under `XDG_DATA_HOME` if you set it). The rest of that folder is your records and downloaded models; settings are in `~/.config/brain`.
- Windows: there is no installer yet. Stop `brain daemon` and delete the folder you unpacked the release into. Records are in `%LOCALAPPDATA%\omit\brain\data` and settings in `%APPDATA%\omit\brain\config`.
