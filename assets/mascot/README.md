# RushDino portraits

The illustrated design set covers 16 species. Pocket Rex keeps the blue-violet palette, lavender chin and paired upper teeth of the app icon. In profile the snout can hide the far tooth. Each of the other 15 species has its own silhouette, colour and facial features.

## Artwork

The [model sheets](sheets/) are head-only ImageGen illustrations arranged and revised in VectorCraft. The eight views describe a turn in discrete poses. Their perspective and the spacing of small markings can vary between drawings. The pale background is part of the review artwork.

Each sheet reads from left to right. Directions refer to the screen.

| Row | First | Second | Third | Fourth |
| --- | --- | --- | --- | --- |
| 1 | Front | Front right | Right | Rear right |
| 2 | Back | Rear left | Left | Front left |
| 3 | Rest | Thinking | Reading | Writing |
| 4 | Waiting | Blocked | Done | Hello |

[character.json](character.json) preserves the desktop species order and stored shape keys. For a 1254 px sheet, start with boundaries at `floor(i × 1254 / 4)`. Some long snouts and crests extend beyond an even subdivision. A `cuts` entry such as `x12` overrides horizontal boundary 2 in row 1, counting rows from zero. A `y3` entry moves the boundary before the fourth row. Keep the corresponding gutter values in [atlas.luau](poses/atlas.luau) in sync if replacing a sheet.

## Vector artwork

[RushDino.vectorcraft](RushDino.vectorcraft) contains one editable artboard per species in manifest order. Each [standalone SVG](vector/) has a transparent 314 × 314 viewBox. The drawings use contours, gradients, opacity and clip paths. The Portraits swatch group collects the artwork colours. The front view of each illustrated sheet is the reference. Highlights, small facial asymmetries and shadows are simplified for display at chat size.

Each head is a front-facing rig. Keep the identifiers for both eyes, pupils, eyebrows, jaw, smile and bill. The crest is optional. The smile group carries the lower lip, tongue and teeth. Clip paths move with their parent. A pointed bill has separate coordinates for the hinge and tip. Adjust the anchors in [expressions.luau](motion/expressions.luau) when changing a mouth or eye position.

## Rive projects

- [motion](motion/) contains the 16 vector heads, rig controls, animation and props. The artboard is named `RushDino`. The `Portrait` state machine uses the `Portrait` view model. Its `species` value selects the gallery at 0 or a single character at 1–16 in [manifest order](character.json). Use `state` for expression and activity. Switch on `still` to sample a representative pose and stop advancing. The background is transparent by default and accepts AARRGGBB.
- [poses](poses/) embeds the original illustrated sheets. Select `pose` 0–7 for the eight views or 8–15 for the illustrated expressions. The extra focused state belongs to the vector rig. Keep the large reference project outside application bundles.

| State | Activity | First frame in review |
| --- | --- | --- |
| 0 | Rest | 0, 906 |
| 1 | Thinking | 80 |
| 2 | Reading | 198 |
| 3 | Writing | 305 |
| 8 | Focused work | 415 |
| 4 | Waiting | 511 |
| 5 | Blocked | 597 |
| 6 | Done | 688 |
| 7 | Hello | 802 |

The gallery completes whole idle cycles over 16 seconds. Each character uses its own period when shown alone. A change of activity starts from the current blend. The script draws the props at portrait scale and only advances the selected character in single mode.

## Desktop

The desktop [Rust renderer](../../crates/desktop/dino/src/portrait/) embeds the 16 SVGs. It parses each frontal rig on first use. The nine Rive state indices are stable. Desktop adds Searching (9) and Collaborating (10), species-specific gestures, and a one-shot turn. These additions live in Rust. The app ships without a Rive player. Keep the Rive projects, reference images and review videos outside the desktop bundle.

The original palette and Happy expression reproduce the reference. Saved colors tint skin materials and saved expressions blend out as the bot starts work. During reading, Rust draws both sides of the page turn. In the CLI preview, the page disappears after crossing the book spine. Desktop [handwriting](../../crates/desktop/dino/src/portrait/writing.rs) uses the same path for the eyes and the pencil tip. Only the sections drawn with the tip down leave ink. The completed line fades as the pencil returns.

Only the inspector advances a clock. It draws the first frame synchronously and keeps at most one background render in flight. Badges follow the frame actually displayed. Roster and picker images share a 20 MiB pixel cache. Reducing motion or hiding the window suspends animation requests.

Hovering for 1.35 seconds on an idle portrait starts a ten-second [turn](../../crates/desktop/dino/src/portrait/turn/). It finishes once even if the pointer leaves. A new activity interrupts the turn. The renderer projects the near and far features independently and rasterizes a temporary SVG for the visible frame. The other 15 species use the first two rows of their sheets as landmarks. Rex uses the revised [single-row crest](turnarounds/rex.png). The face turns with its performance expression, then returns to the saved expression.

To review the desktop renderer from `crates/desktop`, run the command below. Use `--live` in place of `--turn` to review all 11 activities, or omit both trailing arguments to reproduce the Rive gallery timing. The example writes raw RGB video to stdout and timing measurements to stderr. With `--angles`, it instead writes one transparent SVG per line in species order at 15-degree intervals.

```sh
cargo run --release --locked -p rushdino-dino --example portrait_reel -- --turn | \
  ffmpeg -f rawvideo -pixel_format rgb24 -video_size 960x960 -framerate 60 -i - \
    -c:v libx264 -crf 14 -pix_fmt yuv420p -movflags +faststart /tmp/RushDino-Rust.mp4
```

## Reproduce a review

Use [Rive CLI](https://rive.app/docs/cli/getting-started) 1.14.1 and Node from this directory. The video command needs FFmpeg with drawtext and libx264. Set `RUSHDINO_FONT` to a font file with Vietnamese glyphs outside macOS. The CLI needs a graphics session for rendering.

```sh
node import-portraits.mjs --check
rive motion --verify
rive motion --data=species=1 --data=state=2
rive poses --data=species=1 --data=pose=6
node preview.mjs /tmp/RushDino-Rive.mp4
```

After editing the SVGs, run `node import-portraits.mjs` to regenerate the RML portrait layers and then verify again. The importer preserves the view model, state machine, backdrop and Luau script. The checked-in [VectorCraft](https://craft.wiki/apps/vectorcraft/automate-vectorcraft/) document is an editable snapshot. Re-export the corresponding named SVG after changes there.

The signed [rushdino.riv](rushdino.riv) export includes a Rive splash screen on startup. Local preview captures show the artwork directly. Editing the source does not update the signed binary. To rebuild it after review, use the [local publish command](https://rive.app/docs/cli/publishing) from this directory with a signed-in CLI, `rive motion --publish=local --output-dir=..`. This signs the script through Rive and counts toward the workspace allowance. The desktop renderer and the full-body image in the repository README are maintained separately.
