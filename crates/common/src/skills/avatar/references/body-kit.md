# Body kit

A body is composed: one head shape, one or two accessory families, optional marks, an eye style, brows and a palette. Any dinosaur, real or invented, is fair game. The six reference designs at the end are worked examples, not a menu.

## Layout

- Canvas 256 x 256, transparent, one head-and-crest bust centred on x 128. Keep 16 px clear on every side at rest; motion spends more of it.
- Drawn art spans about 170-225 wide and 165-205 tall; the chin or base sits near y 212-232. Wide bodies (frill, cheek spikes, sail) reach 224.
- Layer order, bottom to top: rear accessories, head, marks, brows, eye white, pupil, glint, nostrils, mouth, face extras (blush, lids, mouth open), emotes.
- Flat fills only: no gradients, shadows or outlines. Ink `#171827`, eye white `#ffffff`, tongue `#ff7f96`, blush `#ff8fae` as two ellipses at 40% and 80% opacity.

## Head shapes

Width divided by height is the aspect. Draw with 6-10 bezier points, symmetric unless the asymmetry is the design.

| Shape | Aspect | Feel | Seen in |
|---|---|---|---|
| bell | 1.0-1.5 | friendly, sturdy | Rex |
| pear (tall) | 0.6-1.0 | gentle, tall | Sauropod |
| wide and flat | 1.1-1.8 | heavy, calm | Ankylosaurus |
| round | 0.9-1.1 | soft, young | any hatchling |
| boxy | 1.1-1.3 | blunt, stubborn | a dome-headed design |
| wedge (snout) | 1.2-1.6 | sharp, quick | a raptor or spinosaur |

## Accessory families

Pick one or two. Each accessory has a material and rides the head or the face (the last two columns), and says so in the character file. Each accessory is a filled shape drawn on the head outline with its base overlapping the head. Name it `<family>-<position>` and declare it in the character file.

| Family | Shapes | Zone | Layer | Pivot | Material | Rides | Inspired by |
|---|---|---|---|---|---|---|---|
| lobed crest | 3 lobes | top | behind | each lobe's base | soft | head | Rex-like, Cryolophosaurus |
| hood crest | one swept shape | top | behind | where it meets the head | rigid | head | Parasaurolophus |
| horns | 2-3 | side, front | front | horn base | rigid | face (on the snout or brow), else head | Triceratops, Carnotaurus, Ceratosaurus |
| frill | the head outline itself | top | is the head | none | rigid | head | Triceratops, Styracosaurus |
| plates | 3-5 | top | behind | plate base | rigid | head | Stegosaurus |
| cheek spikes | 2 | side | behind | joint at the head | rigid (soft if drawn as hide) | head | Ankylosaurus, Kentrosaurus |
| sail or fin | 1-3 | top | behind | base line | soft | head | Spinosaurus, Ouranosaurus |
| dome | 1 | top | front | base | rigid | head | Pachycephalosaurus |
| feather tuft | 2-3 | top or side | behind | quill base | soft | head | Yutyrannus, Utahraptor |
| ear bumps | 2 | top | part of the head | none | part of the head | head | Sauropod |
| neck ruff | 1 | side, bottom | behind | head joint | soft | head | Dilophosaurus |
| beak or snout | part of the head | front | is the head | none | part of the head | face | Oviraptor, Psittacosaurus |

Draw every crest, plate, spike or fin behind the head and bury its base well inside the head outline. A crest drawn over the head reads as a hat laid on top of it, and a swing then shows a gap at its edge; behind the head the outline stays clean and the accessory looks grown from it.

