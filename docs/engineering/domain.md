---
title: "Domain docs"
---

RushDino uses one domain vocabulary across Rust, the web and macOS apps, and the landing site.

## Before domain or architecture work, read these

- [the glossary](../glossary.md): canonical terms and alternatives to avoid.
- [the architecture](../architecture.md): high-level model; code remains the implementation reference.
- The [feature page](../index.md) of the area: its rules and their reasons are the specification.

If a referenced document is missing, report the gap and use the available code and docs; do not invent a rule. Create domain docs only when the task resolves a term or a rule, following the repository's documentation rules.

## Use the glossary's vocabulary

Use canonical terms in issues, proposals, hypotheses, code, and tests. Reconsider invented terms or flag a missing concept for domain modeling.

## Flag conflicts with the docs

When a request or the code contradicts a rule on a feature page, name the page and the rule and ask the user to change the page before changing the code. Never override a documented rule silently.
