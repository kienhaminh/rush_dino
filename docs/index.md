---
title: "RushDino"
description: "A single-operator workspace to chat with a team of bots that work on your host."
---

RushDino runs on the operator's machine or on a self-hosted remote host reached over Tailscale. The operator talks to Main (Dino) or directly to peer teammates the operator has added, and the runtime, data, and team stay under the operator's control.

## Guiding principle

RushDino provides the local environment, tools, and safety boundary—not micromanaged workflows. Inside that boundary, Main and peer bots operate with full autonomy to plan, coordinate, use tools, and manage their own working rules and seat notes. The host control boundary—runtime guardrails (protected credentials/runtime state, mission-folder pinning, retrieved-data hygiene, and spend/run limits)—is enforced by the runtime so bots cannot make destructive or unintended changes to the operator's machine or system.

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

The operator works in the desktop app, which launches its own local server or connects to a self-hosted remote server over Tailscale, and the server hands each turn to the agent runtime. [Architecture](/architecture) has the diagram and each boundary; the Features pages in the sidebar are the specification of each part.

## Reading these docs

These docs are the specification. A feature page states the business behaviour, its rules and the reason for each, and work is checked against it. The code is the memory of how that behaviour is implemented. When the two disagree, the page is right and the code has a bug, unless the operator changes the page.

Pages under **Working on the repository** describe how the repository is worked on, not what the product does.

<Note>
The root `README.md` of the repository has the install and setup commands.
</Note>
