# RushDino Brand Guidelines

RushDino is a local AI workspace: an agent team with one outward identity that does the operator's work on their own machine. The brand has to read as **modern, minimal and professional**, stay **comfortable over long sessions**, and make the moments that need a human (approvals, failures) impossible to miss.

- **Source of truth for values:** [`tokens.json`](tokens.json).
- **Visual check:** run `python3 scripts/brand-preview.py`. It writes [`preview.html`](preview.html) and exits non-zero if any text pair or chart colour misses its contrast target.
- **Implementations:**
  - macOS: `macos/Sources/RushDinoMac/Theme.swift` (the `semantic` tokens with the `nativeSemantic` overrides, see 2.2)
  - Landing: `landing/app/globals.css`

## 1. Brand idea

**Calm surface, one clear signal.**

- **Neutral** surfaces are near-achromatic greys, so text stays crisp and nothing competes with the content.
- **Indigo** is the one brand colour. It marks the primary action, focus, links and live state.
- **Amber** means "needs you": approval gates and warnings.
- **Green** and **red** mean done and failed, and nothing else.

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

The ramps are built in OKLCH, so each step has the same perceived lightness across hues.

Light mode takes its accent from ink `#4749B7`, a deeper member of the indigo family that keeps Rex's chroma (with `#3C3CA1` for hover, `#3A3B99` for links and `#2B2B79` for the key lip): full-chroma `indigo.600` glows on white. `neutral.0`–`300` are achromatic, so large light surfaces never read lilac.

### 2.2 Semantic tokens

Components use semantic tokens only. Each token has a dark and a light value:

| Token | Use |
| --- | --- |
| `canvas` | Window or page background |
| `surface` | Cards, sidebars, panels |
| `surfaceRaised` | Buttons, popovers, menus |
| `surfaceSunken` | Code blocks, trace canvases, logs |
| `fill`, `selection` | Hover fills; selected rows |
| `border`, `borderStrong` | Hairlines; control outlines |
| `text`, `textMuted`, `textSubtle` | Primary copy; secondary copy; low-emphasis meta (captions, footers) |
| `accent`, `onAccent` | Primary action fill and its label |
| `accentText`, `accentSurface` | Links and inline code; tinted badges |
| `attention`, `onAttention`, `attentionSurface` | Approval gates, warnings, spend |
| `attentionFill` | Non-text amber marks: status dots and meters. Never text |
| `success` | Completed, connected, passing |
| `danger`, `dangerSurface` | Failures, destructive actions |
| `key`, `keyHover`, `keyHighlight`, `keyLip` | Secondary key face, its hover face, the catch-light along its top edge, and the lip it rests on (at least 1.5:1 against the face) |
| `accentHover`, `accentHighlight`, `accentLip` | The same parts of the primary (indigo) key |
| `wellShade`, `wellLight` | Inner top shade and bottom light of a recessed well (fields, tracks, meters) |
| `thumb`, `thumbHover`, `thumbLip`, `thumbMark` | Switch thumb face, its hover face, its lip, and the glyph engraved on it |
| `syntaxKeyword`, `syntaxString`, `syntaxNumber` | Code highlighting |

The macOS app overrides the neutral tokens with `nativeSemantic` in `tokens.json` and adds `chrome`. It draws the window in three layers: `chrome` (the window frame and the sidebar), `canvas` (the content panel, inset 4 pt from the window edge with 12 pt corners) and `surface` (cards on that panel). Every token that `nativeSemantic` leaves out keeps its `semantic` value. The web uses `semantic` only.

### 2.3 Contrast targets

These targets sit above WCAG AA on purpose: the app is read for hours.

| Pair | Target |
| --- | --- |
| `text` on any surface | ≥ 15:1 |
| `textMuted` on any surface | ≥ 7:1 (AAA) |
| `textSubtle` on any surface | ≥ 4.5:1 |
| Status text, links, syntax | ≥ 5.5:1 |
| Button labels | ≥ 4.5:1 |
| Accent fill and chart marks against their background | ≥ 3:1 |

