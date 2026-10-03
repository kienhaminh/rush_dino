#!/usr/bin/env python3
"""Draws Pocket Rex, the app's mascot, as the `avatar` skill draws a teammate: one parts list
emits the rest SVG, the 5-second Lottie loop and the character file in docs/brand/mascot/, and
the Swift source that bundles the Lottie into the macOS app.

    python3 scripts/mascot-avatar.py
"""
import json
import math
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/brand/mascot"
SWIFT = ROOT / "macos/Sources/RushDinoMac/MascotLottie.swift"
FRAMES = 120

HEAD = "#747cfe"  # indigo 500
LOBE = "#4c4cc5"  # indigo 700
MUZZLE = "#929efe"  # indigo 400
JAW = "#e6eafe"  # indigo 100
IRIS = "#5e60e8"  # indigo 600
INK = "#171827"
WHITE = "#ffffff"
CAVITY = "#6e1f3a"
BROW = "#39399e"  # indigo 800
TONGUE = "#ff7f96"
BLUSH = "#ff8fae"

EYES = {"left": (92, 120, 21, 25), "right": (164, 120, 21, 25)}
PUPIL_UP = -3


# ---------- motion ----------

def smooth(u):
    return u * u * (3 - 2 * u)


def keyed(keys):
    """Piecewise track through (frame, value) keys, eased in and out between them."""
    def f(t):
        if t <= keys[0][0]:
            return keys[0][1]
        for (t0, v0), (t1, v1) in zip(keys, keys[1:]):
            if t <= t1:
                return v0 + (v1 - v0) * smooth((t - t0) / (t1 - t0))
        return keys[-1][1]
    return f


def follow(target, w=0.75, z=0.35, sub=8):
    x, v, out = target(0), 0.0, []
    for f in range(FRAMES + 1):
        out.append(x)
        for s in range(1, sub + 1):
            v += (-w * w * (x - target(f + s / sub)) - 2 * z * w * v) / sub
            x += v / sub
    rest = out[0]
    for k in range(8):
        f = FRAMES - 8 + k
        out[f] = out[f] + (rest - out[f]) * smooth(k / 8)
    out[FRAMES] = rest
    return out


def frames(fn):
    return [fn(f) for f in range(FRAMES + 1)]


LIN = {"o": {"x": 0.167, "y": 0.167}, "i": {"x": 0.833, "y": 0.833}}


def per_frame(values, rest):
    """Linear keys, one per frame where the property moves, thinned where a straight line holds."""
    vals = [[round(c, 2) for c in (v if isinstance(v, (list, tuple)) else [v])] for v in values]
    if all(v == vals[0] for v in vals):
        return static(rest)
    kept = [0]
    for f in range(1, FRAMES):
        a, n = kept[-1], f + 1
        x = (f - a) / (n - a)
        if any(abs(pa + (pn - pa) * x - pb) > 0.03 for pa, pb, pn in zip(vals[a], vals[f], vals[n])):
            kept.append(f)
    kept.append(FRAMES)
    return {"a": 1, "k": [{"t": f, "s": vals[f], **(LIN if f < FRAMES else {})} for f in kept]}


def holds(values):
    keys = [{"t": 0, "s": [values[0][1]], "h": 1}]
    for (_, a), (t, b) in zip(values, values[1:]):
        if a != b:
            keys.append({"t": t, "s": [b], "h": 1})
    keys.append({"t": FRAMES, "s": [values[-1][1]]})
    return {"a": 1, "k": keys} if len(keys) > 2 else static(values[0][1])


def static(v):
    return {"a": 0, "k": v}


# Beats, eager: ready-to-rush lean (signature), glance, hop-greet with happy eyes, brow-flick,
# wiggle, a quick double blink, a nod; frames 108-120 rest so the loop closes.
crouch = keyed([(0, 0), (3, 0), (7, -6), (10, 7), (20, 0), (34, 0), (38, -7), (42, 8), (46, -8), (50, 0),
                (94, 0), (98, -3), (104, 0), (120, 0)])
