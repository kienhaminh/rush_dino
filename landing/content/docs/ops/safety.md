---
title: "Safety & Guardrails"
description: "How RushDino protects your host with scoped permissions, sandboxing, and approval gates."
---

Because RushDino bots can read files, run commands, and use tools on your host, the runtime enforces clear boundaries around what they can do autonomously.

## Approval gates

- Bots work autonomously within their configured tools and permissions for routine tasks.
- When a bot requests elevated access or an action outside its normal boundary, the runtime pauses and surfaces an **approval request** in Desktop chat. You can approve or deny with the request buttons or by replying directly in that Desktop chat (for example, `"allow"` or `"đồng ý cho chạy"`); external channels cannot grant host approvals via chat text.

## Scoped access

- **Per-bot tool permissions:** Each teammate only receives the tools you enable for it.
- **Space isolation:** Keeping project work inside Spaces lets you separate general chats from sensitive folders on your machine.
- **Operator-only server access:** Connecting Desktop to a server requires a one-time `connect-code` pairing flow, and Telegram channels require one-time `/pair <CODE>` DM binding.

## Platform sandboxing

- On macOS, supported coding CLI backends use macOS Seatbelt sandboxing where available.
- On Linux and Windows, review which folders and credentials you mount or expose to the server before connecting sensitive accounts.
