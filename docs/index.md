---
title: "RushDino"
description: "A local place to chat with a team of bots that work on your own machine."
---

RushDino runs on the operator's machine. These docs describe the product; how to work on its repository is in [Working on the repository](engineering/index.md). The operator talks to one bot, Main, and Main does the work itself or hands focused work to teammates the operator has added. The runtime, the data and the team stay local.

## How to read these docs

| Section | Use it to |
| --- | --- |
| **Features** | The specification: what each feature does, its rules and why, whether it is built, and where its code starts. Start here. |
| [Architecture](architecture.md) | See the boundaries between the crates and the rules that hold across them. |
| [Glossary](glossary.md) | Look up a term. Code, UI and docs use the same words. |
| [Tech debt](tech-debt.md) | See the gaps shipped on purpose. |
| **Working on the repository** | For people and coding agents changing the code: [the two layers](engineering/index.md), coding standards and procedures. These pages describe how the repository is worked on, not what the product does. |

These docs are the specification. A feature page states the business behaviour, its rules and the reason for each, and work is checked against it. The code is the memory of how that behaviour is implemented. When the two disagree, the page is right and the code has a bug, unless the operator changes the page.

## Features

| Feature | In one line |
| --- | --- |
| [Chat with Main](features/chat.md) | One conversation with Main; a message sent during a run steers it. |
| [Team and delegation](features/team.md) | Teammates the operator defines; Main delegates and brings the results together. |
| [Shell safety and access](features/safety.md) | Security levels, command review, the write fence, approvals and who may call which route. |
| [Tools and commands](features/tools-and-commands.md) | The small tool set, the `rushdino` command catalog, file tools and Background processes. |
| [Prompts, context and skills](features/context.md) | Epoch snapshots, compaction, core files, the recall hint and skills. |
| [Memory and Dreaming](features/memory.md) | One Memory for the install; a background Dreamer that learns from conversations. |
| [Models and providers](features/models.md) | Provider connections, model tiers for delegated work, and opt-in routing. |
| [Web app](features/web-app.md) | The operator's surface: hosting, chat feed, dictation, traces and metrics. |
| [Install, service and updates](features/operations.md) | The CLI, the managed service, automatic updates and Windows. |
| [Spaces](features/spaces.md) | Planned: modules that extend the core through one contract. |
| [Music Space](features/music.md) | Planned: the first Space, a songwriting teammate with a tone and stress checker. |

## Run it

The root `README.md` of the repository has the install and setup commands.