squash = follow(crouch)
lean = follow(keyed([(0, 0), (6, 0), (10, 3), (18, 3), (24, 0), (120, 0)]))
rise = follow(keyed([(0, 0), (3, 0), (7, 3), (10, -4), (16, -3), (22, 0), (36, 0), (38, 3), (42, -8),
                     (45, -8), (48, 2), (52, 0), (94, 0), (98, 7), (104, 0), (120, 0)]))
tilt = follow(keyed([(0, 0), (6, 0), (10, -4), (18, -4), (24, 0), (27, 0), (30, 2.5), (40, 2.5), (44, 0),
                     (62, 0), (64, 4), (67, -4), (70, 3), (73, -2), (76, 0), (94, 0), (98, 3), (104, 0),
                     (120, 0)]), w=0.8, z=0.4)
glance = keyed([(0, 0), (24, 0), (26, 4.5), (27, 4), (40, 4), (42, -0.5), (43, 0), (120, 0)])
drift = lambda t: 1.0 * math.sin(2 * math.pi * t / 120)
brows_up = keyed([(0, 0), (5, 0), (9, -4), (18, -4), (23, 0), (36, 0), (40, -4), (48, -4), (52, 0), (120, 0)])
flick = keyed([(0, 0), (56, 0), (58, -4), (62, -4), (65, 0), (120, 0)])
grin = follow(keyed([(0, 0), (8, 0), (11, 6), (18, 6), (22, 0), (38, 0), (42, 12), (48, 12), (52, 0),
                     (94, 0), (98, -6), (104, 0), (120, 0)]))
# Lid coverage: happy eyes held shut over the hop, then a quick double blink.
COVER = [(0, 0), (37, 0), (39, 1), (48, 1), (50, 0), (80, 0), (82, 1), (83, 1), (85, 0), (88, 0), (90, 1),
         (91, 1), (93, 0), (120, 0)]
HAPPY = (39, 49)


def cover(t):
    for (t0, c0), (t1, c1) in zip(COVER, COVER[1:]):
        if t0 <= t <= t1:
            return c0 + (c1 - c0) * smooth((t - t0) / (t1 - t0)) if t1 > t0 else c1
    return 0.0


# ---------- shapes ----------

def rgba(hexcolour):
    h = hexcolour.lstrip("#")
    return [round(int(h[k:k + 2], 16) / 255, 4) for k in (0, 2, 4)] + [1]


def parse_path(d):
    tokens = re.findall(r"[MCLZ]|-?\d+(?:\.\d+)?", d)
    v, i, o, closed, k = [], [], [], False, 0
    nums = lambda n: [float(x) for x in tokens[k + 1:k + 1 + n]]
    while k < len(tokens):
        cmd = tokens[k]
        if cmd == "M":
            x, y = nums(2); v.append([x, y]); i.append([0, 0]); o.append([0, 0]); k += 3
        elif cmd == "L":
            x, y = nums(2); v.append([x, y]); i.append([0, 0]); o.append([0, 0]); k += 3
        elif cmd == "C":
            x1, y1, x2, y2, x, y = nums(6)
            p = v[-1]
            o[-1] = [x1 - p[0], y1 - p[1]]
            v.append([x, y]); i.append([x2 - x, y2 - y]); o.append([0, 0]); k += 7
        elif cmd == "Z":
            closed = True; k += 1
    if closed and v[-1] == v[0] and len(v) > 1:
        i[0] = i[-1]; v.pop(); i.pop(); o.pop()
    r = lambda pts: [[round(a, 2), round(b, 2)] for a, b in pts]
    return {"c": closed, "v": r(v), "i": r(i), "o": r(o)}


def tr(name, anchor=(0, 0), pos=None, scale=None, rot=None, opacity=None):
    return {"ty": "tr", "nm": f"{name}-transform", "a": static(list(anchor)),
            "p": pos or static(list(anchor)), "s": scale or static([100, 100]),
            "r": rot or static(0), "o": opacity or static(100), "sk": static(0), "sa": static(0)}


