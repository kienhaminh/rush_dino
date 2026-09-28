# Project Library search uses per-Project FTS5, reindexed at query time

Status: accepted

## Context

Agents in a Project must be able to find every relevant Document on their own. Today memory, the knowledge graph, and the `read`/`glob`/`grep` tools are global and rooted at `~/.rushdino`, and search is `LIKE` or substring matching with optional Jev re-ranking. Nothing is scoped to a Project, and there is no full-text or vector index.

## Decision

Each Project's Library is indexed with SQLite FTS5 (BM25). The index covers the managed folder and the text files (`.md`, `.txt`, `.rst`, and code) in linked folders. Jev re-ranks the results, and Library-scoped `grep`/`read` remain the fallback. Before search returns results, it checks each indexed file's `mtime` and hash and reindexes whatever changed, so results never come from a stale index and no background watcher is needed. Other formats enter the Library as **uploads** from the desktop app, which extracts their text with PDFKit and NSAttributedString (`pdf`, `doc`, `docx`, `rtf`, `odt`, `html`) and sends the file's path with the text; the server copies the original into the managed folder's `uploads/` and writes the text beside it as `<name>.txt`, which is what gets indexed. An upload is refused when the original is over 25 MB, the text is empty or over 1 MB, or the name is taken. Agents read uploads and never write them.

Scope follows the Project of the session or task, not the Agent, because Agents are shared across Projects. A task sees its own Project's Library and Knowledge, plus global Knowledge. Knowledge gains a project id, and a null project id means global. What an Agent learns about how to work stays global. A task in one Project cannot read another Project's Library or Knowledge; only Main reads across Projects.

## Considered Options

- **Embeddings and a vector store now**: rejected for the first version. They need an embedding model and add another index to keep fresh, and nothing yet shows that lexical recall plus Jev is insufficient. Revisit if measured recall is poor.
- **File watcher reindexing**: rejected. It needs a long-running background process per linked folder, and it can still be behind when a search runs.
- **Only scoped `grep`/`read`**: rejected. There is no ranking, and cost grows with Library size.
- **Cross-Project reads when the operator links Projects**: deferred. Isolation prevents context from leaking between clients and projects.

## Consequences

- Each search first walks every root of every visible Project (all Projects for Main), stats each file and runs `git ls-files` per Git root, then reads and rehashes only files whose size or mtime changed. Latency grows with Library size; a root over 20,000 files is indexed only up to that count with a warning, and files over 1 MB are skipped, so their content is unsearchable.
- Only files with a known text or code extension are indexed, and in a Git work tree ignored files are not. The FTS table lives in the main database, so `~/.rushdino` grows with the Library's text.
- Query terms are quoted and OR-ed, so no FTS5 syntax reaches the index: recall is high and bm25 plus Jev over three times the requested hits carry precision; without Jev the order is bm25 alone.
- The tokenizer is `unicode61 remove_diacritics 2`: text typed without tone marks matches accented text (`nguoi` finds `người`), and tone-distinct words collide (`má`, `mà`, `mạ` all index as `ma`), which the snippet and Jev disambiguate. `đ` is not a diacritic in Unicode and is not folded, so `duong` does not find `đường`; folding it would change stored snippets or double the index, and waits for the recall review above.
- Uploads come only from the desktop app; the Telegram gateway carries no documents. Scanned PDFs have no text layer and are refused; OCR is out of scope.
