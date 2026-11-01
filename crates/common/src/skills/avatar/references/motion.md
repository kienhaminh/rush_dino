# Motion

How to build the Lottie and move it in character. Read `temperament.md` first: the trait sets which beats, how many, and the spring and amplitude numbers used below.

## Lottie file

- Header: `v "5.13.0"`, `fr 24`, `ip 0`, `op 120`, `w 256`, `h 256`, `assets []`, one shape layer.
- Items are `gr`, `sh`, `el`, `fl`, `st`, `tr` only. No images, text, expressions, effects, masks, mattes, gradients, trim paths, repeaters or blend modes.
- Group nesting is the rig: `fit > idle > body > pose > parts`. `fit` scales the drawing into the margin, `idle` is breathing and sway, `body` is hops and squash, `pose` is tilt and nod. Put each group's `tr` last in `it`. Lottie draws the first item on top, so emit children in reverse of SVG order. Give the face parts their own `face` group inside `pose` so the whole face can slide over the head.
- Pivot: set the transform's `a` and `p` to the pivot, then animate `p` as pivot plus offset. Rotation is degrees, clockwise positive; scale is percent.
- Strokes use round caps and joins (`lc 2`, `lj 2`). Path tangents `i` and `o` are relative to their vertex.
- Keyframes are `{t, s:[...], o:{x,y}, i:{x,y}}` with no `e`; the next key supplies the end. Linear is `o .167/.167`, `i .833/.833`. Easings: out `.22 .61 .36 1`, in `.55 .06 .68 .19`, in-out `.42 0 .58 1`. Keep `y` within 0-1; make overshoot with extra keys.
- Springs and follow-through are baked one key per frame with linear easing, only over the frames where the property moves. Round to 2 decimals. Aim under 120 KB.
- Colours never animate. Opacity and scale may. Anything absent from the rest pose (mouth, blush, lids, steam, emotes) starts at `s [x,0]`, `s [0,0]` or `o 0`.

One group and one animated property:

```json
{"ty":"gr","nm":"eye-left","it":[
  {"ty":"el","p":{"a":0,"k":[96,129]},"s":{"a":0,"k":[52,62]},"d":1},
  {"ty":"fl","c":{"a":0,"k":[1,1,1,1]},"o":{"a":0,"k":100},"r":1},
  {"ty":"tr","a":{"a":0,"k":[96,129]},"p":{"a":0,"k":[96,129]},"s":{"a":0,"k":[100,100]},
   "r":{"a":1,"k":[{"t":0,"s":[0],"o":{"x":0.42,"y":0},"i":{"x":0.58,"y":1}},{"t":30,"s":[4],"o":{"x":0.42,"y":0},"i":{"x":0.58,"y":1}},{"t":120,"s":[0]}]},
   "o":{"a":0,"k":100},"sk":{"a":0,"k":0},"sa":{"a":0,"k":0}}]}
```

## Motion rules

- **Idle never stops.** `idle` breathes: scale `[100+a, 100-0.7a]` with a 1.4-1.6, period 40, 60 or 120 frames (the trait picks), plus a sway of at most 2 degrees over 120. Both start and end at rest. Between beats add the trait's tics from `temperament.md`.
- **Order:** eyes move first, the head follows 2-3 frames later, accessories lag 3-5 frames, the face slides at most 3 px over the head.
- **Anticipate, act, overshoot, settle.** How much is the trait: eager overshoots 15-20%, calm and stern about 0. Bake hops, nods and tilts through the damped follower below, with the omega and zeta the trait gives. Cap accessory swing at 12-16 degrees.
- **Squash and stretch** keep volume: `sx` is about `10000 / sy`, within 10%. Scale about the base anchor so the chin stays planted.
- **Gaze:** a glance takes 3 frames with 1-2 px overshoot; pupils travel at most a third of the eye radius; add 1.3 px of slow drift. How often and where is the trait: steady, scanning, darting or averted.
- **Blink with a lid, never by squashing the eye.** The lid is a head-coloured cap clipped to the eye ellipse, coverage 0-1 from the top. A blink is close 2 frames, hold 1, open 2, and a closed-eye line (a shallow smile arc in ink) shows, on hold keys, only while coverage is at least 0.95 (`L5`), and always while the eye is fully covered (`L6`). Half-lids for sleepy or glaring hold coverage 0.3-0.45; tilt the chord for a glare. Happy eyes are lids held at 1 for as long as a `^` arc of stroke 7 shows; switch the arc on hold keys, never fade it over an opening lid. A wink closes one lid only.
- **Widening keeps the layout.** An eye that widens, a mouth that opens or a cheek that appears must keep the face layout of `body-kit.md` at its biggest frame, not only at rest. Scale an eye from a point low in the eye when a nostril sits under it, keep a looking pupil inside its eye white (`L7`), and open the mouth below the nostrils (`L8`).
- **Mouth** grows from its top edge (scale `[100,0]` to `[104,108]` to `[100,100]` over 7 frames) while the smile stroke fades out; the tongue sits inside.
- **Emotes** live outside the head, at most 20 px, fully inside the margin. They pop `0 -> 118% -> 100%` in 7 frames, hold, shrink in 4, and drift 4-16 px. Name them `emote-<name>` or list them in `emotes`.
- **Stagger.** Offset every beat by 3-9 frames from teammates' beats, and never reuse a teammate's signature beat.
- **Small sizes:** each beat's main move must still read at 44 px. Frame 0 is the reduced-motion still.

