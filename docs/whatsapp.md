# WhatsApp

Planned for the next release: none of this is in a published release yet.

brain can link to your WhatsApp account as one more linked device and keep your chats as notes. This needs macOS, and nothing happens until you ask for it: ask your AI tool to link WhatsApp, or run `brain whatsapp link`.

WhatsApp's terms bar unofficial apps like this one. Your account can be warned, restricted or banned, and brain cannot promise otherwise.

**Before you link.** Try it on a spare number and phone first, for a week with no warning, before the number your work depends on. If anyone's messages must not reach your AI tool, such as a client whose agreement with you does not allow it, hold them first: `brain whatsapp hold --number <number with the country code>`. That keeps out their own chat and what they write in groups ([Limits](limits.md) says when it can come late).

**Linking.** A system window says what will be read and asks you. brain then shows a code to scan with your phone, and after the scan a window lists your chats so you can tick the ones to keep out. Nothing becomes a note until you have answered.

**What is read.** Your direct and group chats, what you send and what others send you, and that calls came in. You get recent history, not everything. Disappearing messages are kept. The people you chat with are not asked or told; brain shows you a message you can copy and send them, and never sends it itself. brain sends no message and no reaction, marks nothing read or played, and shows no typing or online state. It does send what the connection itself needs, delivery receipts among them, so a sender may see a message as delivered while only brain is online.

**What a note holds.** Each chat becomes one note a day under `whatsapp/` in the folder AI writes are saved in, private and kept out of git. A message reads as a time, a name and its words. Photos, videos, documents and other media are named and never downloaded, and a call reads as a line saying whether it was voice or video and from whom. Your AI tool searches these notes, and what it reads of them goes where its model runs, as with any of your notes. The link's keys are kept in brain's store, encrypted under a key in your Keychain. The words of your messages are not encrypted, in the store or in the notes.

**Changes.** A message its sender edits or deletes for everyone changes in the note too, and the words it had leave brain's store, search and traces, though copies brain made of its own records may still hold them. A delete for everyone also takes what your past AI sessions quoted of it ([Limits](limits.md) says what is found). Delete for me changes nothing. A note you change, move or delete is left alone, and `brain whatsapp status` counts the ones that may still have such words; `brain whatsapp resume <chat> <day>` archives what stands in its place and writes the day again.

**Voice notes** need `brain meet`, which writes them out on your Mac in English; brain keeps no copy of their audio. Releases do not carry `brain meet` yet: from a checkout, `scripts/install-meet.sh` builds and installs it (macOS 26 on Apple silicon). Without it a voice note reads as not transcribed, and is written out once you install it.

**Keeping chats out.** `brain whatsapp hold <chat>` keeps a chat out and deletes what brain had of it, what your past AI sessions quoted of it included. Or ask your AI tool: asked there, the hold takes effect at once and a system window asks before anything is deleted. `brain whatsapp unlink` signs brain out and deletes the link's keys, then a system window asks whether to delete everything brain stored of your chats: every message, the saved names, the notes it wrote and what your past AI sessions quoted. A yes deletes it as a hold of each chat would, and holds none of them; a no, a closed window or no answer keeps all of it. Your holds stay either way. Your AI tool can ask for the unlink, and cannot answer the window.

**What leaves your computer.** Once you link WhatsApp, the daemon also connects to WhatsApp: for the link itself, for a version number from `web.whatsapp.com`, and, from WhatsApp's media hosts, for the audio of voice notes and any history too big to come over the link.
