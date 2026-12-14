---
title: "RushDino"
description: "A single-operator workspace to chat with a team of bots that work on your host."
---

RushDino runs on the operator's machine or on a self-hosted remote host reached over HTTPS or Tailscale. The operator talks to Main (Dino) or directly to peer teammates the operator has added, and the runtime, data, and team stay under the operator's control.

## Guiding principle

Bots choose how to complete the requested work within the tools, permissions and budget of each run. The [model settings](features/models.md) determine which model runs. The [context rules](features/context.md) explain how RushDino combines the bot’s instructions, skills and conversation history.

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
</CardGroup>

The operator works in the desktop app, which launches its own local server or connects to a self-hosted remote server over HTTPS or Tailscale, and the server hands each turn to the agent runtime. [Architecture](/architecture) has the diagram and each boundary; the Features pages in the sidebar are the specification of each part.

## Reading these docs

The feature pages define shipped behavior. Check the matching tests and code when investigating a discrepancy. Research notes and examples describe specific experiments or proposals. Contributor instructions live in the repository’s `AGENTS.md`.

<Note>
The root `README.md` of the repository has the install and setup commands.
</Note>
