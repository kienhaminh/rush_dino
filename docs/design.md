---
title: "Design system"
---

RushDino is a local platform for working with a team of AI agents on the operator's machine. The design is **quiet grey with one blue signal**, **flat and tonal**: modern, minimal and professional, **comfortable over long sessions**, and unmistakable when approvals or failures need a human.

- **Design references:** the [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC) artifact holds tokens, component cards (anatomy, variants, states), mascot and menu-bar assets; the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas holds light/dark artboards for every screen. This file states the rules; the artifacts show them.
- **Implementations** carry the token values:
  - Web: `web/src/styles/tokens.css`, which keeps shadcn variable names and maps them to these tokens in its header
  - macOS: `macos/Sources/RushDinoMac/Theme.swift`
  - Landing: `landing/app/globals.css`

  A token change updates all three and the Design System artifact in the same task.

## 1. Idea

**Quiet grey, one blue signal.**

- **Neutral:** dark-first, near-achromatic layers (the Reason Machines palette) keep text crisp and content prominent.
- **Flat and tonal:** a white `canvas` work area on a grey `chrome` frame. Items stand out by a grey `item` fill, not by borders or shadows; hairlines only divide structure.
- **Primary:** the one primary action per view is an inverse button: near-black in light, near-white in dark.
- **Blue:** a signal, never a button face: focus, switches and tick boxes that are on, unread, running work, the selected node, the first chart series.
- **Amber:** "needs you": approval gates and warnings.
- **Green** and **red:** done and failed only.

## 2. Colour

### 2.1 Semantic tokens

Components use semantic tokens only, each with dark and light values; the values live in the Design System's `tokens.json`.

| Token | Use |
| --- | --- |
| `chrome` | Window frame and outer rail; the darkest layer in dark mode, a light grey frame in light |
| `canvas` | The work area: one panel holding the page and its sidebars; white in light |
| `item` | Cards, grouped lists, the bot's chat bubble, the ask box, Kanban columns: a grey fill on `canvas`, with no border or shadow |
| `itemRaised` | A card sitting on `item`, such as a Kanban card in its column: `canvas` in light, a step above `item` in dark |
| `surface` | Control faces: secondary buttons, fields, the chosen segment, the composer |
| `surfaceRaised` | Menus, popovers, dialogs, the command palette; separated by `shadowFloat` |
| `surfaceSunken` | Code, traces, logs |
| `fill`, `selection` | Hover faces, fields and select triggers; pressed and chosen rows |
| `hair`, `hairStrong` | Structural dividers (the sidebar, header and drawer edges); control and composer rings. Translucent `text`, so they read on every layer |
| `border`, `borderStrong` | Opaque hairlines where a translucent one cannot sit; tick-box rings |
| `text`, `textMuted`, `textSubtle` | Primary copy; secondary copy and ghost labels; section labels, counts, timestamps, placeholders |
| `icon` | Idle icons |
| `primary`, `onPrimary`, `primaryHover` | The inverse button: the one primary action |
| `accent`, `onAccent`, `accentHover` | Blue signal marks (web `--signal`) |
| `accentText`, `accentSurface` | Links and tags; tinted badges and avatars |
| `attention`, `onAttention`, `attentionSurface`, `attentionFill` | Approval gates, warnings, spend; `attentionFill` for non-text marks |
| `success`, `successFill`, `successSurface` | Completed, connected, passing |
| `danger`, `dangerSurface` | Failures, destructive actions |
| `series1`–`series8` | Charts, in order (slate blue first) |
| `syntaxKeyword`, `syntaxString`, `syntaxNumber` | Code highlighting on `surfaceSunken` |
| `shadowFloat`, `shadowControl` | Floating layers (with their hairline ring); active segmented controls. Nothing else casts a shadow, the composer included |

### 2.2 Contrast targets

Measured on the worst layer (`item` in light, `surface` in dark):

| Pair | Target |
| --- | --- |
| `text` | ≥ 15:1 |
| `textMuted`, `textSubtle` | ≥ 5.6:1; ≥ 4.5:1 (keep `textSubtle` off `fill`) |
| Status text, links, syntax | ≥ 4.2:1 light, ≥ 5.6:1 dark |
| `onPrimary` on `primary` | ≥ 15:1 |
| `onAccent` on `accent`; `accent` marks | ≥ 4.9:1; ≥ 3.2:1 |

Tick-box rings (`borderStrong`) are 1.7:1, so an unchecked box always carries its label.

### 2.3 Rules

