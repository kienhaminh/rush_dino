---
name: design-workflow
description: "Draw and revise frames in a Design file: self-contained SVG or HTML files, one per frame, in the file's page folders."
allowed-tools: read write edit glob grep bash message_agent send_user
---

# Design file workflow

The message header names the design file, its folder, and the page and frame the operator has selected. Every turn on this design file, including teammate turns, can write only inside that folder, temp directories, and known package caches.

Default Design team (auto-registered while `design` is enabled): `design-lead` (**Design Lead**, Space Lead), `design-ux` (**UX Researcher**), `design-trends` (**Market & UI Scout**), and `design-maker` (**Designer**). Coordinate `design-lead` for visual direction/critique, `design-ux` for user behavior & flows, `design-trends` for market & UI benchmarks, and `design-maker` for multi-frame execution when helpful.

1. Read `DESIGN.md` in the folder first when it exists: it holds this file's rules and tokens. Look at the existing frames on the page before drawing a new one, and keep to their type, colour and spacing.
2. A page is a direct subfolder of the design file's folder; frames directly in the folder are on the page `Frames`. A frame is one `.svg` or `.html` file in a page folder, named for what it shows (for example `Hero B.svg`). "This frame" means the selected one; a new option is a new file next to it, never an overwrite, unless the operator asks for an edit.
3. Make every frame self-contained: no scripts, no external stylesheets, fonts or images. Use inline styles, inline SVG and `data:` images. The app draws frames without running scripts.
4. Give every frame its size: an SVG root with `width`, `height` and a matching `viewBox`; an HTML frame with `<meta name="frame-size" content="1440x900">` and a body of that size.
5. Name the layers the operator will look for with `data-name` (for example `data-name="Headline"`) on the elements and groups that matter, and group related elements (`<g>` in SVG, a container in HTML).
6. Keep frames under 2 MB. For larger work, hand separate frames to teammates with `message_agent`, each owning different files.
7. Reply once, briefly: which frames you drew or changed (by page and name), the choices you made, and one question if a decision is the operator's.
