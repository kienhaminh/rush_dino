---
title: "Models & Providers"
description: "Bring your own coding CLI subscription or API keys, and assign model tiers per bot."
---

RushDino does not lock you into a single model vendor or sell marked-up tokens. You use your own subscriptions or API keys in **Settings → Providers**.

## Supported providers

### Subscriptions and server CLIs

In **Settings → Providers**, open the OpenAI or Anthropic section. Sign in to your ChatGPT or Claude subscription directly, or use Codex CLI or Claude Code on the server. OpenCode and Antigravity are available under **Server CLIs**.

The connected server checks its own CLI installations and sign-ins. When using a remote server, a CLI installed only on your laptop is unavailable to it. The server can keep running after you close Desktop. Choose **Refresh** to check again after changing a sign-in outside RushDino.

Auto prefers a direct subscription for the selected provider over its CLI. A bot pinned to a specific profile keeps that choice. On a remote server, select a CLI explicitly to use it as a fallback. A CLI and a direct sign-in can belong to different accounts. Use the menu on the corresponding subscription row to sign in again.

You can message Dino while it works through a server CLI. The CLI gets your message with the result of the next RushDino tool it uses and carries on with it in mind. If the CLI finishes before it sees the message, RushDino runs it once more with your message, and you get one answer that covers both.

### Add another subscription

In **Settings → Providers**, select **+ Add account** beside OpenAI or Anthropic. Give the account a distinct name such as *Work* or *Personal* and sign in with the intended account in your browser. Follow the instructions in Desktop to finish. The new profile appears after sign-in succeeds.

Repeat these steps for each additional account. Each subscription has separate credentials and usage. **Sign in again** reconnects the existing row.

### API key providers

- **OpenRouter** — access a wide catalog of models with one API key.
- **Vercel AI Gateway** — route requests through your Vercel AI Gateway configuration.

## See what bots used

**Settings → Usage** shows tokens by model and model usage by bot for the period you pick. With **Developer mode** on in **Settings → App**, more tabs show tool calls, cache use, breakdowns and bottlenecks.

## Per-bot model selection

You can set a default model for Dino and assign different model tiers to peer teammates — for example, using a fast model for routine checks and a deeper reasoning model for code or document reviews.
