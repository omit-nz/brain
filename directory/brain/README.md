# brain: Claude memory for your business

Your AI remembers your business, so you can give it more work.

## You want Claude to take work off you

You want to say "write the quote" or "answer this client", and get it done your way.

## Today, you repeat yourself to Claude

Your prices are in your head. Your clients are in old chats. Last month's decision is in a document somewhere.

So you explain it all again, or Claude guesses. You check the answer and fix it. The work comes back to you.

## Stop repeating yourself: Claude remembers your prices, clients and decisions

Tell brain your prices once. When you ask for a quote, Claude looks them up, with what you agreed with that client.

You decide something in a chat. Claude offers to keep it. Next week, it can find it.

## Private, open source memory on your own computer

brain, by omit, keeps your business notes as plain files in a folder you own. The search runs on your computer. The notes Claude reads go to Claude as part of your conversation.

## How it works

1. You tell it what matters: a price, a client, a decision.
2. Claude is told to search these notes before it answers or writes about your work.
3. When a chat settles something worth keeping, Claude offers to save it. Claude saves no note from a chat without your yes.

When no note answers a question, brain says so.

## Start: install brain, then add this plugin

This plugin does not contain brain. Install it first, on a Mac with Apple silicon (`brain.pkg`) or Linux (x86_64), from the [install guide](https://github.com/omit-nz/brain/blob/main/docs/install.md). Run `~/.local/bin/brain setup`, which makes your notes folder. It also copies Claude Code's memory into your notes and reads your past 90 days of Claude Code sessions, on your computer. What it finds can go to Claude in a search. To leave both out, run `~/.local/bin/brain setup --memory off --sessions off` in its place. Then add this plugin and start a new Claude Code session from a new Terminal window. The plugin runs `brain` by name, so `~/.local/bin` must be on your PATH. On Linux, keep `brain daemon` running so your new notes become searchable.

If you already ran `brain connect claude-code`, you do not need this plugin: with both, Claude gets every brain tool twice.

brain is pre-1.0 and early. The limits we have found are [written down](https://github.com/omit-nz/brain/blob/main/docs/limits.md).

## What runs and what is sent

The plugin starts `brain mcp` on your computer and adds one skill that says when to use it. It has no hooks. What Claude reads from your notes goes to Claude as part of your conversation. brain downloads the model that runs its search from Hugging Face on first use, and checks GitHub for updates and installs them. It sends omit one report a day that counts its own use. The report never holds note text, titles, questions or paths. That is on by default, and `brain usage off` turns it off.