Dark mode uses `#0F1014`, not pure black, to avoid halation around text. Light mode uses pure white `#FFFFFF`, so content areas stay neutral. The macOS app lifts its dark content panel to `#1B1C1E` on a `#141516` frame, and its light panel is `#FCFCFC` on a `#F5F5F5` frame. The same targets apply to both palettes, and `scripts/brand-preview.py` checks both.

### 2.4 Rules

- **One accent per view.** Indigo marks the single primary action. Two indigo buttons side by side is a bug. Where two surfaces each own a primary, a pending decision wins: while the Decisions panel shows cards, the composer's Send drops to a secondary key, and only the first card keeps an indigo Approve. A chat docked beside another page always yields its Send to that page.
- **Amber only for "needs you."** Never use it for decoration or highlights.
- **Status colours never carry meaning alone.** Pair them with an icon or a label (✓, ✕, "Awaiting approval").
- **No gradients on text, no glow on surfaces.** A soft accent ring is allowed only on live state (a running dot, a streaming reply).

## 3. Logo and mascot

The mascot is **Pocket Rex**, an indigo baby dinosaur. The selected pose is **Ready to Rush**, with a playful forward lean and two planted feet. The approved render is `assets/source/ready-to-rush.png`; production exports are in `assets/`. The app icon uses a close-up head that fills the tile, sourced from `assets/source/full-head.png`. Both generation prompts are in `assets/source/README.md`.

Run `node scripts/export-brand-assets.mjs` from the repository root to export the mascot, head crop, website icon and macOS icon sizes. It also writes a light/dark comparison to `dist/brand-assets/ready-to-rush-preview.png`. Exporting requires the landing project's installed dependencies.

Concept renders (`concepts/`) and the Pocket Rex motion library (`animations/`) are local working folders and are not tracked in git.

The logo follows these rules:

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
- **Exports:**
  - Transparent PNG with a clean matte: check it on both `canvas` values.
  - SVG for the wordmark and silhouette.
  - The source file.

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

Mono is for machine-authored text only: ids, timestamps, token counts, paths, commands and terminal output. Never set headings or prose in mono; the gate and alert eyebrows are the one exception, so they stand apart from everything else.

## 5. Layout and components

### 5.1 Foundations

| Foundation | Values |
| --- | --- |
| Spacing | 4-pt base: 2, 4, 8, 12, 16, 24, 32, 48, 64 |
| Radius | `xs 4` tags and inline marks · `sm 6` rows and chips · `md 8` cards, inputs and buttons · `lg 12` sheets, popovers and the composer · `pill` badges |
| Reading column | 768 pt transcript and composer; agent replies span the full column, user bubbles at most 672 pt |
| Elevation | Dark mode: step up the surface token; no shadows. Light mode: a white surface, a `border` hairline and at most a soft shadow (`0 4px 16px` at 6–8% `text`) on floating layers |

### 5.2 Components

Controls are physical parts: keys rise on a hard lip, fields and tracks sink into wells, a switch thumb throws across its track. Depth comes only from hard edges (a 1 pt catch-light, a 1.5–2.5 pt lip, a 1 pt inner shade), never from blur, glow or gradient. The face is stroked; the lip is a plain fill, never stroked, so a key reads as a face over its side rather than as stacked hairlines. The kit lives in `macos/Sources/RushDinoMac/Controls/`; the pages smoke renders every control in every state to `controls-dark.png` and `controls-light.png`.