class Part:
    """A drawable leaf or group, emitted bottom-to-top in SVG and top-to-bottom in Lottie."""

    def __init__(self, name, kind, **kw):
        self.name, self.kind, self.kw = name, kind, kw
        self.kids = kw.get("kids", [])
        self.svg = kw.get("svg", True)
        self.part = kw.get("part")

    def lottie(self):
        kw = self.kw
        if self.kind == "group":
            items = [k.lottie() for k in reversed(self.kids)]
            items.append(tr(self.name, kw.get("anchor", (0, 0)), kw.get("pos"), kw.get("scale"), kw.get("rot"),
                            kw.get("opacity")))
            return {"ty": "gr", "nm": self.name, "it": items}
        if self.kind == "ellipse":
            cx, cy, rx, ry = kw["el"]
            geom = {"ty": "el", "nm": f"{self.name}-ellipse", "p": static([cx, cy]), "s": static([2 * rx, 2 * ry]),
                    "d": 1}
        else:
            geom = {"ty": "sh", "nm": f"{self.name}-path-0", "ks": kw.get("shape") or static(parse_path(kw["d"]))}
        if "stroke" in kw:
            paint = {"ty": "st", "nm": f"{self.name}-stroke", "c": static(rgba(kw["stroke"])), "o": static(100),
                     "w": static(kw.get("width", 5)), "lc": 2, "lj": 2, "ml": 4, "bm": 0}
        else:
            paint = {"ty": "fl", "nm": f"{self.name}-fill", "c": static(rgba(kw["fill"])),
                     "o": static(kw.get("alpha", 100)), "r": 1, "bm": 0}
        return {"ty": "gr", "nm": self.name, "it": [geom, paint, tr(self.name, opacity=kw.get("opacity"))]}

    def to_svg(self):
        if not self.svg:
            return ""
        kw, data = self.kw, f' data-part="{self.part}"' if self.part else ""
        if self.kind == "group":
            return f'<g id="{self.name}"{data}>' + "".join(k.to_svg() for k in self.kids) + "</g>"
        paint = (f'fill="none" stroke="{kw["stroke"]}" stroke-width="{kw.get("width", 5)}" stroke-linecap="round" '
                 f'stroke-linejoin="round"' if "stroke" in kw else f'fill="{kw["fill"]}"')
        if kw.get("alpha", 100) != 100:
            paint += f' fill-opacity="{kw["alpha"] / 100:g}"'
        if self.kind == "ellipse":
            cx, cy, rx, ry = kw["el"]
            return f'<ellipse id="{self.name}" cx="{cx:g}" cy="{cy:g}" rx="{rx:g}" ry="{ry:g}" {paint}/>'
        return f'<path id="{self.name}" d="{kw["d"]}" {paint}/>'


def group(name, kids, **kw):
    return Part(name, "group", kids=kids, **kw)


def path(name, d, **kw):
    return Part(name, "path", d=d, **kw)


def ellipse(name, el, **kw):
    return Part(name, "ellipse", el=el, **kw)


# ---------- eyes ----------

def lid_shape(cx, cy, rx, ry, c, pad=1.2):
    rx += pad; ry += pad
    top, n = cy - ry, 6
    if c <= 0.002:
        return {"c": True, "v": [[cx, top]] * 7, "i": [[0, 0]] * 7, "o": [[0, 0]] * 7}
    yc = top + 2 * ry * c
    if c >= 0.999:
        ar, al = math.pi / 2, math.pi / 2 - 2 * math.pi
        left = right = [cx, cy + ry]
    else:
        u = rx * math.sqrt(max(0.0, 1 - ((yc - cy) / ry) ** 2))
        left, right = [cx - u, yc], [cx + u, yc]
        ang = lambda p: math.atan2((p[1] - cy) / ry, (p[0] - cx) / rx)
        ar, al = ang(right), ang(left)
        if al > 0:
            al -= 2 * math.pi
    d = (al - ar) / n
    kk = 4 / 3 * math.tan(d / 4)
    e = lambda a: [cx + rx * math.cos(a), cy + ry * math.sin(a)]
    dv = lambda a: [-rx * math.sin(a), ry * math.cos(a)]
    v, i, o = [], [[0, 0]], []
    for s in range(n):
        a0 = ar + d * s; a1 = a0 + d; t0 = dv(a0); t1 = dv(a1)
        v.append(e(a0)); o.append([kk * t0[0], kk * t0[1]]); i.append([-kk * t1[0], -kk * t1[1]])
    v.append(e(al)); v[0] = right; v[n] = left
    dip = 0.28 * math.hypot(right[0] - left[0], right[1] - left[1]) * (1 - c)
    o.append([(right[0] - left[0]) / 3, (right[1] - left[1]) / 3 + dip])
    i[0] = [(left[0] - right[0]) / 3, (left[1] - right[1]) / 3 + dip]
    r = lambda pts: [[round(a, 1), round(b, 1)] for a, b in pts]
    return {"c": True, "v": r(v), "i": r(i), "o": r(o)}


