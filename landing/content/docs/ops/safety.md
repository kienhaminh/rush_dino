---
title: "Safety & Guardrails"
description: "How RushDino protects your host with scoped permissions, sandboxing, and approval gates."
---

Because RushDino bots can read files, run commands, and use tools on your host, the runtime enforces clear boundaries around what they can do autonomously.

## Approval gates

- Bots work autonomously within their configured tools and permissions for routine tasks.
- When a bot requests elevated access or an action outside its normal boundary, the runtime pauses and surfaces an **approval request** in Desktop chat. You can approve or deny with the request buttons or by replying directly in that Desktop chat (for example, `"allow"` or `"đồng ý cho chạy"`); external channels cannot grant host approvals via chat text.

## Connector actions

When a bot runs a connector action that changes something (in Gmail, Drive, GitHub and the like), a separate reviewer first checks that the exact call matches what you asked for. A call that matches runs, and one that does not is turned down. When the reviewer is unsure, you get a private card in Desktop with four answers:

- **Allow once:** this call only. Replying "allow" in the chat picks this one.
- **Allow in this chat:** the same bot may run the same tool in this chat without asking again, until the server restarts.
- **Always for the bot:** kept until you remove it under **Settings › Sandbox** (or with `rushdino security revoke --bot <bot> --connector <server>__<tool>`).
- **Deny.**

An earlier yes only skips the question: the reviewer still checks every call. Actions that delete, send, forward, share, invite, post, pay, or change passwords and permissions are asked about every time, and their card offers only **Allow once**.

## Checking what goes to other people

Before a bot posts into a shared Telegram chat or runs a connector action that changes something (sending an email, creating an invite or a document), the runtime looks up the links, email addresses, UUIDs and long numbers in it. Each one must appear somewhere the conversation has read or been given: your messages, the bot's instructions, or tool results. The bot's own earlier words do not count. If any are found nowhere, the step is held once and the bot is told which items to check. Sending the same items again goes through, so the check never blocks something you really asked for. Messages to you, including your paired Telegram DM, are not checked. Bots that run on a coding agent CLI read with their own tools, which the runtime cannot see, so their sends are not checked.

## Scoped access

- **Per-bot tool permissions:** Each teammate only receives the tools you enable for it.
- **Space isolation:** Keeping project work inside Spaces lets you separate general chats from sensitive folders on your machine.
- **Operator-only server access:** Connecting Desktop to a server requires a one-time `connect-code` pairing flow, and Telegram channels require one-time `/pair <CODE>` DM binding.

## Platform sandboxing

- On macOS, supported coding CLI backends use macOS Seatbelt sandboxing where available.
- On Linux and Windows, review which folders and credentials you mount or expose to the server before connecting sensitive accounts.