## Materials and frames

A bony accessory (a hood crest, a horn, a dome, a beak) is rigid: it rides the head and has no motion of its own, so leave its rotation, position and scale static and let the `pose` tilt and the head's own moves carry it. A crest that wags or a horn that wiggles or pulses against the head reads as a loose sticker, not a horn; a charge reads through the head lowering and thrusting, with the horns going along.

A horn on the snout or the brow sits on the face. Declare it `"rides": "face"` (the check also infers this for any front accessory whose centre lies inside the head) and put it inside the `face` group, at the bottom under the eyes, so it slides with the nostrils and the mouth. A nose horn left on the head while the face slides shows a gap against the nostrils. Put the follow-through and the beats on the soft parts instead (ears, feather tufts, a neck ruff, cheek spikes of soft hide). Declare every accessory with `"material": "rigid"` or `"material": "soft"` in the character file. The check then fails (`D10`) any rigid accessory that moves against the head beyond 3 px at the corners and centre of the accessory, or stretches more than 3%, and fails (`D11`) a soft one that swings more than 18 degrees (16 is the aim) or squashes more than 20%.

## Beat library

A beat is a short sequence of moves. Frames are at 24 fps; cost is what it spends of the 16 px margin.

| Beat | Frames | What moves | Cost |
|---|---|---|---|
| hop | 16 | crouch, rise 6-12 px with stretch, land with squash | 12 px up, 10% squash |
| nod | 10 | head dips 5-10 px and 3-5 degrees, returns | 10 px |
| tut-shake | 14 | head turns +-4 degrees three times, decaying | 4 degrees |
| tilt | 12 in, hold, 12 out | head rotates up to 5 degrees, accessories lag | 5 degrees |
| glance | 4 | pupils move up to 6 px, head follows 3 frames later | none |
| double-take | 14 | glance away, back, eyes widen 8% | 8% |
| stare | 20 | hold still, suppress blinks | none |
| lean-in or peek | 12 | head rises or drops 4 px, scale 102% | 4 px |
| flinch or recoil | 6 out, 14 back | quick 8 px and 4 degree pull-back | 8 px |
| perk | 8 | a soft accessory (ear, tuft, ruff) rotates up to 12 degrees, springs back | none |
| droop | 14 | lids to 40%, head drops 6 px | 6 px |
| yawn | 28 | mouth opens wide, eyes shut, body stretches [96,107] | 7% |
| stretch | 18 | body scale [96,107], slow return | 7% |
| huff or snort | 10 | nostrils flare, steam puff, head drops 3 px | 3 px |
| sigh | 20 | body dips 3%, exhale steam | 3% |
| sniff | 12 | nostrils flare three times | none |
| sway | loop | +-3 degrees over 60-120 frames | 3 degrees |
| fidget or tremble | 16 | +-1.5 degrees at a 6-frame period | none |
| wink | 6 | one lid closes, brow flicks | none |
| brow-flick | 6 | one brow up 6 px | none |
| tick | 3 x 8 | three 2 degree nods a fixed interval apart | 2 degrees |

Use the trait's beat menu in `temperament.md`; invent a beat only when it is built from these moves.

## Composing the loop

