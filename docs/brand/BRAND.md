# RushDino Brand Guidelines

RushDino is a local AI workspace: an agent team with one outward identity, working on the operator's machine. The brand is **modern, minimal and professional**, **comfortable over long sessions**, and unmistakable when approvals or failures need a human.

- **Source of truth for values:** [`tokens.json`](tokens.json).
- **Visual check:** run `python3 scripts/brand-preview.py`. It writes [`preview.html`](preview.html) and exits non-zero if any text pair or chart colour misses its contrast target.
- **Implementations:**
  - macOS: `macos/Sources/RushDinoMac/Theme.swift` (the `semantic` tokens with the `nativeSemantic` overrides, see 2.2)
  - Web: `web/src/styles.css` (the same `nativeSemantic` overrides, see 2.2)
  - Landing: `landing/app/globals.css`

## 1. Brand idea

**Calm surface, one clear signal.**

- **Neutral:** near-achromatic grey surfaces keep text crisp and content prominent.
- **Indigo:** the one brand colour; focus, links, live state, user messages, switches and tick boxes that are on, and the single primary action.
- **Amber:** "needs you" — approval gates and warnings.
- **Green** and **red:** done and failed only.

## 2. Colour

### 2.1 Ramps

| Ramp | Role | Key steps |
| --- | --- | --- |
| `neutral` | Canvas, surfaces, lines, text | `950 #0F1014` dark canvas · `0 #FFFFFF` light canvas |
| `indigo` | Brand and accent | `400 #929EFE` on dark · ink `#4749B7` on light |
| `amber` | Attention | `300 #F2B361` on dark · `800 #674103` on light |
| `green` | Success | `300 #86D797` on dark · `800 #025A26` on light |
| `red` | Danger | `300 #FEA69E` on dark · `700 #AE2228` on light |
| `teal`, `sky`, `rose` | Chart series only | — |

OKLCH ramps keep each step's perceived lightness equal across hues.

Charts draw from eight series colours (`series` in `tokens.json`), in this order: indigo, teal, amber, sky, pink, green, purple, grey. Each reaches 3:1 on `surface`.

Light mode uses indigo ink `#4749B7` for accent and `#3A3B99` for links, keeping Rex's chroma without `indigo.600`'s glow on white. Achromatic `neutral.0`–`300` keep large light surfaces from reading lilac.

### 2.2 Semantic tokens

Components use semantic tokens only, each with dark and light values:

| Token | Use |
| --- | --- |
| `canvas` | Window or page background |
| `surface` | Cards, sidebars, panels |
| `surfaceRaised` | Buttons, popovers, menus |
| `surfaceSunken` | Code blocks, trace canvases, logs |
| `fill`, `selection` | Hover fills; selected rows |
| `border`, `borderStrong` | Hairlines; control outlines |
| `text`, `textMuted`, `textSubtle` | Primary copy; secondary copy; low-emphasis meta (captions, footers) |
| `accent`, `onAccent` | Focus ring, indigo marks, and the fill of the primary button, send button and switches and tick boxes that are on; `onAccent` is the label, thumb or check drawn on it |
| `accentHover` | Hover and pressed fill of an `accent` control |
| `icon` | Idle icons in the sidebar, headers and buttons |
| `accentText`, `accentSurface` | Links and inline code; tinted badges and the user's message bubble |
| `attention`, `onAttention`, `attentionSurface` | Approval gates, warnings, spend |
| `attentionFill` | Non-text amber marks: status dots and meters. Never text |
| `success` | Completed, connected, passing |
| `successFill` | Non-text green marks: status dots. Never text |
| `danger`, `dangerSurface` | Failures, destructive actions |
| `syntaxKeyword`, `syntaxString`, `syntaxNumber` | Code highlighting |

macOS overrides neutral tokens with `nativeSemantic` in `tokens.json` and adds `chrome`. Its three layers are `chrome` (frame and sidebar), `canvas` (content panel, inset 4 pt from the window edge with 16 pt corners inside a compact-toolbar window), and `surface` (cards). Omitted overrides retain their `semantic` values. The web app uses the same overrides, mapping `chrome` to its sidebar, `canvas` to the page background and `surface` to cards, so it matches the design mock; the landing page uses `semantic` only.

### 2.3 Contrast targets

Targets exceed WCAG AA for hours of reading:

| Pair | Target |
| --- | --- |
| `text`, `textMuted`, `textSubtle` on `canvas` and `surface` | ≥ 15:1, ≥ 7:1 (AAA), ≥ 4.5:1 |
| The same three on tinted surfaces (`fill`, `selection`, `chrome`, `accentSurface`) | ≥ 12:1, ≥ 5.5:1, ≥ 3.5:1 |
| Status text, links, syntax | ≥ 5.5:1 |
| Button labels, including `onAccent` on `accent` and `accentHover` | ≥ 4.5:1 |
| Accent fill, the switch's off track (`icon`) and chart marks against their background | ≥ 3:1 |

Dark mode uses `#0F1014` to avoid pure-black text halation; light mode uses neutral white `#FFFFFF`. macOS uses a dark `#1B1C1E` content panel on a `#141516` frame, and a light `#FCFCFC` panel on `#F5F5F5`. `scripts/brand-preview.py` checks both palettes against the same targets.

### 2.4 Rules

- **One primary button per view.** `accent` marks that action; two side by side is a bug.
- **Amber only for "needs you."** No decoration or highlights. Running and queued work is indigo.
- **Interaction changes fill.** Hover and press change `accent` to `accentHover`; opacity changes only when disabled (45%).
- **Transparent controls tint in the label's colour.** Danger labels hover on `dangerSurface`, indigo on `accentSurface`, neutral on the shared grey `hover`.
- **Pair status colours with an icon or label:** ✓, ✕, "Awaiting approval".
- **No text gradients or surface glow.** Soft accent rings are allowed only on live state (running dots, streaming replies).

## 3. Logo and mascot

**Pocket Rex** is an indigo baby dinosaur in the **Ready to Rush** pose: a playful forward lean and two planted feet. The app icon is a close-up head filling the tile. Approved sources, prompts, production assets, animation authoring and export requirements live in the [app icon and asset reference](app-icon.md).

- **Palette:**
  - The mark uses `indigo` (400–700) and `neutral` only.
  - Amber may appear as a small accent, such as the mascot's eyes, where it carries the "needs you" meaning.
  - Don't reuse the old teal and lime greens.
- **Mascot:**
  - Keep one character and consistent proportions.
  - Express product states through pose and light, never through recolouring: idle, working, needs you, done, stuck, resting.
  - Keep the mascot out of dense work UI (tables, traces, chat turns). It belongs in onboarding, empty states, marketing and the app icon.
- **App icon:**
  - Follow the macOS icon grid: an 824 px rounded square inside a 1024 px canvas.
  - Fill the tile with the dinosaur head: large eyes, broad muzzle and a clear smile that read at 16–32 px.
  - Provide a single-colour silhouette for template and menu-bar use.
- **Wordmark:**
  - "RushDino" in SF Pro Display or Inter, Semibold or Bold, at −1% tracking.
  - One colour: `text`, or white on indigo.
- **Clear space and minimum size:**
  - Clear space equals the cap height of the wordmark on every side.
  - Minimum size is 16 px for the icon and 96 px wide for the wordmark.

## 4. Typography

| Role | App (SwiftUI) | Web | Size / weight |
| --- | --- | --- | --- |
| Display | SF Pro Display | Inter | 28 / bold, tracking −1% |
| Title | SF Pro | Inter | 20 / semibold |
| Headline | SF Pro | Inter | 17 / semibold |
| Body | SF Pro | Inter | 15 / regular |
| Section title | SF Pro | Inter | 15 / semibold, `text` (a page section); 13 / semibold, `textMuted` (a label inside a dense panel). Sentence case; a count follows in `textSubtle` digits, never after a middle dot. A group of failures takes `danger` |
| Secondary | SF Pro | Inter | 13 / regular |
| Micro, meta | SF Mono | JetBrains Mono | 11 / regular |
| Eyebrow | SF Mono | JetBrains Mono | 11 / semibold, uppercase, +0.08–0.12em. Gates and alerts only: "TOOL REQUEST", "COMMAND REQUEST", "SCOPE REQUEST", "INPUT REQUESTED", "MASTER SWITCH OFF", "ERROR", "ROOT CAUSE" |

Mono is for machine-authored text: ids, timestamps, token counts, paths, commands and terminal output. Gate and alert eyebrows are the only exception; headings and prose use proportional type.

## 5. Layout and components

### 5.1 Foundations