- **One primary button per view.** Two inverse buttons side by side is a bug.
- **Blue is never a button face.** It marks state; the action is the inverse button.
- **Amber only for "needs you."** Running and queued work is blue.
- **Fill, not lines.** An item is set apart by `item` fill; a hairline only separates regions (rail and work area, sidebar and page, page and drawer). No card borders, no resting card shadows.
- **Interaction changes fill.** Hover is `fill`, pressed and chosen `selection`; opacity changes only when disabled (45%).
- **Pair status colours with an icon or label:** a check, a cross, "Awaiting approval".
- **No text gradients or surface glow.** Soft blue halos only on focused fields and live state.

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
| `assets/logo-silhouette.svg` | Single-colour head silhouette; the web page mark |
| `assets/mascot/full-body.png` | Full-body Ready to Rush render; the repository README |
| `assets/mascot/head.svg` | Flat vector head at rest |
| `assets/mascot/head.lottie.json` | 5-second head loop played by the macOS app |
| `assets/mascot/character.json` | Branded mascot character description |
| `macos/Resources/Assets.xcassets/AppIcon.appiconset/` | macOS app icon |
| `landing/public/`, `landing/app/icon.png` | Landing mascot and icons |
| `docs/logo/` | Docs site logo (head plus wordmark, light and dark) and favicon, copied from `head.svg` |

Edit the mascot drawing in `scripts/mascot-avatar.py` and run `python3 scripts/mascot-avatar.py`; it writes `head.svg`, `head.lottie.json`, `character.json` and `macos/Sources/RushDinoMac/MascotLottie.swift`. Never edit the generated files by hand. The macOS menu-bar icon is an 18 pt monochrome template rendered from `MenuBarIconContours.swift`.

Agent avatars use deterministic procedural SVG faces stored in `bots.avatar_json` (customizable shape, expression, and colour, animated by live working mood), with uppercase display-name initials (falling back to ID) when no procedural avatar is rendered. Main is drawn the same way with a fixed `circle` · `happy` · `blue` face; the web app no longer shows the branded mascot.

## 4. Typography

One family carries everything: Be Vietnam Pro for headings, UI and prose, JetBrains Mono for machine-authored text (ids, timestamps, token counts, paths, commands, terminal output). The web bundles both (`@fontsource`); macOS embeds the same two families (`macos/Resources/Fonts`) at the same scale. Weights 400 and 500; 600 only for display and heading. Hierarchy comes from size and the three text colours.

| Role | Size / line, weight, tracking | Use |
| --- | --- | --- |
| Display | 32 / 40, 600, −2% | One per view |
| Heading | 24 / 30, 600, −1.5% | Page heading, headline number |
| Title | 20 / 26, 500, −1% | Dialog and empty-state titles |
| Headline | 15 / 22, 500 | Card headlines, the answer's lead line |
| Body | 14 / 21, 400 | Transcript, documents, list rows |
| Section title | 14 / 20, 500 | A page section, in `text` |
| Section label | 13 / 18, 400 | The label above a grouped list, in `textSubtle` |
| Secondary | 13 / 18, 400 | Meta lines, secondary copy, default UI text |
| Micro | 12 / 16 mono, 400 | Ids, timestamps, tokens, paths, commands |
| Eyebrow | 11 / 16 mono, 500, +6%, uppercase | Gate and alert labels only, such as "INPUT REQUESTED" |

Controls set their own type: 13 px medium at the default size, 12 px at `sm`, 14 px at `lg` and in pill tabs; 11 px medium badges, 12 px chips. On the web, Tailwind's `text-xs`…`text-3xl` are micro, secondary, body, headline, title, heading and display.

## 5. Layout and components

### 5.1 Foundations

| Foundation | Values |
| --- | --- |
| Spacing | 4-pt grid: 4, 8, 12, 16, 24, 32, 48, 64. Cards and grouped lists pad 16 (6 around rows); pages pad 24 (16 on phones) |
| Radius | `xs 4` inline marks, keycaps, tick boxes · `sm 6` labelled and icon buttons, segmented controls, menu items (5 at the `sm` size and for badges and segments; 7 for the segmented track) · `md 10` fields, selects, rows, alerts · `lg 14` cards, grouped lists, menus, the palette, the composer, bubbles · `pill` pill tabs, chips, switches, the composer send button |
| Reading column | 768 pt; bubbles at most 80% of it |
| Heights | Buttons, inputs, selects and segmented controls: `sm` 24, default 28, `lg` 32; pill tabs 32; list rows 40; menu items 32; palette items 40. Icons 16 (14 at `sm`) |
| Lists over tables | Settings, libraries and history are grouped lists (label outside, rows inside one card, no dividers). Tables are for numbers |

### 5.2 Components

Each component's card in the Design System holds its anatomy, variants and states. Kits: `web/src/components/ui/` (shadcn Base Nova components) and `macos/Sources/RushDinoMac/Controls/`.

Component source owns appearance and supported variants; screens compose those variants and control placement. Do not restyle shared slots from page CSS or global selectors. Keep application layout CSS separate from component skins; consumer `className` is limited to layout. `bun run lint` checks this with `@shadcn/lint` across all screens, and with Stylelint for the values in stylesheets. Fixed brand artwork keeps its palette.

