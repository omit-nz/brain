# brain

brain holds your own notes on your computer and lets Claude search them and save to them.

## Install brain first

This plugin does not contain brain. Install it from the [install guide](https://github.com/omit-nz/brain/blob/main/docs/install.md) (`brain.pkg` on a Mac with Apple silicon) and set it up. Then add this plugin. If you already ran `brain connect claude-code`, you do not need it.

## What runs and what is sent

The plugin starts `brain mcp` on your computer and adds one skill that says when to use it. It has no hooks. What Claude reads from your notes goes to Claude as part of your conversation. brain can send omit one report a day of counts of its own use, never note text, titles, questions or paths. `brain usage off` turns that off.
