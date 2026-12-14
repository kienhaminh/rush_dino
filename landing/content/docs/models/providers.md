---
title: "Models & Providers"
description: "Bring your own coding CLI subscription or API keys, and assign model tiers per bot."
---

RushDino does not lock you into a single model vendor or sell marked-up tokens. You use your own subscriptions or API keys in **Settings → Providers**.

## Supported providers

### Coding CLIs (local or signed-in)

- **Claude Code** — use your Claude subscription directly through RushDino.
- **Codex (OpenAI)** — sign in with your ChatGPT / Codex account.
- **OpenCode** — run supported models via your OpenCode setup.
- **Antigravity** — connect your Antigravity account.

On a local Mac server, RushDino can detect signed-in CLIs automatically. On a remote server, you can sign in to ChatGPT or Claude directly from **Settings → Providers**.

### API key providers

- **OpenRouter** — access a wide catalog of models with one API key.
- **Vercel AI Gateway** — route requests through your Vercel AI Gateway configuration.

## Per-bot model selection

You can set a default model for Dino and assign different model tiers to peer teammates — for example, using a fast model for routine checks and a deeper reasoning model for code or document reviews.
