---
name: visual-design
description: Research, plan, build, critique, iterate, and hand off visual work including interfaces, websites, slides, documents, diagrams, charts, posters, thumbnail graphics and brand assets. Use for layout, typography, color, composition, art direction, accessibility, and visual verification.
metadata:
  category: design
  tags: visual, design, art direction, research, critique, iteration, handoff, review, ui, interface, presentation, slides, diagram, chart, graphic, typography, layout, accessibility
---

# Visual Design

Make visual work clear, coherent, and fit for its audience, medium, and purpose. Preserve the operator's requested copy, brand, and existing conventions.

## 1. Research and ground

- Inspect project instructions, existing components, typography, color and spacing tokens, and real assets before choosing a direction.
- Gather targeted references for the audience and medium; distinguish transferable structure from brand-specific details.
- Define a concrete subject that carries the idea visually. When no design system exists, establish a small consistent vocabulary (type scale, palette, spacing, imagery).

## 2. Art direction

- When designing something original or doing a substantial redesign, explore two genuinely different compositions with the same representative content (varying hierarchy, scale, focal point, or sequence — not just recoloring).
- Inspect both studies visually before committing. Pick the one that communicates fastest at both overview and reading size, and state the tradeoff.

## 3. Compose and implement

- Establish clear hierarchy, readable line length and font sizes, deliberate alignment, and strong contrast. Never convey essential meaning by color alone.
- Reuse existing components, tokens, and production workflows. Handle keyboard navigation, focus states, responsive breakpoints, and empty/loading/error states for interactive surfaces.
- Pair with `frontend-design` for distinctive web aesthetics and `emil-design-eng` for interaction and motion polish when needed.

## 4. Critique, iterate, and hand off

- Render or open the actual artifact (`view_image`, a local render via `bash`, or `browser_user` screenshot) at representative narrow and wide sizes and relevant states. A file path alone is not visual proof.
- Check for clipping, overflow, collisions, weak contrast, misaligned spacing, unreadable type, distorted assets, and broken interactions.
- When refining prior work, compare before and after at matched sizes, fix material issues, preserve what worked, and re-inspect the updated result.
- For handoffs, share the chosen reference render, key tokens/constraints, and remaining tradeoffs, then verify the integrated result against the reference. Report what was visually checked and any unverified states.
