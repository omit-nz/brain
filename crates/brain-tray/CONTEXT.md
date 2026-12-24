# brain-tray

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-platform`.

## Process

The tray icon, a second program. It first asks whether there is somewhere to show the icon (on Linux, a StatusNotifierWatcher with a host registered) and only then takes `tray.lock`, which it holds while the icon shows, so screen context can be recorded only while a person can see that it is; where there is nowhere, or no longer, it exits and the lock is free. It talks to brain only by running `brain` commands. It holds one shortcut that marks this moment, only while screen context is on, and lets it go when that goes off or cannot be read; on Wayland it never asks for it, since it could never fire. The tray and its event loops are in `brain-platform` behind the `gui` feature, which only `brain-tray` turns on, and releases build it in its own cargo run, so `brain` links no GUI library.

## Outputs

The `brain-tray` program, and the library in `src/lib.rs` that its tests drive; no other crate builds on it.

## Check

`scripts/test.sh -p brain-tray`
