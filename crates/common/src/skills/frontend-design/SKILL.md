---
name: frontend-design
description: Shape the visual direction and build distinctive web interfaces, product pages, dashboards and frontend components. Use for new designs, redesigns and critiques of generic UI, composition, identity, type and hierarchy.
license: Apache-2.0 (see LICENSE.txt)
metadata:
  category: design
  tags: frontend, art direction, layout, interface, typography, web
---

# Frontend design

Start with the user's decision. What should they see, understand and do? Inspect the product, representative content and the existing design system. Trace the components and tokens actually used in a comparable view. Keep the requested scope, brand and technical constraints.

## Before choosing a layout

For an original direction, use `art-direction` to compare rendered studies when work begins. Use `visual-research` if you need stronger references. In a read-only phase, leave the visual choice open until the designer can make and see the studies.

Find a subject specific to this product, such as a real workflow, document, comparison or control. Pick the state that best demonstrates its value. Sketch two materially different ways to present it. Compare what each makes immediately legible, what the user can try and what survives a narrow screen. Choose the stronger direction. If replacing the name and logo would make it work just as well for another product, improve the subject or composition.

When specialists are involved, let the designer shape that choice before freezing a solution. Share the proposed hierarchy, key states, assets, sizing and rationale with the implementer. Preserve room for disagreement. For a critique of formulaic composition or design writing, read the relevant section of [the studio guide](references/studio.md).

## Build and inspect

Share a working reference with the next owner (`design-handoff`). Discover `render_preview` for offline static HTML or `view_image` for captured screens using `tool_search`. For live interactions inspect the running state. Use `visual-critique` for review or `design-iteration` for a revision where relevant.

Implement the primary interaction with credible content. Mark illustrative data clearly. Prefer a recognizable product detail over decoration that could belong anywhere. Reuse existing type and spacing where they serve the design. Check glyph coverage, wrapping, optical alignment, density, contrast and the next visible action at realistic sizes.

Inspect the actual render in context, including narrow widths and the most demanding state. Reviewers should name the element, user impact and a concrete change. Recheck the changed view. If you could only inspect code or geometry, make that limit clear.

Adapted for RushDino from [Anthropic's frontend-design](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/frontend-design). The reference contains selected design principles. This entry point replaces the original persona and workflow.
