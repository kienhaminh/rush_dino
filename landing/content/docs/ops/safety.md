---
title: "Safety & Guardrails"
description: "How RushDino protects your host with scoped permissions, sandboxing, and an automatic reviewer."
---

Because RushDino bots can read files, run commands, and use tools on your host, the runtime enforces clear boundaries around what they can do autonomously.

## Automatic review instead of approval prompts

RushDino never stops to ask you for permission. When a bot needs more than its sandbox gives (writing a folder outside its workspace, reaching a new host, opening or acting on a site in your browser, or running one command without the shell guard), a separate reviewer with no tools compares the step with what you asked for:

- It refuses the step only when it clearly does not match your request, and the bot is told why.
- When it cannot tell, for example on a routine with no message from you or on a bot that runs on a coding agent CLI, the step goes ahead, the same as for connector actions.
- In an outside chat such as a Telegram group, only a message you sent yourself can widen the sandbox or run a command without the shell guard. Background sessions and outside chats never use your browser.
- Rules that never change still refuse some steps outright, such as writing the whole disk or reaching a private address.

Folders and hosts a bot gains this way stay listed under **Allowed beyond the turn** in **Settings → Sandbox**, where **Remove** takes one away. A site in your browser stays allowed until the bot's tab closes.

## Undo a bot's run

Before a bot first changes a git repository in a run, the server takes a snapshot of it. **Settings → Sandbox** lists those **Runs**: **Undo run** puts the changed files back and removes the files the run added. **Allowed beyond the turn** lists the folders and hosts you allowed a bot to use past one turn; **Remove** takes one away.

## Checking what goes to other people

Before a bot posts into a shared Telegram chat or runs a connector action that changes something (sending an email, creating an invite or a document), the runtime looks up the links, email addresses, UUIDs and long numbers in it. Each one must appear somewhere the conversation has read or been given: your messages, the bot's instructions, or tool results. The bot's own earlier words do not count. If any are found nowhere, the step is held once and the bot is told which items to check. Sending the same items again goes through, so the check never blocks something you really asked for. Messages to you, including your paired Telegram DM, are not checked. Bots that run on a coding agent CLI are not checked yet, because what they read through RushDino's tools stays inside the CLI's own conversation.

## Connector actions

Connector actions run without asking you first, whether they read (searching mail, listing files) or change something (sending an email, creating an event). Before an action that changes something, a separate reviewer with no tools compares it with what you asked for and refuses it only when it clearly does not match. When the reviewer cannot tell, for example on a routine with no message from you or on a bot that runs on a coding agent CLI, the action runs. An action with a field such as a password, token or API key in it is always refused. The connected service may still ask its own question, such as Gmail confirming a send, and that question appears in your Desktop chat. A service that needs several details asks them one at a time: pick a choice, or reply in the chat when it needs something typed.

## Scoped access

- **Per-bot tool permissions:** Each teammate only receives the tools you enable for it.
- **Space isolation:** Keeping project work inside Spaces lets you separate general chats from sensitive folders on your machine.
- **Operator-only server access:** Connecting Desktop to a server requires a one-time `connect-code` pairing flow, and Telegram channels require one-time `/pair <CODE>` DM binding.

## Platform sandboxing

- Bots that run on a coding agent CLI (Claude Code, Codex, OpenCode, Antigravity) work through RushDino's tools. The CLI's own shell, file and web tools are turned off on every call, so their commands and edits get the same sandbox, snapshots and **Undo run** as any other bot. MCP servers you added to OpenCode or Antigravity yourself stay available to bots on those CLIs.
- On macOS, the shells bots start run inside a macOS Seatbelt sandbox.
- On Linux and Windows, review which folders and credentials you mount or expose to the server before connecting sensitive accounts.