- **Primary key:** `accent` face on an `accentLip` lip, `onAccent` label. One per view. Disabled, or yielding the view's accent to a pending decision, it renders as a secondary key.
- **Secondary key:** `key` face with a `borderStrong` outline on a `keyLip` lip; the default for every button. A destructive role turns only the label `danger`.
- **Pressing a key** sinks its face onto the lip; hover brightens the face (`keyHover`, `accentHover`).
- **Ghost button:** `textMuted` label, no face until hovered; sinks into a well while pressed. Icon buttons are square ghosts.
- **Text link:** `accentText`, underlined while hovered.
- **Slide switch:** a keyed thumb on a recessed track engraved **I** (on, `accent` track) and **O** (off, well track), so state never rests on colour alone. The Master Switch is the large switch: an `accent` track while autonomy runs (live state), a `dangerSurface` track with a `danger` edge when it is off, a power glyph on the thumb.
- **Tick box:** an empty well, or a small indigo key with a drawn check. Use it for multi-choice lists; use the switch for a single on/off setting.
- **Segmented control:** a well with a neutral key that slides to the selected segment. It is never indigo, so the view's primary key stays its only accent.
- **Field:** a well with a `borderStrong` outline and a `textSubtle` placeholder; focus draws a 2 pt `canvas` gap and then a 2 pt `accent` ring outside the well. Keyboard focus draws the same ring on keys, switches and tick boxes, so it stays visible on an indigo key.
- **Menu:** a secondary key showing the current value and an up-down chevron.
- **Meter:** a 6 pt well filled with the tone's mark colour.
- **Loading:** the menu bar head is the progress bar: an `accent` silhouette at 16% that inks in with `accent` from the leading edge. The launch splash fills it step by step while the server boots; a full-pane load shows it after a 300 ms grace, easing toward 90% until the content arrives. Inline and in-button spinners stay native.
- **Badge:**
  - Pill shape.
  - Label in the status colour on its matching surface token: `accentSurface`, `attentionSurface` or `dangerSurface`.
  - Success badges are outlined.
- **Approval gate card:**
  - `attentionSurface` fill with an `attention` border at about 40%.
  - Mono eyebrow reading "TOOL REQUEST" in `attention`: the one sanctioned mono-caps label.
  - The exact command in mono.
  - Buttons ordered primary first ("Approve once"), then "Deny".
- **Plan step:** an 8–10 pt status dot (green done, indigo live with a ring, `borderStrong` pending), then the label.
- **User message bubble:** `accent` fill, `onAccent` text, `lg` radius, no border. Agent replies sit directly on `canvas`.
- **Error banner or card:** `dangerSurface` fill; says what failed and what happens next.

### 5.3 Motion

- Durations:
  - 120 ms for hover, 90 ms for a key press.
  - 160 ms for a switch throw or a tick drawing in.
  - 200 ms for panels.
  - 320 ms for sheets.
- Use ease-out.
- A live state pulses opacity between 1.0 and 0.45 over 3 s, and stops when the state ends.
- Honour Reduce Motion: replace pulses and slides with instant state changes.

### 5.4 Appearance

- The app follows the system appearance by default.
- **Settings → General → Appearance** overrides it with System, Light or Dark. It is stored as the `appearance` user default, so `-appearance light` on the command line forces a mode for testing.
- The landing page follows `prefers-color-scheme`.

## 6. Marketing surfaces

The landing page may go further than the app, within these limits.

- **Display type:**
  - Headings use Bricolage Grotesque Bold, slightly condensed (`wdth` 88–90), tracking −2%. Body and product mocks stay in Inter so they match the app.
  - Hero headings scale with `clamp(2.75rem, min(6.4vw, 10svh), 6.5rem)`, slide headings with `clamp(2.1rem, min(4.6vw, 7.4svh), 4rem)`, so a slide fits short laptop screens too.
  - One colour per heading, never a text gradient, and no small caps labels above headings.
