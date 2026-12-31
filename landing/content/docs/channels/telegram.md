---
title: "Telegram"
description: "Connect your bots to Telegram with one-time DM pairing and reach your team from anywhere."
---

RushDino lets you message your bots over Telegram so you can ask questions, check on long-running work, or trigger routines away from your desk.

## Pair your Telegram account

1. Create a bot token via [@BotFather](https://t.me/BotFather) on Telegram.
2. In RushDino Desktop, select the bot on **Home** and open its details panel. Under **Configuration**, choose **Connect** beside **Telegram** and paste the bot token.
3. RushDino validates the token and generates a **one-time 6-character pairing code** (valid for 10 minutes).
4. Open a private DM with your bot on Telegram and send:

```text
/pair <CODE>
```

Once paired, only your authorized Telegram chat is bound to that bot.

## Review chats on the Channels page

Open **Channels** in the sidebar to see the outside Telegram chats your bots meet, without reading their transcripts. A new chat waits as pending: review it, then use the **Pending** menu to choose **Active**, **Paused** or **Blocked**. The chosen chat shows its context, the work it started, the latest lesson the bots learned there and who is in it. Write rules for the bots in that chat and choose **Save notes**.

## Tips for using Telegram

- Pair a **Remote Server** (Linux VPS, Docker, or Railway) if you want your Telegram bots to respond 24/7 even when your Mac is asleep.
- A paired operator DM can use the [memory](../guides/memory.md) your bots share. Other chats keep their own [notes](../guides/memory.md). Forwarded text cannot grant operator authority.
- Telegram replies are plain text. Interactive views such as charts, calculators and dashboards appear only in Desktop chats.
- In paired DMs and active group channels, bots can read attached images, PDFs, Office documents (DOCX, XLSX, PPTX), text files, audio, and video (with local frame inspection). Voice and audio files are sent directly to audio-capable models (such as Gemini or GPT-Audio on OpenRouter/Vercel) or transcribed through a connected OpenAI OAuth (Codex CLI) subscription or Google Gemini API key.
- You can assign separate Telegram accounts to specific peer teammates if you want dedicated channels for different roles.
- When **TypeSafe (Jev)** is connected in **Settings → Providers**, bots in Telegram group chats automatically use Jev to decide whether to answer ambient messages based on the conversation context, their agreements/policies, knowledge, role, and open group tasks (while direct `@mentions` and replies always answer right away).
- **Watch-mode check-ins:** In active Telegram groups, a bot can schedule a bounded one-shot check-in (`same_thread`, quiet by default) for that channel 5 minutes to 24 hours ahead — at most 1 pending check-in per bot per channel and 1 re-arm. It reads recent group context when it wakes and posts only if there is a material update; recurring routines cannot be created, updated, or deleted from outside channels.
