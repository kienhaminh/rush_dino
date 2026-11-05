# RushDino design system

RushDino is a local AI workspace: an agent team with one outward identity, working on the operator's machine. The design is **modern, minimal and professional**, **comfortable over long sessions**, and unmistakable when approvals or failures need a human.

- **Design references:** the [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC) artifact holds tokens, components, mascot and menu-bar assets; the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas holds light/dark artboards for every screen. This file states the rules; the artifacts show them.
- **Implementations** carry the token values:
  - macOS: `macos/Sources/RushDinoMac/Theme.swift`
  - Web: `web/src/styles/tokens.css`, which keeps shadcn variable names and maps them to these tokens in its header
  - Landing: `landing/app/globals.css`

  A token change updates all three and the Design System artifact in the same task.

## 1. Idea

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

OKLCH ramps keep each step's perceived lightness equal across hues. Charts draw from eight series colours, in this order: indigo, teal, amber, sky, pink, green, purple, grey. Each reaches 3:1 on `surface`.

Light mode uses indigo ink `#4749B7` for accent and `#3A3B99` for links. Achromatic `neutral.0`–`300` keep large light surfaces from reading lilac.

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
| `text`, `textMuted`, `textSubtle` | Primary copy; secondary copy; low-emphasis meta |
| `accent`, `onAccent` | Focus ring, indigo marks, and the fill of the primary button, send button and on switches and tick boxes; `onAccent` is the label, thumb or check drawn on it |
| `accentHover` | Hover and pressed fill of an `accent` control |
| `icon` | Idle icons in the sidebar, headers and buttons |
| `accentText`, `accentSurface` | Links and inline code; tinted badges and the user's message bubble |
| `attention`, `onAttention`, `attentionSurface` | Approval gates, warnings, spend |
| `attentionFill` | Non-text amber marks: status dots and meters. Never text |
| `success` | Completed, connected, passing |
| `successFill` | Non-text green marks: status dots. Never text |
| `danger`, `dangerSurface` | Failures, destructive actions |
| `syntaxKeyword`, `syntaxString`, `syntaxNumber` | Code highlighting |

The app has three layers: `chrome` (frame and sidebar), `canvas` (content panel, inset 4 pt from the window edge with 16 pt corners) and `surface` (cards). macOS uses a dark `#1B1C1E` panel on a `#141516` frame and a light `#FCFCFC` panel on `#F5F5F5`; the web app maps `chrome` to its sidebar, `canvas` to the page and `surface` to cards. The landing page uses the plain canvas values (`#0F1014` dark, `#FFFFFF` light).

### 2.3 Contrast targets

| Pair | Target |
| --- | --- |
| `text`, `textMuted`, `textSubtle` on `canvas` and `surface` | ≥ 15:1, ≥ 7:1, ≥ 4.5:1 |
| The same three on tinted surfaces (`fill`, `selection`, `chrome`, `accentSurface`) | ≥ 12:1, ≥ 5.5:1, ≥ 3.5:1 |
| Status text, links, syntax | ≥ 5.5:1 |
| Button labels, including `onAccent` on `accent` and `accentHover` | ≥ 4.5:1 |
| Accent fill, the switch's off track (`icon`) and chart marks against their background | ≥ 3:1 |

### 2.4 Rules

- **One primary button per view.** `accent` marks that action; two side by side is a bug.
- **Amber only for "needs you."** No decoration or highlights. Running and queued work is indigo.
- **Interaction changes fill.** Hover and press change `accent` to `accentHover`; opacity changes only when disabled (45%).
- **Transparent controls tint in the label's colour.** Danger labels hover on `dangerSurface`, indigo on `accentSurface`, neutral on the shared grey hover.
- **Pair status colours with an icon or label:** a check, a cross, "Awaiting approval".
- **No text gradients or surface glow.** Soft accent rings only on live state (running dots, streaming replies).

## 3. Logo and mascot

**Pocket Rex** is an indigo baby dinosaur in the **Ready to Rush** pose: a playful forward lean and two planted feet. The app icon is a close-up head filling the tile.

- **Palette:** `indigo` (400–700) and `neutral` only. Amber may appear as a small accent where it means "needs you". No teal or lime greens.
- **Mascot:** one character with consistent proportions. Express states through pose and light, never recolouring. Keep it out of dense work UI (tables, traces, chat turns); it belongs in onboarding, empty states, marketing and the app icon.
- **App icon:** an 824 px rounded square inside a 1024 px canvas, filled by the head; it must read at 16–32 px. A single-colour silhouette serves template and menu-bar use.
- **Wordmark:** "RushDino" in SF Pro Display or Inter, Semibold or Bold, −1% tracking, one colour (`text`, or white on indigo).
- **Clear space and minimum size:** clear space equals the wordmark's cap height; minimum 16 px for the icon and 96 px wide for the wordmark.

### Assets in the repository

