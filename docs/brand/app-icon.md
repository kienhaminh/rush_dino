# RushDino app icon

The icon is a close-up **Pocket Rex** head filling an indigo rounded square. Large eyes, a broad muzzle and the one-tooth smile occupy the tile; the head reaches its sides and bottom. The tile is 824 px inside a 1024 px transparent canvas.

Usage, palette, clear space and minimum sizes follow [Brand §3](BRAND.md#3-logo-and-mascot). This reference owns sources and exports for the mascot, app icon and menu bar.

## Sources and exports

The approved full-body source is `assets/source/ready-to-rush.png`; the icon source `assets/source/full-head.png` was rendered from it with the built-in imagegen tool. Both exact prompts are in [assets/source/README.md](assets/source/README.md). Concept renders (`concepts/`) and the motion library (`animations/`) are local, untracked working folders.

| Production asset | Purpose / size |
| --- | --- |
| `assets/ready-to-rush.png` | Full mascot, 1254 × 1254 |
| `assets/ready-to-rush-head.png` | Transparent head crop, 1024 × 1024 |
| `assets/ready-to-rush-icon.png` | Face-filling app icon, 1024 × 1024 |
| `../../macos/Resources/Assets.xcassets/AppIcon.appiconset/` | All ten macOS sizes |
| `../../landing/public/mascot.png` | Full mascot, 1024 × 1024 |
| `../../landing/public/app-icon.png` | Navigation and get-started icon, 256 × 256 |
| `../../landing/app/icon.png` | Website icon, 512 × 512 |

Required formats: transparent PNG with a clean matte checked on both `canvas` values; SVG for the wordmark and silhouette; the source file.

Re-export from the repository root:

```sh
node scripts/export-brand-assets.mjs
```

The exporter requires the landing project's installed dependencies. It preserves interior colours and shading, removes detached alpha speckles, creates deterministic crops and sizes, and normalizes the icon to the macOS tile grid with clean rounded corners. `dist/brand-assets/ready-to-rush-preview.png` compares the mascot, transparent head and icon on light/dark brand canvas colours, including 32 px and 16 px samples.

`scripts/build-and-run.sh` packages `AppIcon.png` as `AppIcon.icns`, refreshing its cache whenever the source icon changes.

## Mascot animation

In the app, Pocket Rex is a flat vector head drawn by the teammates' avatar rules. `mascot/pocket-rex.svg` is the rest pose; `mascot/pocket-rex.lottie.json` is a 5-second loop (ready-to-rush lean, hop with happy eyes, brow flick, wiggle, double blink and nod); `mascot/pocket-rex.character.json` describes the character. The app plays it above the Main chat greeting and on the empty team page.

Edit the drawing in `scripts/mascot-avatar.py`, then run from the repository root:

```sh
python3 scripts/mascot-avatar.py
```

It writes all three assets and `macos/Sources/RushDinoMac/MascotLottie.swift`, which bundles the loop. Never edit the generated files by hand.

## macOS menu bar

The menu bar uses the approved Ready to Rush logo head from `assets/ready-to-rush-head.png`. Its outline, three-quarter angle, four dorsal nubs, eye positions, eyebrows and smile are traced directly from that image. Both eye shapes are clear cutouts without pupils or highlights; the smile has no tooth. The nostrils are smooth rounded ovals centred on their original positions and enlarged for clarity at menu bar sizes. It is an 18 pt monochrome template image; macOS supplies the colour for the menu bar appearance and selection state. When the kill switch is engaged, the existing `poweroff` symbol remains visible.

`scripts/trace-menu-bar-icon.mjs` traces the approved head into `macos/Sources/RushDinoMac/MenuBarIconContours.swift` and `assets/rushdino-menu-bar.svg`. `MenuBarIcon.swift` renders those contours in SwiftPM and Xcode builds without external image loading. Re-export from the repository root:

```sh
bash scripts/export-menu-bar-icon.sh
```

This re-traces the source and writes the SVG, `assets/rushdino-menu-bar.pdf` and transparent PNGs at 18, 36 and 54 px; it requires the landing project's installed dependencies. For visual verification in a standalone native status item:

```sh
bash scripts/export-menu-bar-icon.sh dist/brand-assets --show
```

Use **Quit Icon Preview** from its menu to end the preview.
