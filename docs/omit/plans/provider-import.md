# Provider import plan

**Goal:** `brain import chatgpt|claude|gemini <export> [--memory <file>]` writes one note per conversation under `ai-history/<provider>/`, and one memory note per provider, the same bytes every time.

**Design:** pure parsers (`crates/brain/src/import/provider/{chatgpt,claude,gemini}.rs`) give `Conversation`s; `render.rs` makes the notes (UTC dates, ids and names hashed from the provider's id); `write.rs` writes only new notes or ones brain wrote and nobody has since changed (a hash of the whole note sits in its frontmatter). `read.rs` reads a zip, a folder or one file. No network, no model call.

## Where each format comes from

None of the three providers publishes a schema for its export. Read on 16 Dec 2026, no real export opened; the shapes below are from the providers' help pages and from parsers and write-ups of real exports (secondary). The importer therefore names what it does not know in its summary instead of dropping it: unknown content types, block types, roles and senders, and Gemini records whose title is not `Prompted ...`. Each parser reads both shapes where sources disagree.

| Provider | Official source (verified) | Shape read from (secondary, not verified by the provider) |
| --- | --- | --- |
| ChatGPT | https://help.openai.com/en/articles/7260999-exporting-your-chatgpt-history-and-data (flow, zip, numbered files); https://help.openai.com/en/articles/9106926-transfer-exported-conversations-between-chatgpt-accounts (numbered `conversations-NNN.json`) | `conversations.json` as a list; each conversation a `mapping` tree walked from `current_node` up by `parent`: https://www.chatexports.com/blog/chatgpt-conversations-json-format-developer-guide, https://whychose.com/seo/chatgpt-conversations-json-format, https://modelbrain.net/articles/export-chatgpt-conversations.html, https://raw.githubusercontent.com/sanand0/chatgpt-to-markdown/main/chatgpt-to-markdown.js |
| Claude | https://support.claude.com/en/articles/9450526-export-your-claude-data (flow, split zips); https://support.claude.com/en/articles/12123587-import-and-export-your-memory-from-claude (memory by copy) | `conversations.json` with `chat_messages` (`sender`, `text`, `content` blocks, `parent_message_uuid`) and `memories.json`: https://dev.to/ashimanski/reading-claudes-conversationsjson-branches-artifacts-and-a-node-script-to-markdown-5a8d, https://portable-ai-memory.org/providers/anthropic/, https://gist.github.com/Londeren/6b337c9d90023219293839722d31118e |
| Gemini | https://support.google.com/gemini/answer/16920332 (Takeout: My Activity, Gemini Apps) | `MyActivity.json` records (`title` "Prompted ...", `safeHtmlItem`, `details` links `/app/<id>`, or `details` Request and Response): https://raw.githubusercontent.com/DanelSchwartz/Gemini-Archive/main/gemini_exporter/takeout.py, https://portable-ai-memory.org/providers/google/ |

## What is in the export, and what is not

- ChatGPT: no saved memories (OpenAI's transfer page lists memories among what an export does not carry). Custom instructions are said to be in the export, in an unnamed file, so they are not read: they come in pasted.
- Claude: `memories.json` (global text and per-project text) is read when present; secondary sources only.
- Claude attachments and files, and ChatGPT image and audio parts, are not read; ChatGPT parts without words are named in the summary.
- Gemini: saved info is in no Takeout product; Gems are under the separate "Gemini" product and are not read. Activity in HTML is refused with what to choose in Takeout.
- Memories the person copies from a settings page go in with `--memory <file>`: that is the one route that holds for all three.

## Tests

Parser unit tests on made-up JSON, render and write tests (second run changes nothing; an edited note, a note with a line added to its frontmatter, and a file brain did not write are kept; a credential is withheld), and CLI tests that import made-up zips for each provider, with Windows-style entry names.

## Open until a real export is seen

The first real ChatGPT, Claude and Gemini exports decide whether the summary's "kinds brain does not know" line stays empty. A real export, once seen, is reduced to a made-up fixture of the same shape before it is added.