1. Idle runs the whole 120 frames.
2. Choose the number of beats the trait's band allows: calm 1-3, stern 1-3, eager 5-8, curious 5-8, and so on.
3. Place them on the trait's rhythm: metronomic for diligent, wide gaps for calm, irregular for free-spirited, tight and quick for mischievous. Leave frames 112-120 at rest so the loop closes.
4. Give each beat its full shape (eyes, head, accessories, face, emote) in the trait's spring and amplitude.
5. Overlap a beat's tail with the next beat's head by at most 4 frames for eager and mischievous, never for calm and stern.
6. Run the anatomy check, read the P warnings, and adjust tempo or amplitude until the measured dials sit in the trait's bands.

Worked example, "khó tính", five beats: 14 nostril flare and steam; 20-28 brows lower further and lids slant; 34-44 crisp head drop with anger mark; 46-58 a decaying tut-shake with the horns snapping back; 84 one slow blink. Everything else is a shallow breath and a steady stare.

## Reference code

Damped follower (target is any keyed track sampled per frame; returns one value per frame):

```js
function follow(target, w, z, sub = 8) { // target(f) -> number; w rad/frame, z damping ratio
  let x = target(0), v = 0; const out = [];
  for (let f = 0; f <= 120; f++) {
    out.push(x);
    for (let s = 1; s <= sub; s++) {
      v += (-w * w * (x - target(f + s / sub)) - 2 * z * w * v) / sub;
      x += v / sub;
    }
  }
  return out;
}
```

Inertia for accessories: feed the same follower with `-gain * (head angular acceleration)` and, for vertical hops, `side * gain * (-body acceleration)`, where `side` is -1 for a left part and +1 for a right part. Fade the last 8 frames to rest so frame 120 equals frame 0.

Lid cap (eye ellipse `cx, cy, rx, ry`; coverage `c` from 0 to 1; `m` tilts the chord). Every call returns 7 vertices, but Lottie interpolates the vertices, not `c`: between an open lid (a point), a partial cap and a closed lid (the whole ellipse) the in-between frames are blobs and lenses, not lids. Ease `c` and `m` yourself and key the lid every half frame while it moves; drop a key only when interpolating its neighbours stays within 0.4 px of it, and never across a key at `c` 0 or 1. A lid that holds open or closed and then moves does the move in the 2 frames next to the other key.

```js
function lid({ cx, cy, rx, ry }, c, m = 0, pad = 1.2) {
  rx += pad; ry += pad;
  const top = cy - ry, N = 6;
  if (c <= 0.002) return { c: true, v: Array(7).fill([cx, top]), i: Array(7).fill([0, 0]), o: Array(7).fill([0, 0]) };
  const yc = top + 2 * ry * c, k = yc - cy;
  const A = 1 / rx ** 2 + m ** 2 / ry ** 2, B = (2 * k * m) / ry ** 2, C = k ** 2 / ry ** 2 - 1, disc = B * B - 4 * A * C;
  let aR, aL, L, R;
  if (c >= 0.999 || disc <= 0) { aR = Math.PI / 2; aL = aR - 2 * Math.PI; L = R = [cx, cy + ry]; }
  else {
    const u1 = (-B - Math.sqrt(disc)) / (2 * A), u2 = (-B + Math.sqrt(disc)) / (2 * A);
    L = [cx + u1, yc + m * u1]; R = [cx + u2, yc + m * u2];
    const ang = p => Math.atan2((p[1] - cy) / ry, (p[0] - cx) / rx);
    aR = ang(R); aL = ang(L); if (aL > 0) aL -= 2 * Math.PI;
  }
  const d = (aL - aR) / N, kk = (4 / 3) * Math.tan(d / 4);
  const E = a => [cx + rx * Math.cos(a), cy + ry * Math.sin(a)], D = a => [-rx * Math.sin(a), ry * Math.cos(a)];
  const v = [], i = [[0, 0]], o = [];
  for (let s = 0; s < N; s++) {
    const a0 = aR + d * s, a1 = a0 + d, t0 = D(a0), t1 = D(a1);
    v.push(E(a0)); o.push([kk * t0[0], kk * t0[1]]); i.push([-kk * t1[0], -kk * t1[1]]);
  }
  v.push(E(aL)); v[0] = R; v[N] = L;
  const dip = 0.28 * Math.hypot(R[0] - L[0], R[1] - L[1]) * (1 - c);
  o.push([(R[0] - L[0]) / 3, (R[1] - L[1]) / 3 + dip]); i[0] = [(L[0] - R[0]) / 3, (L[1] - R[1]) / 3 + dip];
  return { c: true, v, i, o };
}
```