| Asset | Used by |
| --- | --- |
| `assets/logo-silhouette.svg` | Single-colour head silhouette; the web Project page mark |
| `assets/mascot/full-body.png` | Full-body Ready to Rush render; the repository README |
| `assets/mascot/head.svg` | Flat vector head at rest |
| `assets/mascot/head.lottie.json` | 5-second head loop played by the web and macOS apps |
| `assets/mascot/character.json` | Character description checked by the avatar rules |
| `macos/Resources/Assets.xcassets/AppIcon.appiconset/` | macOS app icon |
| `landing/public/`, `landing/app/icon.png` | Landing mascot and icons |

Edit the mascot drawing in `scripts/mascot-avatar.py` and run `python3 scripts/mascot-avatar.py`; it writes `head.svg`, `head.lottie.json`, `character.json` and `macos/Sources/RushDinoMac/MascotLottie.swift`. Never edit the generated files by hand. The macOS menu-bar icon is an 18 pt monochrome template rendered from `MenuBarIconContours.swift`.

## 4. Typography

| Role | App (SwiftUI) | Web | Size / weight |
| --- | --- | --- | --- |
| Display | SF Pro Display | Inter | 30 / bold, tracking −1% |
| Heading | SF Pro | Inter | 24 / semibold: a page title or a headline number |
| Title | SF Pro | Inter | 20 / semibold |
| Headline | SF Pro | Inter | 18 / semibold |
| Body | SF Pro | Inter | 16 / regular |
| Section title | SF Pro | Inter | 16 / semibold, `text` (a page section); 14 / semibold, `textMuted` (a label inside a dense panel). Sentence case; a count follows in `textSubtle` digits, never after a middle dot. A group of failures takes `danger` |
| Secondary | SF Pro | Inter | 14 / regular |
| Micro, meta | SF Mono | JetBrains Mono | 12 / regular |
| Eyebrow | SF Mono | JetBrains Mono | 12 / semibold, uppercase, +0.08–0.12em. Gates and alerts only, such as "INPUT REQUESTED", "MASTER SWITCH OFF", "ERROR" |

The sizes follow the Tailwind scale (12, 14, 16, 18, 20, 24, 30) with line heights of 16, 20, 24, 28, 28, 32 and 36 on the 4-pt grid. Mono is for machine-authored text: ids, timestamps, token counts, paths, commands and terminal output. Headings and prose use proportional type.

## 5. Layout and components

### 5.1 Foundations

| Foundation | Values |
| --- | --- |
| Spacing | 4-pt grid on a 16 pt root: 4, 8, 12, 16, 24, 32, 48, 64, with 1–2 pt optical nudges only. Pages and sidebars inset their content 16 pt |
| Radius | `xs 4` tags and inline marks · `sm 6` rows and chips · `md 8` cards, inputs and buttons · `lg 12` sheets, popovers and the composer · `pill` badges |
| Reading column | 768 pt transcript and composer; agent replies span the full column, user bubbles at most 672 pt |
| Elevation | Dark mode: step up the surface token; no shadows. Light mode: a white surface, a `border` hairline and at most a soft shadow (`0 4px 16px` at 6–8% `text`) on floating layers |

### 5.2 Components

Controls are flat: 1 pt hairlines, soft shadows only on floating layers, no lips, wells, gradients or glows. Kits: `macos/Sources/RushDinoMac/Controls/` and `web/src/components/ui/`.

Web controls use the installed shadcn Base Nova components. Component source owns
appearance and supported variants; screens compose those variants and control
placement. Do not restyle shared slots from page CSS or global selectors. Keep
application layout CSS separate from component skins; consumer `className` is
limited to layout. `bun run lint` checks this with `@shadcn/lint` across all
screens, and with Stylelint for the values in stylesheets. Fixed brand artwork
keeps its palette.

- **Inline feedback:** Routine errors, save results, connection updates and contextual guidance sit inline with their owning form, section or action. Use the shared Alert inline appearance without a border or filled panel; retain the specific message, status semantics and recovery actions. Boxed callouts are reserved for decisions or approvals that need a distinct boundary. Toasts and empty-page states retain their own surfaces.

