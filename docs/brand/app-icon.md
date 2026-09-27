# RushDino app icon

The icon is a close-up **Pocket Rex** head filling an indigo rounded square. Large eyes, a broad muzzle and the one-tooth smile occupy the tile; the head reaches its sides and bottom. The tile is 824 px inside a 1024 px transparent canvas.

The full-body mascot source is `concepts/pocket-rex-sol/02-ready-to-rush.png`. The icon source is `concepts/pocket-rex-icons/full-head-source.png`, rendered with the built-in imagegen tool from that mascot. Its exact prompt is in `concepts/pocket-rex-icons/README.md`.

Production assets:

- `assets/ready-to-rush.png`: full mascot, 1254 × 1254.
- `assets/ready-to-rush-head.png`: transparent head crop, 1024 × 1024.
- `assets/ready-to-rush-icon.png`: face-filling app icon, 1024 × 1024.
- `../../macos/Resources/Assets.xcassets/AppIcon.appiconset/`: all ten macOS sizes.
- `../../landing/public/mascot.png`: full mascot, 1024 × 1024.
- `../../landing/public/app-icon.png`: navigation and get-started icon, 256 × 256.
- `../../landing/app/icon.png`: website icon, 512 × 512.

Re-export from the repository root:

```sh
node scripts/export-brand-assets.mjs
```

The exporter preserves the full-body source's interior colours and shading, removes detached alpha speckles, and creates deterministic crops and sizes. The generated icon is normalized to the macOS tile grid and clipped to clean rounded corners. It requires the landing project's installed dependencies. The preview at `dist/brand-assets/ready-to-rush-preview.png` shows the mascot, transparent head and app icon on both brand canvas colours, including 32 px and 16 px icon samples.

`scripts/build-and-run.sh` packages `AppIcon.png` as `AppIcon.icns`, refreshing its cache whenever the source icon changes.

## macOS menu bar

The menu bar uses the approved Ready to Rush logo head from `assets/ready-to-rush-head.png`. Its outline, three-quarter angle, four dorsal nubs, eye positions, eyebrows and smile are traced directly from that image. Both eye shapes are clear cutouts without pupils or highlights; the smile has no tooth. The nostrils are smooth rounded ovals centred on their original positions and enlarged for clarity at menu bar sizes. It is an 18 pt monochrome template image; macOS supplies the colour for the menu bar appearance and selection state. When the kill switch is engaged, the existing `poweroff` symbol remains visible.

`scripts/trace-menu-bar-icon.mjs` derives the vector contours from the approved head and writes `macos/Sources/RushDinoMac/MenuBarIconContours.swift` and `assets/rushdino-menu-bar.svg`. `MenuBarIcon.swift` renders those contours directly in both SwiftPM and Xcode builds, with no external image loading. Re-export the reusable assets with:

```sh
bash scripts/export-menu-bar-icon.sh
```

This re-traces the source and writes the SVG, `assets/rushdino-menu-bar.pdf` and transparent PNGs at 18, 36 and 54 px. It requires the landing project's installed dependencies. To mount the production template image in a standalone native status item for visual verification, run:

```sh
bash scripts/export-menu-bar-icon.sh dist/brand-assets --show
```

Use **Quit Icon Preview** from its menu to end the preview.