The check measures this as `S8`, the share of the accessory's area that is inside the head at its worst frame. The reference designs sit at 13-100% (Stego's centre plate is the lowest) and the first Parasaur crest, which read as detached, sat at 11%. A big accessory (15% of the head's area or more) needs at least 25% inside the head; any accessory under 10% inside warns. A thin channel of background between an accessory and the head (about 24 px2 or more, found by closing the head and accessory by 2 px) is an error: overlap the base by at least 4 px along its whole length. The reference designs leave 2-9 px2. Plan the base for the swing: pivot at the base, and bury it deeper than the swing can uncover.

A body with no separate accessory (the silhouette itself carries the species, as with ear bumps or a beak) is allowed, but the check warns; make sure the outline alone still reads as a dinosaur.

## Marks

Spots, stripes, freckles or a belly patch: up to six filled shapes named `mark-*`, inside the head, in a darker or lighter shade of the body hue. They are static and appear in the SVG. The check keeps them inside the head.

## Eyes and brows

- Style: round, tall oval, sleepy (a lid at 40% at rest), beady (small and close), wide-set, big and shiny. Pupils are about half the eye width and 55-60% of its height, offset up and toward the gaze; the glint sits up-left of the pupil.
- The check accepts eye spacing 28-100 px, radii 8-36 by 10-46, and an eye row 28-72% of the way down the head. A design outside these declares its own ranges in `body.eyes`.
- Brows: always two (`S1` fails a face without them; a design that truly has none lists `brow-left` and `brow-right` in `body.omit`). Their slope is part of the rest face, so pick it from the trait: inner ends lowered reads angry or stern, inner ends raised reads worried or shy, one up reads curious or mischievous, and that only works against a second brow at rest. A lone brow looks like a missing one (`S6`).

## Face layout

The face is judged twice: as a whole, and part by part at every half frame (the `L` checks).

- **As a whole.** The eyes, brows, nostrils and mouth form one block centred on the head (within 6% of its width, `L9`). Each eye white keeps at least 4 px of head around it, at least 3 px of head separates the two eyes, and the rest mouth is no wider than the distance between the eye centres.
- **Brows.** At least 2 px of head shows between the brow stroke (half its width counted) and either eye white at every frame, including when the brows lower for a glare or the eyes widen (`L1`). At least 40% of a brow lies over its own eye, the part over the eye sits above the top of the eye, and no higher than 80% of the eye's height above it (`L2`). The lid is drawn over the brows, so a brow that dips into the eye is cut by the lid when it closes (`L4`).
- **Eyes.** Both pupils look the same way (`L7`, a warning); a glance moves both. The whole pupil stays inside its eye white: the lid covers only the white, so a pupil that pokes out shows as a dark sliver on a closed eye. Each glint sits inside its pupil, both on the same side.
- **Nostrils, mouth, cheeks.** At least 1.5 px of head separates the nostrils and the mouth (`smile`, and `mouth` while open) from the eyes and from each other at every frame. A cheek (`blush-*`) may touch an eye but not overlap it by more than 1 px, and never sits on the mouth or the nostrils (`L8`).

## Palette

- Body saturation 0.5-0.85, lightness 0.5-0.7. Accessories 10-18% darker, highlights about 8% lighter.
- Choose the hue by reading every `avatars/*.character.json` and taking a hue at least 30 degrees from each. Species hues stay on the avatar; the interface keeps amber for "needs you", green for done and red for failed.

## Part names

The checks find parts by name; in the Lottie each group's `nm` is the id.

- `head` (or the name declared in `body.head`; a frill design may call it `frill-head`)
- `eye-left`, `eye-right`: groups holding the white and a `pupil-left` or `pupil-right` group with the pupil and glint
- `nostril-left`, `nostril-right` or a `nostrils` group; `smile` (any mouth or beak line); `brow-left`, `brow-right`
- accessories: the ids declared in the character file
- extras drawn on the face: `fx-<name>`, `lid-*`, `lash-*`, `mouth`, `blush-*`, `mark-*`
- emotes outside the head: `emote-<name>`, or the ids listed in `emotes`

## The character file

`avatars/<name>.character.json` is what later runs and the checker read.

```json
{
  "name": "Bối",
  "species": "Bối the Carnotaurus",
  "role": "accountant",
  "temperament": {
    "trait": "khó tính",
    "secondary": "chăm chỉ",
    "signature": "tut-shake",
    "sheet": {
      "rest": "khó tính: inner brow ends low (slope 22), flat mouth, head tilted back 2 degrees",
      "idle": "khó tính: shallow slow breath, a sigh every 3 seconds, no sway",
      "gaze": "khó tính: a steady stare that slides to a side-eye and back",
      "blink": "khó tính: one slow blink per loop",
      "beat": "khó tính: three stiff beats (huff, tut-shake, crisp turn) on an even rhythm",
      "emote": "khó tính: an anger mark and a steam puff, never a heart",
      "followThrough": "khó tính: the horns snap back with almost no overshoot"
    }
  },
  "body": {
    "head": "head", "headShape": "wedge", "hue": 12, "hueTolerance": 20,
    "accessories": [
      {"re": "^horn-(left|right)$", "count": 2, "zone": "side", "layer": "front"},
      {"id": "nose-horn", "zone": "front", "layer": "front"}
    ],
    "pairs": [["horn-left", "horn-right"]],
    "face": ["brow-left", "brow-right"],
    "omit": [],
    "eyes": {"gap": [28, 100], "rx": [8, 36], "ry": [10, 46], "row": [0.28, 0.72]},
    "aspect": [1.2, 1.6]
  },
  "emotes": ["sweat-drop"]
}
```

- Accessory fields: `id` or `re` with `count`, `material` (required: `rigid` for bone, horn, plate, spike, hood crest, dome or beak, which may not swing, slide or pulse against what they ride; `soft` for ear, tuft, ruff or fleshy lobe, which may swing up to 16 degrees and squash about 15%; the old `rigid: true` still counts), `rides` (`"face"` for a part that sits on the face, such as a nose horn: it lives inside the `face` group and is held to the face instead of the head), `zone` (`top`: centre in the top 30% of the head; `side`: off-centre by more than 15% of the head width; `front`: near the middle and in the lower part), `layer` (`behind` or `front` of the head), `shade` (`darker` warns if the accessory is not darker than the head).
- `pairs` are mirrored about the head. `face` lists extra required parts, `omit` lists required parts this design lacks (`nostrils`, `smile`).
- `temperament.bands` overrides the checked bands for the trait; see `temperament.md`.
- `aspect` is width over height and only warns.

## Teammates differ

Before drawing, read the other character files. A new body needs a hue 30 degrees or more from every teammate and a different head shape or accessory set; its signature beat must differ from every teammate's that shares the trait. The check enforces the hue and warns on the rest when run with `--team avatars`.

## Reference designs

Passed to the checker with `--species NAME`; they need no character file.

| Name | Hue | Head id | Accessories |
|---|---|---|---|
| rex | 239 | `head` | `crest-left`, `crest-center`, `crest-right`, brows |
| triceratops | 5 | `frill-head` | `horn-left`, `horn-right`, `horn-center`, brows |
| stego | 173 | `head` | `plate-left`, `plate-center`, `plate-right`, `brow-left`, `brow-right` |
| sauropod | 43 | `head` | none; large low pupils, brows |
| parasaur | 262 | `head` | `crest`, `side-plate-upper`, `side-plate-middle`, brows |
| ankylo | 210 | `head` | `cheek-spike-left`, `cheek-spike-right`, brows |
