---
name: modern-web-guidance
description: Implement and verify modern web platform behavior in HTML, CSS and browser JavaScript. Use for responsive layouts, container queries, accessibility, forms, navigation, dialog focus, browser compatibility, web performance and Core Web Vitals.
license: Apache-2.0 (see LICENSE.txt)
metadata:
  category: development
  tags: web, browser, html, css, javascript, responsive, accessibility, performance
---

# Modern web guidance

Identify the specific browser behavior the task needs. Check project browser targets, existing primitives and support requirements. Use the skill's returned path to resolve the local links below. Read the closest guide or relevant section with the available file reader. Keep unrelated guides out of the working context.

| Decision | Offline guides |
| --- | --- |
| Layout breaks, flexible parents, mobile browser chrome | [Responsive design](guides/responsive-design.md), [CSS layout](guides/css-layout.md), [Container sizing](guides/size-aware-styling.md) |
| Text legibility, palette or animation | [Typography](guides/typography.md), [Color](guides/color.md), [Motion](guides/motion.md) |
| Semantics, focus, keyboard use and input | [Accessibility](guides/accessibility.md), [Forms](guides/forms.md), [Dialog](guides/dialog.md), [Navigation drawer](guides/navigation-drawer.md) |
| Loading and rendering | [Performance](guides/performance.md), [Image priority](guides/optimize-image-priority.md) |

Prefer a native element when it fits the behavior. Check live compatibility data when a decision depends on current support. A snapshot cannot establish the latest Baseline status. Keep the core action usable on the target browsers and add a fallback only for a real gap. Treat sample dependencies as illustrations. Follow project policy for external packages and network use.

Verify the affected behavior in a browser when available. For responsive bugs, measure the offending element at the failing width and adjacent breakpoints before hiding overflow. Check zoom, long content and real keyboard order. For performance work, compare the same trace or metric under matching conditions. Distinguish tested browsers and emulation from assumptions.

RushDino's offline selection from [Google Chrome Modern Web Guidance](https://github.com/GoogleChrome/modern-web-guidance/tree/583b65a74d801452949eee62242c1e432b804b1e/skills/modern-web-guidance). The local index replaces the CLI workflow. For an uncovered topic, use the [upstream catalogue](https://developer.chrome.com/docs/modern-web-guidance) when available.
