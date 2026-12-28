# brain

brain holds your own notes on your computer and lets Claude search them and save to them.

## Install brain first

This plugin does not contain brain. Install it from the [install guide](https://github.com/omit-nz/brain/blob/main/docs/install.md) (`brain.pkg` on a Mac with Apple silicon) and set it up. Then add this plugin. If you already ran `brain connect claude-code`, you do not need this plugin: with both, Claude gets every brain tool twice.

## What runs and what is sent

The plugin starts `brain mcp` on your computer and adds one skill that says when to use it. It has no hooks. What Claude reads from your notes goes to Claude as part of your conversation. brain downloads the model that runs its search from Hugging Face on first use, and checks GitHub for updates. It sends omit one report a day of counts of its own use, never note text, titles, questions or paths. That is on by default, and `brain usage off` turns it off.
