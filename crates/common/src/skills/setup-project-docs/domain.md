# Domain Docs

Read domain documentation before exploring the corresponding area of the Project.

## Sources to read

- Use root `GLOSSARY.md` for a single context.
- If root `GLOSSARY-MAP.md` exists, follow it to the Glossaries relevant to the task.
- Read relevant decisions in root `docs/adr/`; in a multi-context Project, also read context-local ADRs at the mapped locations, conventionally `src/<context>/docs/adr/`.

When these files are absent, proceed silently. Do not flag their absence or propose creating them upfront. Domain modeling creates a Glossary or ADR lazily when a term or decision is actually resolved. If a domain-modeling skill is available, use it for that work; otherwise preserve these same rules without claiming the skill is installed.

## Conventional layouts

Single context:

```text
project
├── GLOSSARY.md
├── docs
│   └── adr
│       └── 0001-decision-name.md
└── src
```

Multiple contexts:

```text
project
├── GLOSSARY-MAP.md
├── docs
│   └── adr                         # System-wide decisions
└── src
    ├── ordering
    │   ├── GLOSSARY.md
    │   └── docs/adr
    └── billing
        ├── GLOSSARY.md
        └── docs/adr
```

These are conventions, not a scaffold to generate. Preserve existing context paths; `GLOSSARY-MAP.md` points to actual Glossaries. Build packages alone do not establish domain boundaries.

## Vocabulary and authority

Use the Glossary's canonical terms in explanations, issues, proposals and test names. Respect explicitly avoided synonyms. A missing term may indicate an invented concept or a genuine gap: investigate before recording a definition.

When a proposal contradicts an ADR, identify that ADR and explain why reconsidering it may be warranted. Do not silently override the decision or rewrite it to match current code. Distinguish the desired behavior recorded in documents from the implementation observed in source and tests.

Glossaries contain domain definitions, not implementation instructions, task lists or decisions. ADRs capture significant resolved choices, their context and consequences. Preserve superseded decisions as history and link to their replacement.
