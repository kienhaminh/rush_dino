---
name: slide-decks
description: Plan and design presentations, lay out slides and create slide decks with notes and export to PPTX or PDF.
metadata:
  category: productivity
---

# Slide decks

Create a deck with `documents` → `create_file` using kind `slides`. Wait for creation before writing children. Use relative links to shared styles and scripts. Set colors and sizes with CSS variables, reuse classes and keep pages offline.

- **Deck** (`.slides`) presents one HTML or SVG file per slide. Put support files in a subfolder. Read `slides.json` for order and speaker notes. For example, `{"size":{"w":1920,"h":1080},"slides":[{"file":"Intro.html","notes":"Opening remarks"},{"file":"Backup.html","skip":true}]}` skips Backup during presentation. Unlisted slides follow in filename order.
- Design each slide for one fixed screen without scrolling. Use one idea per slide, text of at least 32 px, supporting detail in notes and relevant visuals. Check every slide with `view_page` at the deck size (default 1920 × 1080). Fix overlaps and clipping before export.


Export with `copy_file` using the target extension. Read back the exported slide count and check the first and last titles.
