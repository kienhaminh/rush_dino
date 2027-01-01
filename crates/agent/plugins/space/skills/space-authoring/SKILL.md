---
name: space-authoring
description: Build offline HTML pages with local data, storage and connector calls in My Space.
metadata:
  category: productivity
  tags: space, html, offline, rushdino
---

# Authoring in My Space

Use `space` with relative paths for Markdown and offline HTML. Use Documents for CSV and TSV when available, or edit them as plain text with `space`. Create text files with `create_artifact`. Use `view_page` to verify the rendered page and `copy_file` for PNG export.

## Offline pages

Keep styles and scripts inline or in Space files. Never use a CDN. Fetch CSV, JSON or Markdown by relative URL such as `../Data/sales.csv`. Links to other files open them in the app. Store user data as JSON values in localStorage. Desktop persists them beside the page in `<page name>.data.json`, accessible to `space`.

Check for `window.rush` before using the Desktop bridge. Display the message from a rejected call.

- `await rush.ask(question, {json: true})` answers from the question alone.
- Declare every connector tool in one space-separated list, e.g. `<meta name="rushdino" content="gmail__search_threads">`. Call it by exact name with `await rush.call("gmail__search_threads", input)`.
- Run a tool that changes anything only on a user click. Label the control with the action and show the recipient alongside it.