def lid_track(ell):
    samples = []
    for h in range(2 * FRAMES + 1):
        t = h / 2
        c = cover(t)
        samples.append((t, 0.0 if c < 0.01 else 1.0 if c > 0.995 else round(c, 3)))
    kept = [samples[0]]
    for j in range(1, len(samples) - 1):
        a, b, n = kept[-1], samples[j], samples[j + 1]
        x = (b[0] - a[0]) / (n[0] - a[0])
        edge = not (a[1] == b[1] == n[1] or all(0 < q[1] < 1 for q in (a, b, n)))
        sa, sb, sn = (lid_shape(*ell, q[1]) for q in (a, b, n))
        off = max(abs(pa + (pn - pa) * x - pb) for key in ("v", "i", "o")
                  for pts in zip(sa[key], sb[key], sn[key]) for pa, pb, pn in zip(*pts))
        if edge or off > 0.4:
            kept.append(b)
    kept.append(samples[-1])
    keys = [{"t": t, "s": [lid_shape(*ell, c)], **(LIN if t < FRAMES else {})} for t, c in kept]
    happy = lambda t: HAPPY[0] <= t < HAPPY[1]
    lash = holds([(t, 100 if c >= 0.95 and not happy(t) else 0) for t, c in samples])
    arc = holds([(t, 100 if c >= 0.95 and happy(t) else 0) for t, c in samples])
    return {"a": 1, "k": keys}, lash, arc


def eye(side):
    cx, cy, rx, ry = EYES[side]
    px, py = cx, cy + PUPIL_UP
    pos = per_frame(frames(lambda t: [px + glance(t) + drift(t), py]), [px, py])
    pupil = group(f"pupil-{side}", [
        ellipse(f"pupil-iris-{side}", (px, py, 14, 16.5), fill=IRIS),
        ellipse(f"pupil-dark-{side}", (px, py, 10, 12), fill=INK),
        ellipse(f"pupil-glint-{side}", (px - 4, py - 6, 4, 4), fill=WHITE),
        ellipse(f"pupil-spark-{side}", (px + 3.5, py + 5, 1.8, 1.8), fill=WHITE),
    ], anchor=(px, py), pos=pos, part="pupil")
    return group(f"eye-{side}", [ellipse(f"eye-white-{side}", (cx, cy, rx, ry), fill=WHITE), pupil],
                 anchor=(cx, cy), part="eye")


def lid_parts(side):
    cx, cy, rx, ry = EYES[side]
    shape, lash, arc = lid_track(EYES[side])
    lid = path(f"lid-{side}", "", fill=HEAD, shape=shape, svg=False)
    lash_d = f"M {cx - 17} {cy + 6} C {cx - 6} {cy + 12} {cx + 6} {cy + 12} {cx + 17} {cy + 6}"
    arc_d = f"M {cx - 17} {cy + 8} C {cx - 6} {cy - 8} {cx + 6} {cy - 8} {cx + 17} {cy + 8}"
    return [lid, path(f"lash-{side}", lash_d, stroke=INK, width=4, opacity=lash, svg=False),
            path(f"arc-{side}", arc_d, stroke=INK, width=7, opacity=arc, svg=False)]


