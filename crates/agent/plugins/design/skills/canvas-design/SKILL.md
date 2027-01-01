---
name: canvas-design
description: Lay out and verify editable HTML or SVG frames in a canvas.
metadata:
  category: design
---

# Canvas design

Create a canvas with `canvas` → `create_file` and wait for completion before writing frames. Keep scripts and styles offline inside the board.

- **Canvas** (`.canvas`) displays each HTML or SVG file as a frame. A subfolder is another board page. Read and update `canvas.json` to place frames by x and y, leaving 120 px between them. HTML frames use w and h (default 1440 × 900). SVG supplies its own size.
Share styles and scripts via relative links. Use inline styles or non-frame support files inside the board. Inspect every changed frame with `view_page` and check the board coordinates for collisions. PDF export with `copy_file` also requires Documents.