- **Illustrations:**
  - Each feature slide is one large product scene built in HTML and SVG from the brand tokens, with its own physical metaphor: the plan graph, specimen cards for agents, a card catalogue for memory, an odometer for spend, a patch bay for providers, a ticket for approvals.
  - Sample agents are a herd of dinosaurs led by Rex, named after their species and shown as "name, job" (Ptera, research; Para, writing; Bronto, planning; Anky, code; Tri, review). Each keeps one colour and monogram everywhere (teal, rose, sky, indigo, grey). Only Rex has mascot art; the others are cued by monogram, colour and footprints until their art exists.
  - Indigo means working. Amber means only one thing: waiting for the visitor. Green or red resolves a decision. `Soon` badges are neutral.
  - Mocks with sample data say so in plain words ("Sample job", "Sample memories").
  - Scenes leave the bottom-right corner clear for Rex.
- **Story layout:**
  - The page is a sequence of full-screen slides, one idea per slide: a left-aligned headline, one scene and a CTA only where needed.
  - Slides snap with native CSS scroll-snap (`mandatory` from 768 × 700 px up, `proximity` below). Never capture wheel, touch or key events to move between slides.
  - A slide may grow past the viewport when its content needs it; nothing is cut off.
  - A dot pager on the right edge and the nav both jump to slides and mark the current one.
- **Motion:**
  - Motion shows the product working (steps running, cables moving, a ticket stamped) or answers a click. No generic fade-and-rise on every element.
  - Slides fade slightly as they scroll in and out, tied to scroll position.
  - Honour Reduce Motion: no transforms, opacity only.
- **Narrator:**
  - Pocket Rex ("Rex") sits bottom right and narrates the current slide in one popup, in the first person. Rex introduces itself as your assistant inside RushDino; the product itself is always called RushDino.
  - Each slide's narration is split into two or three short ideas (under ~100 characters), shown one at a time. Every claim must also be on the slide itself.
  - Each idea streams in character by character; clicking the text or › shows it in full. Reduce Motion shows it at once.
  - ‹ and › (or the ← and → keys) page through the ideas. On the last idea, › becomes "Next: {slide} ↓", which moves to the next slide.
  - The visitor can hide the popup; clicking Rex brings it back and starts the note again. On phones and tablets, clicking Rex toggles it.
  - Interactive cards on a slide stay clear of Rex's corner.
- **Claims:**
  - Lead with the feature, then say what it saves or solves for the visitor. Plain, short sentences; no stock phrases ("seamless", "supercharge", "not just X, but Y").
  - Anything not shipped yet sits in its feature section with a `Soon` badge right next to that exact item. Nothing unbadged may describe unshipped behaviour.
  - No invented metrics, logos or testimonials.
  - Illustrative numbers in mocks are labelled as examples.
  - Describe what the visitor sees and gets. No file paths, ports, languages, file formats, data structures or internal role and mechanism names; use only terms the app itself shows (Plan, Playbook, Stage, Gate, Project, Variant, Master Switch).
  - Say data is stored on the Mac, never that it never leaves it: requests go to the model provider the visitor picks.

## 7. Voice and tone

The product voice follows the agent's `SOUL.md`: genuinely helpful, not performative.

- **Plain and direct.** Say what happened and what's next. No "Great question!" and no "I'd be happy to help."
- **Honest about risk.** Name the exact command, file or recipient before asking for approval, never after.
- **Warm, not cute.** At most one light line in an empty state, and never in an error.
- **Match the operator's language.** Agents reply in the language the user writes in; product chrome stays in English.

| Situation | Write | Avoid |
| --- | --- | --- |
| Approval | "Run `cargo test --workspace` in RushDino?" | "RushDino would love to run some tests for you! 🦖" |
| Error | "Provider returned 429. Retrying in 8s." | "Oops! Something went wrong." |
| Empty state | "Nothing needs your decision." | "All clear, captain! Time for a coffee ☕" |
| Success | "Plan finished · 5 steps · 2m 14s" | "Woohoo! Mission accomplished!" |
| Button labels | Verb first: "Approve once", "Open trace" | "OK", "Yes", "Submit" |