def brow(side, d, extra):
    pos = per_frame(frames(lambda t: [0, brows_up(t) + extra(t)]), [0, 0])
    return group(f"brow-{side}", [path(f"brow-{side}-shape", d, stroke=BROW, width=6)], pos=pos, part="brow")


# ---------- the drawing ----------

def build():
    lobes = group("lobes", [
        path("lobe-d", circle(218, 134, 14), fill=LOBE),
        path("lobe-c", circle(206, 100, 17), fill=LOBE),
        path("lobe-b", circle(182, 70, 21), fill=LOBE),
        path("lobe-a", circle(138, 60, 24), fill=LOBE),
    ])
    head = path("head", "M 128 58 C 170 58 200 80 210 112 C 220 140 226 168 220 192 C 212 220 176 232 128 232 "
                        "C 80 232 44 220 36 192 C 30 168 36 140 46 112 C 56 80 86 58 128 58 Z", fill=HEAD)
    marks = [
        path("mark-jaw", "M 54 197 C 82 185 174 185 202 197 C 198 214 170 226 128 227 C 86 226 58 214 54 197 Z",
             fill=JAW),
        path("mark-muzzle", circle(128, 176, 58, 22), fill=MUZZLE),
    ]
    mouth_scale = per_frame(frames(lambda f: [100 + 0.5 * grin[f], 100 + grin[f]]), [100, 100])
    face = group("face", [
        brow("left", "M 78 86 C 84 80 94 79 103 82", lambda t: 0),
        brow("right", "M 150 82 C 158 73 170 71 180 76", flick),
        eye("left"),
        eye("right"),
        group("nostrils", [
            ellipse("nostril-left", (114, 168, 3.8, 4.8), fill=INK),
            ellipse("nostril-right", (142, 168, 3.8, 4.8), fill=INK),
        ]),
        group("mouth", [
            path("mouth-cavity", "M 100 192 C 112 202 144 202 156 192 C 155 208 142 219 128 219 "
                                 "C 114 219 101 208 100 192 Z", fill=CAVITY),
            ellipse("mouth-tongue", (128, 212, 13, 6), fill=TONGUE),
            path("mouth-tooth", "M 137 198.5 L 146 197 C 146.5 202.5 144.5 205.5 142 205.5 C 139 205.5 137 202.5 137 198.5 Z",
                 fill=WHITE),
        ], anchor=(128, 194), pos=static([128, 194]), scale=mouth_scale),
        path("smile", "M 99 191 C 112 202 144 202 157 191", stroke=INK, width=4.5),
        blush("left", 60), blush("right", 196),
        *lid_parts("left"), *lid_parts("right"),
    ], part="face")
    pose = group("pose", [lobes, head, *marks, face], anchor=(128, 200),
                 pos=static([128, 200]), rot=per_frame(tilt, 0), part="pose")
    body_scale = per_frame([[(100 + lean[f]) * 10000 / (100 + squash[f]) / 100,
                             (100 + lean[f]) * (100 + squash[f]) / 100] for f in range(FRAMES + 1)], [100, 100])
    body = group("body", [pose], anchor=(128, 228),
                 pos=per_frame([[128, 228 + rise[f]] for f in range(FRAMES + 1)], [128, 228]), scale=body_scale)
    breath = lambda t: (1 - math.cos(2 * math.pi * t / 40)) / 2
    idle = group("idle", [body], anchor=(128, 228),
                 scale=per_frame(frames(lambda t: [100 + 1.6 * breath(t), 100 - 1.12 * breath(t)]), [100, 100]),
                 rot=per_frame(frames(lambda t: 1.5 * math.sin(2 * math.pi * t / 120)), 0))
    return group("canvas-fit", [idle])


def circle(cx, cy, rx, ry=None):
    ry = ry or rx
    k = 0.5523
    return (f"M {cx} {cy - ry} C {cx + k * rx:.2f} {cy - ry} {cx + rx} {cy - k * ry:.2f} {cx + rx} {cy} "
            f"C {cx + rx} {cy + k * ry:.2f} {cx + k * rx:.2f} {cy + ry} {cx} {cy + ry} "
            f"C {cx - k * rx:.2f} {cy + ry} {cx - rx} {cy + k * ry:.2f} {cx - rx} {cy} "
            f"C {cx - rx} {cy - k * ry:.2f} {cx - k * rx:.2f} {cy - ry} {cx} {cy - ry} Z")