- **Primary button:** `accent` fill, `onAccent` label, no outline. Hover and press use `accentHover`; disabled keeps the face at 45% opacity.
- **Secondary button:** transparent with a `borderStrong` hairline; the default for every button. Hover tints it, press uses `selection`. A destructive role turns the label `danger`, tinting with `dangerSurface` on hover and `danger` at 16% on press.
- **Ghost button:** `textMuted` label, no face until hovered. Icon glyphs default to 16 px regardless of button size; extra-small buttons and dense metadata use 12 px. Input-group actions share the same scale. Button hit areas are sized independently.
- **Text link:** `accentText`, tinted `accentSurface` while hovered.
- **Switch:** a 30 × 18 pill track, `accent` when on and `icon` when off, with a round thumb.
- **Tick box:** an outlined `textSubtle` square, or an `accent` square with an `onAccent` check. Use it for multi-choice lists; use the switch for a single setting.
- **Segmented control:** a `fill` track with a `surface` pill under the chosen segment. Never indigo.
- **Tabs:** text buttons; the active tab sits on a `selection` tint.
- **Field:** a `surface` face with a `borderStrong` hairline and a `textSubtle` placeholder; focus draws a 1.5 pt `accent` outline at 65% opacity. Keyboard focus draws a ring on buttons, switches and tick boxes.
- **Menu:** a secondary button showing the current value and a down chevron.
- **Meter:** a 4 pt capsule track filled with the tone's mark colour.
- **Loading:** the menu-bar head is the progress bar: an `accent` silhouette at 16% that inks in from the leading edge. A full-pane load shows it after a 300 ms grace. Inline and in-button spinners stay native.
- **Badge:** pill with a status-colour label on `accentSurface`, `attentionSurface` or `dangerSurface`. Success badges are outlined.
- **Approval gate card:** `attentionSurface` fill with an `attention` border at about 40%; names the agent and why it needs an OK; the exact command in mono; "Allow" first, then "Deny".
- **Workflow step:** an 8–10 pt status dot (green done, indigo live with a ring, `borderStrong` pending), then the label.
- **User message bubble:** `accentSurface` fill, `text` colour, `lg` radius, no border. Agent replies sit directly on `canvas`.
- **Error banner or card:** `dangerSurface` fill; says what failed and what happens next.
- **Icons:** Lucide React, 16 px by default across navigation, headers and actions. Use only 12, 16, 20, 24 or 32 px glyphs: 12 for dense metadata, 16 for controls, and 20/24/32 for standalone or empty-state illustrations. Keep glyph dimensions independent of the root font size. No Unicode glyphs as icons.

### 5.3 Motion

- Ease-out durations: 150 ms for hover, press, switch throw and tick drawing; 200 ms for panels; 300 ms for sheets.
- A live state pulses opacity between 1.0 and 0.45 over 3 s and stops when the state ends.
- Other loops: 1 s for spinners and flowing edges, 1.5 s for pulses and typing dots, 2 s for shimmer.
- Honour Reduce Motion: replace pulses and slides with instant state changes.

### 5.4 Appearance

- The apps follow the system appearance by default. **Settings → General → Appearance** overrides it with System, Light or Dark.
- The landing page follows `prefers-color-scheme` until the visitor picks light or dark.

## 6. Marketing surfaces

The landing page may extend the app's style within these limits:

- **Display type:** headings use Bricolage Grotesque Bold, slightly condensed (`wdth` 88–90), tracking −2%; body and product mocks stay in Inter. One colour per heading, no text gradients, no small-caps labels above headings.
- **Illustrations:** each feature slide is one large product scene in HTML and SVG with its own physical metaphor. The teammates keep their colour and avatar everywhere: Triceratops (coral, review), Stego (teal, research), Bronto (gold, planning), Parasaur (violet, writing), Ankylo (sky, code) and Rex (indigo, PM). Main is shown as Pocket Rex. Sample data says so in plain words. Scenes leave the bottom-right corner clear for Rex.
- **Story layout:** full-screen slides, one idea each, snapping with native CSS scroll-snap; never capture wheel, touch or key events. Slides grow as needed; never cut content off.
- **Motion:** shows the product working or answers a click; no generic fade-and-rise. Reduce Motion: opacity only.
- **Narrator:** Pocket Rex narrates each slide in first person from one bottom-right popup, in two or three short ideas that are also on the slide.
- **Claims:** lead with the feature, then what it saves the visitor. No stock phrases, invented metrics, logos or testimonials. Unshipped items carry a `Soon` badge next to that exact item. Use only terms the app shows. Say data is stored on the Mac, never that it never leaves it.

## 7. Voice and tone

The product voice follows the agent's `SOUL.md`: helpful, not performative.

- **Plain and direct.** Say what happened and what's next.
- **Honest about risk.** Name the exact command, file or recipient before asking for approval.
- **Warm, not cute.** At most one light line in an empty state, never in an error.
- **Match the operator's language.** Agents reply in the user's language; product chrome stays in English.

| Situation | Write | Avoid |
| --- | --- | --- |
| Approval | "Run `cargo test --workspace` in RushDino?" | "RushDino would love to run some tests for you! 🦖" |
| Error | "Provider returned 429. Retrying in 8s." | "Oops! Something went wrong." |
| Empty state | "Nothing needs your decision." | "All clear, captain! Time for a coffee ☕" |
| Success | "Workflow finished · 5 steps · 2m 14s" | "Woohoo! Mission accomplished!" |
| Button labels | Verb first: "Allow", "Open trace" | "OK", "Yes", "Submit" |
