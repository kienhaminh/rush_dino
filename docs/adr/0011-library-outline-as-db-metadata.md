# The Library's structure is a DB outline over the managed folder

Status: proposed

## Context

The operator wants the Library read as a numbered structure (Part 1: Product behavior, Part 2: Operations & decisions, ...) that they and the PM arrange together, with Specs as ordinary Documents inside it. Today the Library is the folders themselves: `library_files` are keyed by `(project_id, path)`, skills write to fixed paths (`decisions/`, `research/`, `handoffs/`, `glossary.md`), and approved Spec files refuse writes (ADR 0008). Library pinning was removed by ADR 0023.

## Decision

Structure lives in the DB, over the folders that already exist:

- **Outline table.** `library_outline` holds `project_id`, `part`, `position`, `path`, `title` and `version`. A **Part** is an ordered group of Documents; a Document belongs to one Part. The app shows Specs and other Documents in the same Parts.
- **Seed.** A new outline puts `specs/` in Part 1 (Product behavior), `decisions/` and `handoffs/` in Part 2 (Operations & decisions), and `glossary.md` and `research/` in Part 3 (Reference). A file the outline does not list appears in an **Unsorted** group. Linked folders stay read-only and are shown as **Linked folders**.
- **Numbers are display only.** A label such as 1.2 is derived at render time from `(part, position)`. It is never stored or included in filenames or references. References use the path (`specs/<slug>.md`, `<slug>#AC-3`), so reordering renumbers the display and breaks nothing.
- **Who edits.** The operator and the PM reorder and retitle through a tool that takes an `expectedVersion`; a later writer is rejected and the UI rebases. Other agents only add Documents.
- **Search is unchanged.** ADR 0009's FTS5 index covers the files as before; the outline only groups results.
- **Revert.** Documents that agents write without approval are reverted through DB-backed document versions (`path`, `hash`, `content`, `author`, `created_at`), not git. An agent with file access could rewrite a git history in the managed folder.

The term is **Part**, and a Part holds **Documents**. "Section" is not used: ADR 0008 already uses "changed sections" for Spec headings, and a Document is already the unit.

## Considered Options

- **Numbered filenames** (`01-product/02-rollback.md`): rejected. The Library index and external references use paths, so every reorder would rename files, invalidate references and force a reindex, and skills write to fixed paths.
- **Ordering in frontmatter**: rejected. An approved Spec file refuses writes, and ADR 0008 already rejected frontmatter for status.
- **"Section" for the numbered item**: rejected for the collision above.
- **Git history in the managed folder for revert**: rejected for the reason in Revert.

## Consequences

- If an agent writes a file outside the outline tool, the outline and the folder drift; the Unsorted group absorbs it until someone places the file.
- `GLOSSARY.md` gains **Part**. Nothing here is implemented yet: the Library has no outline table, no Parts and no document versions.
