---
title: "Memory & Knowledge"
description: "How to keep, change and forget working preferences without sharing them across unrelated chats."
---

Tell a bot what you want it to remember. For example, “When we prepare a script, use short spoken sentences.” If a change is just for today's draft, say so. A current request can narrow a recurring format without permanently changing the bot's job.

## Where a note applies

- **Bot** keeps working notes for one bot.
- **Workspace** holds information intentionally shared for internal work.
- **Space** holds decisions that apply to a particular project.
- **Conversation** keeps agreements in one conversation. An outside chat has its own shared notes. Its speaking bots can maintain them, while observers can read them. Only an operator or staff message can authorize changes to its standing instructions.

In a private chat, relevant notes are retrieved alongside applicable pinned instructions. Ask the bot to look up older details if needed. A Telegram DM paired with the operator can use personal memory. A public group, an unpaired DM or a forwarded message cannot grant personal authority.

## Optional semantic recall

Connect TypeSafe in **Settings → Providers** and set `memory_jev = true` under `[agent]` in the server's `config.toml`. Restart the server after editing the file. This setting is off by default and separate from tool evaluation.

With this enabled, RushDino sends the current request or Board goal and up to 128 eligible note excerpts to TypeSafe (Jev). These can include private notes. Pinned instructions stay out of the candidate list. Each note gets a separate relevance score, so a paraphrase can find an older note with no matching words.

When scores are uncertain or several notes match, Jev can recheck up to eight of those notes individually in one additional request. This helps distinguish an implied task from an exception to a preference. Both calls share a 900 ms deadline.

Chat and Board limit note content and topics to 16,000 characters combined. When the full set exceeds either limit, keyword matches take priority, then recent notes fill the remaining space. Outside channels consider only their own recent lessons. Explicit directions in the current request take precedence over recalled preferences.

If credentials are detected in the ranking input, the key is missing or Jev times out, local recall still works. Chat and Board favor longer matching phrases and handle Vietnamese names typed without accents. Local matching can miss paraphrases and exceptions. Explicit searches remain local. Dreaming does not call Jev.

## Correct a memory

Tell the bot what changed or ask it to forget the old preference. A bot checks the saved version before editing a working note. Direct operator instructions retain the source message. A lesson inferred by a bot cannot replace a pinned instruction. Removing a note from recall does not erase chat history or previous versions.

Use **Brain → Memory** to review notes and pinned instructions. Open **History** to inspect maintenance changes and undo eligible edits. Review individual outside conversations on **Channels**.

## Work on the Board

Workers receive a limited selection of notes from a verified source. Access depends on the original conversation, the assigned bot and its current permissions. Reviewers check the agreed assignment and submitted evidence separately. Task progress, review feedback and previous submissions stay on the Board.

Use a bot profile for recurring responsibilities, a skill for reusable procedures and a Space for shared files. Versioned policies remain separate from notes. [Dreaming](dreaming.md) maintains saved memory.