| Foundation | Values |
| --- | --- |
| Spacing | 4-pt base: 2, 4, 8, 12, 16, 24, 32, 48, 64 |
| Radius | `xs 4` tags and inline marks · `sm 6` rows and chips · `md 8` cards, inputs and buttons · `lg 12` sheets, popovers and the composer · `pill` badges |
| Reading column | 768 pt transcript and composer; agent replies span the full column, user bubbles at most 672 pt |
| Elevation | Dark mode: step up the surface token; no shadows. Light mode: a white surface, a `border` hairline and at most a soft shadow (`0 4px 16px` at 6–8% `text`) on floating layers |

### 5.2 Components

Controls are flat: 1 pt hairlines, soft shadows only on floating layers, no lips, wells, gradients or glows. The kit is `macos/Sources/RushDinoMac/Controls/`; the pages smoke renders every control and state to `controls-dark.png` and `controls-light.png`.

- **Primary button:** `accent` fill, `onAccent` label, no outline. Hover and press use `accentHover`; disabled keeps the `accent` face at 45% opacity.
- **Secondary button:** transparent with a `borderStrong` hairline; the default for every button. Hover tints it with `hover`, press with `selection`. A destructive role turns the label `danger` and tints with `dangerSurface` on hover and `danger` at 16% on press.
- **Ghost button:** `textMuted` label, no face until hovered. Icon buttons are 28 pt square ghosts with an `icon` glyph.
- **Text link:** `accentText`, tinted `accentSurface` while hovered.
- **Switch:** a 30 × 18 pill track, `accent` when on (`accentHover` pressed) and `icon` when off, with a round thumb (`onAccent` when on, white when off).
- **Tick box:** an outlined `textSubtle` square (`textMuted` on hover), or an `accent` square with a drawn `onAccent` check. Use it for multi-choice lists; use the switch for a single on/off setting.
- **Segmented control:** a `fill` track with a `surface` pill under the chosen segment. It is never indigo.
- **Tabs:** text buttons; the active tab sits on a `selection` tint.
- **Field:** a `surface` face with a `borderStrong` hairline and a `textSubtle` placeholder; focus draws a 1.5 pt `accent` outline at 65% opacity. Keyboard focus draws a ring on buttons, switches and tick boxes.
- **Menu:** a secondary button showing the current value and a down chevron.
- **Meter:** a 4 pt capsule track filled with the tone's mark colour.
- **Loading:** the menu bar head is the progress bar: an `accent` silhouette at 16% that inks in with `accent` from the leading edge. The launch splash fills it step by step while the server boots; a full-pane load shows it after a 300 ms grace, easing toward 90% until the content arrives. Inline and in-button spinners stay native.
- **Badge:** pill with a status-colour label on `accentSurface`, `attentionSurface` or `dangerSurface`, matching its status. Success badges are outlined.
- **Approval gate card:**
  - `attentionSurface` fill with an `attention` border at about 40%.
  - Mono eyebrow reading "TOOL REQUEST" in `attention`; use the gate and alert labels permitted by [Typography](#4-typography).
  - The exact command in mono.
  - Buttons ordered primary first ("Approve once"), then "Deny".
- **Workflow step:** an 8–10 pt status dot (green done, indigo live with a ring, `borderStrong` pending), then the label.
- **User message bubble:** `accentSurface` fill, `text` colour, `lg` radius, no border. Agent replies sit directly on `canvas`.
- **Error banner or card:** `dangerSurface` fill; says what failed and what happens next.

### 5.3 Motion

- Ease-out durations: 120 ms for hover, press and switch throw; 160 ms for tick drawing; 200 ms for panels; 320 ms for sheets.
- A live state pulses opacity between 1.0 and 0.45 over 3 s, and stops when the state ends.
- Honour Reduce Motion: replace pulses and slides with instant state changes.

### 5.4 Appearance

- The app follows the system appearance by default.
- **Settings → General → Appearance** overrides it with System, Light or Dark. It is stored as the `appearance` user default, so `-appearance light` on the command line forces a mode for testing.
- The landing page follows `prefers-color-scheme`.

## 6. Marketing surfaces

The landing page may extend the app's style within these limits:

- **Display type:**
  - Headings use Bricolage Grotesque Bold, slightly condensed (`wdth` 88–90), tracking −2%. Body and product mocks stay in Inter so they match the app.
  - Hero headings: `clamp(2.75rem, min(6.4vw, 10svh), 6.5rem)`; slide headings: `clamp(2.1rem, min(4.6vw, 7.4svh), 4rem)` to fit short laptop screens.
  - One colour per heading, never a text gradient, and no small caps labels above headings.
- **Illustrations:**
  - Each feature slide is one large product scene built in HTML and SVG from the brand tokens, with its own physical metaphor: the workflow graph, specimen cards for agents, a card catalogue for memory, an odometer for spend, a patch bay for providers, a ticket for approvals.
  - A new workspace starts with five teammates, one per avatar: Triceratops (coral, eager, review), Stego (teal, curious, research), Bronto (gold, calm and dreamy, planning), Parasaur (violet, diligent, writing) and Ankylo (sky, eager, code). Rex (indigo, eager) manages every Project as its PM. Each keeps its colour and avatar everywhere. Main stays the outward identity, shown as Pocket Rex.
  - Indigo means working; amber only waiting for the visitor; green or red resolves a decision. `Soon` badges are neutral.
  - Mocks with sample data say so in plain words ("Sample job", "Sample memories").
  - Scenes leave the bottom-right corner clear for Rex.
- **Story layout:**
  - Full-screen slides, one idea each: a left-aligned headline, one scene and a CTA only where needed.
  - Slides snap with native CSS scroll-snap (`mandatory` from 768 × 700 px up, `proximity` below). Never capture wheel, touch or key events to move between slides.
  - Slides grow beyond the viewport as needed; never cut content off.
  - A dot pager on the right edge and the nav both jump to slides and mark the current one.
- **Motion:**
  - Motion shows the product working (steps running, cables moving, a ticket stamped) or answers a click. No generic fade-and-rise on every element.
  - Slides fade slightly as they scroll in and out, tied to scroll position.
  - Honour Reduce Motion: no transforms, opacity only.
- **Narrator:**
  - Pocket Rex ("Rex") narrates the current slide in first person from one bottom-right popup. Rex introduces itself as your assistant inside RushDino; always call the product RushDino.
  - Each slide's narration is split into two or three short ideas (under ~100 characters), shown one at a time. Every claim must also be on the slide itself.
  - Ideas stream character by character; clicking the text or › reveals them in full. Reduce Motion shows them at once.
  - ‹ and › (or the ← and → keys) page through the ideas. On the last idea, › becomes "Next: {slide} ↓", which moves to the next slide.
  - The visitor can hide the popup; clicking Rex brings it back and starts the note again. On phones and tablets, clicking Rex toggles it.
  - Interactive cards on a slide stay clear of Rex's corner.
- **Claims:**
  - Lead with the feature, then its savings or solution for the visitor. Use plain, short sentences; no stock phrases ("seamless", "supercharge", "not just X, but Y").
  - Anything not shipped yet sits in its feature section with a `Soon` badge right next to that exact item. Nothing unbadged may describe unshipped behaviour.
  - No invented metrics, logos or testimonials.
  - Illustrative numbers in mocks are labelled as examples.
  - Describe what the visitor sees and gets using only terms the app shows (Workflow, Playbook, Stage, Gate, Project, Variant, Master Switch). No file paths, ports, languages, file formats, data structures or internal role and mechanism names.
  - Say data is stored on the Mac, never that it never leaves it: requests go to the model provider the visitor picks.

## 7. Voice and tone

The product voice follows the agent's `SOUL.md`: helpful, not performative.

- **Plain and direct.** Say what happened and what's next. No "Great question!" and no "I'd be happy to help."
- **Honest about risk.** Name the exact command, file or recipient before asking for approval, never after.
- **Warm, not cute.** At most one light line in an empty state, and never in an error.
- **Match the operator's language.** Agents reply in the language the user writes in; product chrome stays in English.

| Situation | Write | Avoid |
| --- | --- | --- |
| Approval | "Run `cargo test --workspace` in RushDino?" | "RushDino would love to run some tests for you! 🦖" |
| Error | "Provider returned 429. Retrying in 8s." | "Oops! Something went wrong." |
| Empty state | "Nothing needs your decision." | "All clear, captain! Time for a coffee ☕" |
| Success | "Workflow finished · 5 steps · 2m 14s" | "Woohoo! Mission accomplished!" |
| Button labels | Verb first: "Approve once", "Open trace" | "OK", "Yes", "Submit" |