def blush(side, cx):
    return group(f"blush-{side}", [
        ellipse(f"blush-{side}-halo", (cx, 172, 13, 8), fill=BLUSH, alpha=40),
        ellipse(f"blush-{side}-core", (cx, 172, 8, 5), fill=BLUSH, alpha=80),
    ])


CHARACTER = {
    "name": "Pocket Rex",
    "species": "Pocket Rex the tyrannosaur",
    "role": "main",
    "temperament": {
        "trait": "eager",
        "signature": "ready-to-rush",
        "sheet": {
            "rest": "eager: one brow cocked up, a wide open grin with a tooth showing, lids open, head up",
            "idle": "eager: a quick small breath every 40 frames and a light sway",
            "gaze": "eager: eyes on the viewer, one quick glance aside and straight back",
            "blink": "eager: a quick double blink",
            "beat": "eager: the ready-to-rush lean, a hop with happy eyes, a brow flick, a wiggle and a nod, close together",
            "emote": "eager: none; the grin carries it",
            "followThrough": "eager: the body springs past each pose and settles; the bony crown lobes ride the head",
        },
    },
    "body": {
        "head": "head", "headShape": "round", "hue": 236, "hueTolerance": 20,
        "accessories": [
            {"id": "lobe-a", "zone": "top", "layer": "behind", "material": "rigid", "rides": "head"},
            {"id": "lobe-b", "zone": "top", "layer": "behind", "material": "rigid", "rides": "head"},
            {"id": "lobe-c", "zone": "side", "layer": "behind", "material": "rigid", "rides": "head"},
            {"id": "lobe-d", "zone": "side", "layer": "behind", "material": "rigid", "rides": "head"},
        ],
        "pairs": [],
        "omit": [],
        "aspect": [0.9, 1.4],
    },
    "emotes": [],
}


def main():
    root = build()
    OUT.mkdir(parents=True, exist_ok=True)
    svg = ('<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256" role="img" '
           'aria-labelledby="pocket-rex-title"><title id="pocket-rex-title">Pocket Rex</title>'
           + root.to_svg() + "</svg>\n")
    lottie = {"v": "5.13.0", "fr": 24, "ip": 0, "op": FRAMES, "w": 256, "h": 256, "nm": "Pocket Rex · Ready to rush",
              "ddd": 0, "assets": [],
              "markers": [{"tm": 0, "cm": "rest", "dr": 6}, {"tm": 10, "cm": "lean", "dr": 8},
                          {"tm": 42, "cm": "hop", "dr": 6}, {"tm": 80, "cm": "blink", "dr": 13}],
              "layers": [{"ddd": 0, "ind": 1, "ty": 4, "nm": "Pocket Rex", "sr": 1,
                          "ks": {"o": static(100), "r": static(0), "p": static([0, 0, 0]), "a": static([0, 0, 0]),
                                 "s": static([100, 100, 100])},
                          "ao": 0, "shapes": [root.lottie()], "ip": 0, "op": FRAMES, "st": 0, "bm": 0}]}
    text = json.dumps(lottie, ensure_ascii=False, separators=(",", ":")) + "\n"
    (OUT / "pocket-rex.svg").write_text(svg)
    (OUT / "pocket-rex.lottie.json").write_text(text)
    (OUT / "pocket-rex.character.json").write_text(json.dumps(CHARACTER, ensure_ascii=False, indent=2) + "\n")
    SWIFT.write_text(
        "// Generated by scripts/mascot-avatar.py from docs/brand/mascot/pocket-rex.lottie.json.\n\n"
        "enum MascotLottie {\n"
        f'    static let json = #"{text.strip()}"#\n'
        "}\n")
    print(f"pocket-rex.lottie.json {len(text) // 1024} KB")


if __name__ == "__main__":
    main()
