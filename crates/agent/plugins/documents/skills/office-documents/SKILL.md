---
name: office-documents
description: Read PDF contracts and Microsoft Office files, create Word documents (DOCX) and edit PowerPoint text (PPTX).
metadata:
  category: productivity
---

# Office documents

Use `documents` → `read_file` and inspect each affected page or slide. Continue past truncated reads. Read PDF and Office text by page, slide or sheet. Use `view_page` for image-only PDF pages. PDFs are read-only.

For a new DOCX supply Markdown to `create_artifact`. For existing DOCX or PPTX passages use plain text with `edit_file`. Markdown markers would appear literally. Use enough surrounding text to isolate the intended match. Verify the saved text, surrounding formatting and slide count where available.

Use `copy_file` for Markdown to DOCX or PDF. Keep the editable original and check the exported file before linking it.
