A vault is recognised by its folder's identity first, then its path, then the id in `.brain` (`vaults::look`), and one path belongs to one vault: a vault moved onto another's path takes it.
Where none of those settles it, `brain init` and `brain setup` ask; a typed no to "is this your notes folder, moved?" starts a fresh record and leaves the old one.
While the daemon runs on macOS it finds a renamed or moved folder by its identity, moves the record, the config and the guards' full paths with it, and says so once.
It never follows into a Trash.
A link left where the folder was counts as moved, and no pass reads through it.
Linux and Windows do not follow; `brain init` in the new place does.
The follow ledger and its archive key on the vault id (`import::rekey`), and keep the current path for a release that compares paths alone.
