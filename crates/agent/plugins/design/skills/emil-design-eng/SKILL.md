---
name: emil-design-eng
description: Design engineering for interaction polish, component states, motion, animation, gestures and tactile feedback. Use to build, debug or review buttons, tooltips, popovers, transitions and keyboard or touch behavior.
license: MIT (see LICENSE.txt)
metadata:
  category: design
  tags: interaction, motion, animation, gestures, polish, ui
---

# Interaction design engineering

Pick one interaction and trace it from intent to feedback, completion and recovery. Reproduce it at natural speed. Identify which part feels late, uncertain or disconnected before changing timings. Reuse project primitives and honor the user's motion preferences.

- **Frequent actions.** Show the pressed or selected state immediately. Keep targets steady as labels change. For repeated keyboard actions, remove transitions that delay input. Keep a visible focus indicator and an accessible name through every state.
- **Contextual surfaces.** Anchor entry to its trigger. Test opening, traversing, dismissal and focus return with keyboard and touch. Hover should enhance a control that already works without a pointer. Distinguish a disclosure from a modal before trapping focus.
- **Motion.** Animate only when it explains a relationship or state change. Prefer interruptible transitions for reversible changes. Preserve position on reversal, avoid broad transitions and check reduced motion independently. When gesture tracking is relevant, test cancellation, release outside the target and accidental scroll.
- **Review.** Try repeated activation, rapid reversal, slow responses, an error, long translated labels and a narrow viewport. Inspect at normal speed first, then slow down a failing transition to isolate the jump. Report the smallest reproducible sequence and retest after the change.

For implementation details, read the relevant sections of [the interaction reference](references/interactions.md) on easing, origins, drag, performance, accessibility and debugging. Treat timings as hypotheses to test in this product.

Adapted for RushDino from [Emil Kowalski's design engineering skill](https://github.com/emilkowalski/skills/tree/8660acef2380863cd8a6f40febd208e4f396d0d2/skills/emil-design-eng). The bundled reference omits the host-specific introduction.
