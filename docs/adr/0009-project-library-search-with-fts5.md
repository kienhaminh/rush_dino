# Project Library search uses per-Project FTS5, reindexed at query time

Status: accepted

## Context

Agents in a Project must be able to find every relevant Document on their own. Today memory, the knowledge graph, and the `read`/`glob`/`grep` tools are global and rooted at `~/.rushdino`, and search is `LIKE` or substring matching with optional Jev re-ranking. Nothing is scoped to a Project, and there is no full-text or vector index.

## Decision

Each Project's Library is indexed with SQLite FTS5 (BM25). The index covers the managed folder and the text files (`.md`, `.txt`, `.rst`, and code) in linked folders. Jev re-ranks the results, and Library-scoped `grep`/`read` remain the fallback. Before search returns results, it checks each indexed file's `mtime` and hash and reindexes whatever changed, so results never come from a stale index and no background watcher is needed. Other formats enter the Library as uploads, with their text extracted when the upload is stored.

Scope follows the Project of the session or task, not the Agent, because Agents are shared across Projects. A task sees its own Project's Library and Knowledge, plus global Knowledge. Knowledge gains a project id, and a null project id means global. What an Agent learns about how to work stays global. A task in one Project cannot read another Project's Library or Knowledge; only Main reads across Projects.

## Considered Options

- **Embeddings and a vector store now**: rejected for the first version. They need an embedding model and add another index to keep fresh, and nothing yet shows that lexical recall plus Jev is insufficient. Revisit if measured recall is poor.
- **File watcher reindexing**: rejected. It needs a long-running background process per linked folder, and it can still be behind when a search runs.
- **Only scoped `grep`/`read`**: rejected. There is no ranking, and cost grows with Library size.
- **Cross-Project reads when the operator links Projects**: deferred. Isolation prevents context from leaking between clients and projects.
