# RushDino Design System

**Quiet grey, one blue signal — flat and tonal.** Dark-first neutral surfaces, white `canvas` work area on a grey `chrome` frame, items separated by `item` fill rather than borders or shadows.

- **Artifacts:** [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC) (tokens, component cards, assets) · [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) (screen artboards).
- **UI rules & workflow:** [DESIGN_RULES.md](DESIGN_RULES.md).

## 1. Colour

Semantic tokens only. Exact light/dark values live in the token file (see [Implementations](#implementations)).

- **Layers:** `chrome` (window frame, outer rail) · `canvas` (work area, sidebars) · `item` (cards, grouped lists, bot bubbles, ask box, Kanban columns) · `itemRaised` (card on `item`) · `surface` (control faces, composer) · `surfaceRaised` (menus, popovers, dialogs, palette) · `surfaceSunken` (code, traces, logs).
- **Interactive & dividers:** `fill` (hover, fields) · `selection` (pressed/chosen) · `hair` / `hairStrong` (translucent dividers, control/composer rings) · `border` / `borderStrong` (opaque hairlines, checkbox rings).
- **Content:** `text` · `textMuted` · `textSubtle` · `icon`.
- **Actions & signals:** `primary` / `onPrimary` / `primaryHover` (inverse button: black in light, white in dark) · `accent` / `onAccent` / `accentHover` / `accentText` / `accentSurface` (blue signal, never a button face) · `attention` / `onAttention` / `attentionSurface` / `attentionFill` (amber: approvals & warnings) · `success` / `successFill` / `successSurface` (done) · `danger` / `dangerSurface` (failed/destructive).
- **Data & code:** `series1`–`series8` (slate blue first) · `syntaxKeyword` / `syntaxString` / `syntaxNumber`.
- **Elevation:** `shadowFloat` (floating overlays) · `shadowControl` (active segmented controls).
- **Contrast targets** (worst layer: `item` light / `surface` dark): `text` & `onPrimary` ≥ 15:1; `textMuted` ≥ 5.6:1; `textSubtle` ≥ 4.5:1 (off `fill`); status/links/syntax ≥ 4.2:1 light / ≥ 5.6:1 dark; `onAccent` ≥ 4.9:1; `accent` marks ≥ 3.2:1.

## 2. Typography

**Be Vietnam Pro** for UI, headings, and prose; **JetBrains Mono** for machine-authored text (IDs, timestamps, tokens, paths, commands). Weights `400` and `500` (`600` only for Display and Heading).

| Role | Size / Line | Weight | Tracking | Use |
| --- | --- | --- | --- | --- |
| Display | 32 / 40 | 600 | −2% | One per view |
| Heading | 24 / 30 | 600 | −1.5% | Page heading, headline metric |
| Title | 20 / 26 | 500 | −1% | Dialogs, empty states |
| Headline | 15 / 22 | 500 | 0 | Card headlines, lead line |
| Body | 14 / 21 | 400 | 0 | Transcript, docs, rows |
| Section title | 14 / 20 | 500 | 0 | Page section (`text`) |
| Section label / Secondary | 13 / 18 | 400 | 0 | List labels (`textSubtle`), meta, default UI |
| Micro | 12 / 16 | 400 | 0 | Mono: IDs, timestamps, paths, commands |
| Eyebrow | 11 / 16 | 500 | +6% | Mono uppercase: gate & alert labels only |

Controls: `13px` medium default (`12px` `sm`, `14px` `lg` & pill tabs, `11px` medium badges, `12px` chips).

## 3. Foundations

- **Spacing:** 4-pt grid (`4, 8, 12, 16, 24, 32, 48, 64`). Cards/lists pad `16` (`6` around rows); pages pad `24`.
- **Radius:** `xs 4` (marks, keycaps, checkboxes) · `sm 6` (buttons, segmented controls, menu items; `5` for `sm` controls/badges/segments, `7` segmented track) · `md 10` (fields, selects, rows, alerts) · `lg 14` (cards, lists, menus, palette, composer, bubbles, work panel) · `pill` (pill tabs, chips, switches, send button).
- **Heights & width:** controls `24 / 28 / 32` (`sm / default / lg`); pill tabs & menu items `32`; list & palette rows `40`; reading column `768px` (chat bubbles ≤ 80%).
- **Icons:** Lucide (`1.75` stroke), `16px` default (`14px` `sm`; `20/24/32` standalone/empty art).

## 4. Components

Anatomy & variants come from `gpui_component` and the shared views in `crates/desktop/src/views/`. Key surface specs:

- **Buttons:** `sm` (`6px`) rectangles (`5px` at `sm`) — Primary (inverse), Secondary (`surface` + `hairStrong`), Ghost (`textMuted`), Destructive (`danger` on `dangerSurface`), square Icon buttons.
- **Fields & selects:** `canvas` face with `hairStrong` ring (`borderStrong` hover, no shadow), `accent` focus halo; numeric inputs use tabular numerals.
- **Shell:** outer rail on `chrome` (chosen item: filled glyph on a filled `selection` face, no ring). The app runs flush like a macOS sidebar app, with no window header row: rail, page sidebars and the `canvas` work area run to the top edge of the window. Rail and page sidebars share `chrome` with no divider between them; the `canvas` work area reaches the window edges, separated from the sidebar by `hair`. The traffic lights float over the top-left `chrome` corner: the rail's first item starts below them, and whatever would sit under them is inset to clear them (content starts about `92px` from the window edge) — a sidebar's first header row starts beside the lights, a sidebar without one starts below them, and a page without a sidebar insets its title row; content that already clears them stays put. Page header rows are `46px`, centred on the lights. The window drags from its top: the rail above its items, the blank parts of sidebar, page and panel header rows, and, on pages or panels without a header row (Spaces, Settings content, the bot inspector, Space gates and empty or loading screens, the connect screen), their blank top and title, which scroll away with the content. Page content and controls never drag the window; a header row that floats over scrolling content (the chat transcript's) takes the presses there itself. The app moves the window itself, so a drag does not tile at screen edges or carry the window to another Space. In full screen the lights go away, and the insets with them. On macOS the `chrome` region (rail, page sidebars) is translucent window vibrancy over the desktop behind it, tinted to the `chrome` value and falling back to opaque `chrome` when the system reduces transparency; the `canvas` work area, `item` content and floating layers stay opaque.
- **Navigation & overlays:** pill tabs with `textSubtle` counts, segmented controls (`7px` `fill` track, `5px` segments); overlays use `surfaceRaised` + `shadowFloat` over `chrome` scrim.
- **Model picker:** single 2-column popover (left: Auto + provider logo rail; right: searchable readable model list + "Manage providers").
- **Feedback & status:** inline borderless `Alert` for routine feedback; boxed callouts only for decisions/approvals (`attentionSurface`, names agent + exact command, `Allow` first). Status dots: `accent` running, `attentionFill` waiting, `successFill` done, `danger` failed, `icon` idle.
- **Chat & composer:** user bubble at end (`accent` / `onAccent`; dark mixes 22% `accent` into `surface`), bot bubble & ask box at start (`item`, borderless); `4px` same-sender / `16px` sender-change spacing; centred day/30-min timestamps; handoff chips fold into avatar stack at 3+. Shared `surface` + `hairStrong` composer expands from single-row when multiline.
- **Scrollbars:** `10px` clear track, `6px` `border` pill thumb on hover/focus.

## 5. Motion & Appearance

- **Ease-out transitions:** `150ms` (hover, press, switch, tick) · `200ms` (panels) · `300ms` (sheets).
- **Loops:** `1s` (spinners, flowing edges) · `1.5s` (pulses, typing dots) · `2s` (shimmer) · `3s` (live opacity `1.0 → 0.45`, stops when idle).
- **Appearance:** follows system preference by default; Settings → General → Appearance overrides (`System`, `Light`, `Dark`).

## 6. Brand, Avatars & Voice

- **Pocket Rex** (indigo `400–700` + neutral; amber accent only for "needs you"): onboarding, empty states, marketing, app icon (`824px` in `1024px`). Source script: `scripts/mascot-avatar.py` (never hand-edit generated files). Wordmark: `RushDino` Semibold/Bold, `−1%` tracking.
- **Agent avatars:** deterministic procedural SVG faces (`bots.avatar_json`, initials fallback); Main uses fixed `circle · happy · blue`.
- **Voice:** plain, direct, honest about risk (exact command/file on approvals), warm not cute, English chrome / user-language agent replies, verb-first buttons (`Allow`, `Open trace`).
- **Marketing (`landing/`):** Bricolage Grotesque Bold (`wdth` 88–90, `−2%` tracking) for display headings, Inter for body/mocks, native CSS scroll-snap slides, no invented metrics/testimonials, `Soon` badge on unshipped items.

## Implementations

`theme.rs` is the only design-token source; a token change updates it and the Design System artifact together:

| Surface | Token file |
| --- | --- |
| Desktop (GPUI) | [crates/desktop/src/theme.rs](crates/desktop/src/theme.rs) |
