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

Pick one or two. Each accessory is a filled shape drawn on the head outline with its base overlapping the head. Name it `<family>-<position>` and declare it in the character file.

| Family | Shapes | Zone | Layer | Pivot | Inspired by |
|---|---|---|---|---|---|
| lobed crest | 3 lobes | top | behind | each lobe's base | Rex-like, Cryolophosaurus |
| hood crest | one swept shape | top | behind | where it meets the head | Parasaurolophus |
| horns | 2-3 | side, front | front | horn base | Triceratops, Carnotaurus, Ceratosaurus |
| frill | the head outline itself | top | is the head | none | Triceratops, Styracosaurus |
| plates | 3-5 | top | behind | plate base | Stegosaurus |
| cheek spikes | 2 | side | behind | joint at the head | Ankylosaurus, Kentrosaurus |
| sail or fin | 1-3 | top | behind | base line | Spinosaurus, Ouranosaurus |
| dome | 1 | top | front | base | Pachycephalosaurus |
| feather tuft | 2-3 | top or side | behind | quill base | Yutyrannus, Utahraptor |
| ear bumps | 2 | top | part of the head | none | Sauropod |
| neck ruff | 1 | side, bottom | behind | head joint | Dilophosaurus |
| beak or snout | part of the head | front | is the head | none | Oviraptor, Psittacosaurus |

A body with no separate accessory (the silhouette itself carries the species, as with ear bumps or a beak) is allowed, but the check warns; make sure the outline alone still reads as a dinosaur.

## Marks

Spots, stripes, freckles or a belly patch: up to six filled shapes named `mark-*`, inside the head, in a darker or lighter shade of the body hue. They are static and appear in the SVG. The check keeps them inside the head.

## Eyes and brows

- Style: round, tall oval, sleepy (a lid at 40% at rest), beady (small and close), wide-set, big and shiny. Pupils are about half the eye width and 55-60% of its height, offset up and toward the gaze; the glint sits up-left of the pupil.
- The check accepts eye spacing 28-100 px, radii 8-36 by 10-46, and an eye row 28-72% of the way down the head. A design outside these declares its own ranges in `body.eyes`.
- Brows: none, two, or one. Their slope is part of the rest face: inner ends lowered reads angry or stern, inner ends raised reads worried or shy, one up reads curious or mischievous.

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

- Accessory fields: `id` or `re` with `count`, `zone` (`top`: centre in the top 30% of the head; `side`: off-centre by more than 15% of the head width; `front`: near the middle and in the lower part), `layer` (`behind` or `front` of the head), `shade` (`darker` warns if the accessory is not darker than the head).
- `pairs` are mirrored about the head. `face` lists extra required parts, `omit` lists required parts this design lacks (`nostrils`, `smile`).
- `temperament.bands` overrides the checked bands for the trait; see `temperament.md`.
- `aspect` is width over height and only warns.

## Teammates differ

Before drawing, read the other character files. A new body needs a hue 30 degrees or more from every teammate and a different head shape or accessory set; its signature beat must differ from every teammate's that shares the trait. The check enforces the hue and warns on the rest when run with `--team avatars`.

## Reference designs

Passed to the checker with `--species NAME`; they need no character file.

| Name | Hue | Head id | Accessories |
|---|---|---|---|
| rex | 239 | `head` | `crest-left`, `crest-center`, `crest-right` |
| triceratops | 5 | `frill-head` | `horn-left`, `horn-right`, `horn-center`, brows |
| stego | 173 | `head` | `plate-left`, `plate-center`, `plate-right`, `brow-right` |
| sauropod | 43 | `head` | none; large low pupils |
| parasaur | 262 | `head` | `crest`, `side-plate-upper`, `side-plate-middle` |
| ankylo | 210 | `head` | `cheek-spike-left`, `cheek-spike-right`, brows |