- **Inline feedback:** routine errors, save results, connection updates and contextual guidance sit inline with their owning form, section or action, using the shared Alert inline appearance without a border or filled panel. Boxed callouts are reserved for decisions or approvals that need a distinct boundary.
- **Buttons:** labelled buttons are `sm` (6 px) rectangles, 5 px at the `sm` size. Primary is the inverse button; secondary is a `surface` face with a `hairStrong` ring; ghost is a `textMuted` label with no face until hovered; destructive is `danger` on `dangerSurface`. Icon buttons are square with the same radius and an `icon` glyph.
- **Fields and selects:** a `hairStrong` hairline on a `canvas` face (deepening to `borderStrong` on hover, no drop shadow); `textSubtle` placeholder; numeric inputs use `NumberInput` (`react-number-format` with tabular numerals, locale grouping/affixes, and no native browser spinner arrows). Focus rings `accent` with a soft blue halo. Every other control focuses to a 2 px `accent` outline, offset 2 px.
- **Switch and tick box:** `accent` when on with an `onAccent` thumb or check; an unchecked tick box is a `borderStrong` ring.
- **Shell:** the outer rail sits on `chrome`: **Home**, **Brain**, **Board**, **Spaces**, a divider, the enabled Spaces' screens, then subscription quota rings and **Settings** (with the connection dot) at the bottom. The chosen rail item is a `canvas` face in a `hairStrong` ring. The work area is one `canvas` panel inset 8 px from the window edge with `lg` corners and no border; a page sidebar inside it is `canvas` too, divided from the page by a `hair` line.
- **Navigation:** pill tabs with `textSubtle` counts for page views, a segmented control (a 7 px `fill` track holding 5 px segments) for in-place switches, menus for picking, ⌘K command palette for everything.
- **Overlays:** dialogs, sheets, popovers, tooltips and menus are `surfaceRaised` with `shadowFloat` over a `chrome` scrim where modal.
- **Model picker:** one popover in two columns, never a menu inside a popover. The left column is a narrow rail of icons: Auto, then each connection as its provider logo alone, with the connection name in the tooltip and a check on the saved one; the right column names the connection being browsed, then searches and lists its models by readable name (the provider's own name, else one made from the ID such as "Claude Sonnet 4.5"; the raw ID stays in the tooltip), with a check on the saved choice and a "Use …" row for a typed model ID where the connection accepts one. "Manage providers" sits at the foot.
- **Status:** dots and badges are neutral unless the colour means something. A status dot is `accent` for running, `attentionFill` for waiting, `successFill` for done, `danger` for failed and `icon` for idle, with a label beside it; chips name branches, PRs and counts. Approval gates sit on `attentionSurface`, name the agent and the exact command, "Allow" first.
- **Chat:** bubbles on both sides: the user's bubble at the end on an `accent` face with `onAccent` text (in dark, `accent` mixed 22% into `surface`, so it does not glare), RushDino's bubble and the ask box at the start on `item`, with no border or shadow. Consecutive bubbles from one sender sit 4 px apart; a change of sender adds 16 px. A time label ("Today 9:41", "Yesterday 14:02", "12 Nov 9:41") sits centred above the first message of a day and above a message that follows a gap of 30 minutes or more. A handoff note ("Messaged …", "Reply from …") names one or two bots as chips (avatar, name, team role) that open their conversations, and three or more bots compact into an avatar stack (folding past three into `+N`). Agent work traces live in Traces.
- **Composer:** a `surface` box with a `hairStrong` ring (deepening on focus) and no shadow; single-row by default (leading tools, text field, trailing tools ending in a circular send button) that expands to place the text above the toolbar when multiline or showing status or chips. Every chat surface uses the same composer.
- **Scrollbars:** a 10 px clear track and a 6 px `border` pill thumb, shown while the pointer or focus is inside the scroller; long content uses the shared ScrollArea.
- **Icons:** Lucide on the web (1.75 stroke), 16 px in buttons and rows, 14 px in small controls; 20/24/32 only for standalone or empty-state art. No Unicode glyphs as icons.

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

The product voice matches Dino's default tone: helpful, not performative.

- **Plain and direct.** Say what happened and what's next.
- **Honest about risk.** Name the exact command, file or recipient before asking for approval.
- **Warm, not cute.** At most one light line in an empty state, never in an error.
- **Match the operator's language.** Agents reply in the user's language; product chrome stays in English.

| Situation | Write | Avoid |
| --- | --- | --- |
| Approval | "Run `cargo test --workspace` in RushDino?" | "RushDino would love to run some tests for you! 🦖" |
| Error | "Provider returned 429. Retrying in 8s." | "Oops! Something went wrong." |
| Empty state | "Nothing needs your decision." | "All clear, captain! Time for a coffee ☕" |
| Success | "Run finished · 5 steps · 2m 14s" | "Woohoo! Mission accomplished!" |
| Button labels | Verb first: "Allow", "Open trace" | "OK", "Yes", "Submit" |
