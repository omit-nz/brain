# Start

From nothing to your notes and your AI history in brain, on your own.

## 1. Install

On a Mac with Apple silicon: download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it.

On Windows (x86_64), in PowerShell, with the newest version from the releases page in place of 0.13.2:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.ps1))) 0.13.2
```

Then open a new PowerShell window, so it finds `brain`.

On Linux (x86_64): the one line in [install.md](install.md).

If a new window still does not find `brain` on a Mac, type its whole path: `~/.local/bin/brain`.

## 2. Set up

Run `brain setup`. It makes your notes folder.

On a Mac it starts brain too. On Windows and Linux, run `brain daemon` in a terminal and leave it open: it keeps brain up to date as your notes change.

From the next release, `brain setup` run in a terminal goes on into step 4 by itself.

## 3. Ask for your exports

Each comes by email, from minutes to a day later, so ask for all three now.

- ChatGPT: Settings, Data controls, Export data.
- Claude: Settings, Privacy, Export data.
- Gemini: Google Takeout, My Activity, Gemini Apps alone, in JSON.

ChatGPT's export leaves out what ChatGPT remembers about you. Copy it by hand: Settings, Personalization, Memory, Manage. Paste every line into a text file.

Gemini's saved info is in no Takeout. Copy it from gemini.google.com/saved-info into a text file.

## 4. Bring them in

From the next release: run `brain import guided`.

It shows each step again, asks for each file, and imports it.

Drag a file into the window, or type its path.

Press Enter for one that has not come yet. It ends with the one command to run when the email arrives.

Run it again whenever you like: what is already in brain is said to be, and Enter keeps it.

Type `none` for the memories if there are none, and `skip` for any of the three you do not use.

## Then

Connect your AI: [install.md](install.md) for Claude, [other-tools.md](other-tools.md) for Codex and ChatGPT.
