---
title: "RushDino"
description: "A local place to chat with a team of bots that work on your own machine."
---

RushDino runs on the operator's machine. The operator talks to one bot, Main, and Main does the work itself or hands focused work to teammates the operator has added. The runtime, the data and the team stay local.

<CardGroup cols={2}>
  <Card title="Architecture" icon="sitemap" href="/architecture">
    See the boundaries between the crates and the rules that hold across them.
  </Card>
  <Card title="Glossary" icon="book" href="/glossary">
    Look up a term. Code, UI and docs use the same words.
  </Card>
  <Card title="Tech debt" icon="list-check" href="/tech-debt">
    See the gaps shipped on purpose.
  </Card>
  <Card title="Working on the repository" icon="code" href="/engineering/index">
    For people and coding agents changing the code: the two layers, coding standards and procedures.
  </Card>
</CardGroup>

## How it works

```mermaid
flowchart TD
  Clients["Web app · macOS app · rushdino CLI"] -->|"HTTP + SSE"| Server["Local server"]
  Server --> Runtime["Agent runtime"]
  Runtime --> Providers["Model providers"]
  Providers --> Team["Main and its team"]
  Runtime --> Tools["Tools · Memory · MCP"]
  Runtime --> Store[("SQLite + RUSHDINO_HOME files")]
```

The operator works in the web app or the optional macOS app. Both talk to one local server, which hands each turn to the agent runtime. The runtime calls the model providers that run Main and its teammates, handles delegation, runs tools under the shell fence, and keeps runs, approvals and policy in SQLite. [Architecture](/architecture) has each boundary and its rules.

## Features

Each feature page is the specification: what the feature does, its rules and why, whether it is built, and where its code starts. Start here.

<CardGroup cols={2}>
  <Card title="Chat with Main" icon="comments" href="/features/chat">One conversation with Main; a message sent during a run steers it.</Card>
  <Card title="Team and delegation" icon="users" href="/features/team">Teammates the operator defines; Main delegates and brings the results together.</Card>
  <Card title="Shell safety and access" icon="shield-halved" href="/features/safety">Security levels, command review, the write fence, approvals and who may call which route.</Card>
  <Card title="Tools and commands" icon="terminal" href="/features/tools-and-commands">The small tool set, the `rushdino` command catalog, file tools and Background processes.</Card>
  <Card title="Prompts, context and skills" icon="layer-group" href="/features/context">Epoch snapshots, compaction, core files, the recall hint and skills.</Card>
  <Card title="Memory and Dreaming" icon="moon" href="/features/memory">One Memory for the install; a background Dreamer that learns from conversations.</Card>
  <Card title="Models and providers" icon="microchip" href="/features/models">Provider connections, model tiers for delegated work, and opt-in routing.</Card>
  <Card title="Web app" icon="window-maximize" href="/features/web-app">The operator's surface: hosting, chat feed, dictation, traces and metrics.</Card>
  <Card title="Install, service and updates" icon="download" href="/features/operations">The CLI, the managed service, automatic updates and Windows.</Card>
  <Card title="Spaces" icon="puzzle-piece" href="/features/spaces">Planned: modules that extend the core through one contract.</Card>
  <Card title="Music Space" icon="music" href="/features/music">Planned: the first Space, a songwriting teammate with a tone and stress checker.</Card>
</CardGroup>

## How to read these docs

These docs are the specification. A feature page states the business behaviour, its rules and the reason for each, and work is checked against it. The code is the memory of how that behaviour is implemented. When the two disagree, the page is right and the code has a bug, unless the operator changes the page.

Pages under **Working on the repository** describe how the repository is worked on, not what the product does.

<Note>
The root `README.md` of the repository has the install and setup commands.
</Note>
