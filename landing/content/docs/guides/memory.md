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

## What carries over

A correction can teach a bot what outcome you want, when it matters and why. “Use a more formal voice for this draft” stays with the draft. “For client proposals, keep the opening formal” can carry into another conversation. A more specific request wins for the current job.

Instructions normally appear only on matching topics. Explicit directions for every topic share a standing prompt budget. After an upgrade, existing pins start as topical because their original scope across topics was unknown. Restate any direction you want applied to every conversation. In Brain, **When relevant** marks a topical instruction. The matching step for pins runs locally.

A working lesson can depend on a particular model, an available tool or an explicit deadline. A model switch or a missing tool hides a matching dependency until it is available again. This applies to tagged lessons. Old notes without dependencies still need review. A rarely used preference stays eligible regardless of age.

## Optional semantic recall

Connect TypeSafe in **Settings → Providers** and set `memory_jev = true` under `[agent]` in the server's `config.toml`. Restart the server after editing the file. This setting is off by default and separate from tool evaluation.

With this enabled, RushDino sends the current request or Board goal and up to 128 eligible note excerpts to TypeSafe (Jev). These can include private notes. Pinned instructions stay out of the candidate list. Each note gets a separate relevance score, so a paraphrase can find an older note with no matching words.

When scores are uncertain or several notes match, Jev can recheck up to eight of those notes individually in one additional request. This helps distinguish an implied task from an exception to a preference. Both calls share a 900 ms deadline.

Editing a note preserves its conditions unless you ask to change them. You can remove a model, tool or deadline restriction without rewriting the note. Editing a standing instruction keeps it active across topics unless you narrow it.

Chat and Board limit note content and topics to 16,000 characters combined. When the full set exceeds either limit, keyword matches take priority. Up to 32 representatives of different topics help older subjects stay discoverable, then recent notes fill the remaining space. A topic outside the shortlist can still be missed. Outside channels consider only their own recent lessons. Explicit directions in the current request take precedence over recalled preferences.

If credentials are detected in the ranking input, the key is missing or Jev times out, local recall still works. Chat and Board favor longer matching phrases and handle Vietnamese names typed without accents. Local matching can miss paraphrases and exceptions. Explicit searches remain local. Dreaming does not call Jev.

## Correct a memory

Tell the bot what changed or ask it to forget the old preference. A bot checks the saved version before editing a working note. Direct operator instructions retain the source message. A lesson inferred by a bot cannot replace a pinned instruction. Removing a note from recall does not erase chat history or previous versions.

Earlier versions also kept derived memories and guidance. An upgrade turns the ones still in use into ordinary notes for the same readers and removes the rest.

**Brain → Memory** shows it all in one look: **Your Instructions**, then **What Bots Remember**, with one line for the whole team, each bot and each Space. Open a line to read its notes, or a note for its details; search looks through all of them. An instruction you replaced stays under **No Longer Used**. Open **Brain → History** to inspect maintenance changes and undo eligible edits. Review individual outside conversations on **Channels**.

## Work on the Board

Workers receive a limited selection of notes from a verified source. Access depends on the original conversation, the assigned bot and its current permissions. Reviewers check the agreed assignment and submitted evidence separately. Task progress, review feedback and previous submissions stay on the Board.

For a verified local assignment, a bot reviewer can identify a reusable practice when asking for a correction. On the next revision, the same reviewer must identify that practice and point to new evidence of the fix before the assigned bot can learn it. The note contains the practice only. A rejection, routine approval or change of scope alone teaches nothing. Outside chats, group tasks and human approvals do not create these private Board lessons.

Use a bot profile for recurring responsibilities, a skill for reusable procedures and a Space for shared files. Versioned policies remain separate from notes. [Dreaming](dreaming.md) maintains saved memory.
