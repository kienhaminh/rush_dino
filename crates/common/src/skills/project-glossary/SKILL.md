---
name: project-glossary
description: Keep the Project's Glossary, the Library Document that defines its canonical terms. Use when a term is resolved, when a request uses a term the Glossary defines differently, or when two words name one concept.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  audience: main
  source: mattpocock/skills domain-modeling
allowed-tools: read write edit library_search
---

# Project glossary

The Glossary lives at `glossary.md` in the managed folder. Read or search it when terminology matters to the request. It holds terms only: no implementation details, no decisions, no to-do items.

## Format

```markdown
**Session**:
One signed-in period of an operator, ending after 30 minutes of inactivity.
_Avoid_: Login, visit
```

One entry per concept: the canonical term in bold, a one or two sentence definition of what it **is**, and the synonyms to avoid. Group entries under `##` headings by area once there are more than a dozen.

## When to write

- **A term is resolved**: add or update its entry right away, not at the end of the session.
- **A conflict**: when the operator or a Document uses a term differently from its entry, quote the entry and ask which meaning holds; update whichever side was wrong.
- **Fuzzy language**: when a word is overloaded ("account" for both customer and person), propose one canonical term per concept and record the rest under `_Avoid_`.

Keep definitions short. Use the canonical terms in every Spec, Decision and message you write.
