#!/usr/bin/env node
// Anatomy and temperament check for RushDino dinosaur avatars.
// Evaluates a Lottie file frame by frame (no renderer needed) and reports impossible
// anatomy (wrong or missing features, parts that leave the body while moving, squashed
// eyes, teleporting parts, a loop that does not close) and motion that does not fit the
// declared temperament.
//
//   node anatomy_check.mjs <avatar.lottie.json> --spec <name>.character.json
//                          [--assigned "<the agent's temperament>"] [--team <avatars folder>] [--svg <avatar.svg>] [--json]
//   node anatomy_check.mjs <avatar.lottie.json> --species rex|triceratops|stego|sauropod|parasaur|ankylo
//                          [--trait NAME]        (reference designs; no character file)
//   add --metrics to print the measured motion dials instead of checking; --traits prints the checked bands;
//   --resolve NAME prints the trait a name (English or Vietnamese) stands for.
//
// Exit code: 0 no errors, 1 errors found, 2 usage or unreadable input.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { basename, join } from 'node:path';

const FRAMES = 120;
const STEP = 0.5;
const argv = process.argv.slice(2);
const flag = name => argv.includes(name);
const option = name => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : undefined);
const valued = new Set(['--species', '--spec', '--svg', '--trait', '--team', '--head', '--assigned', '--resolve'].map(option).filter(Boolean));
const file = argv.find(a => !a.startsWith('--') && !valued.has(a));
const fail = message => { console.error(`anatomy_check: ${message}`); process.exit(2); };
const USAGE = 'usage: anatomy_check.mjs <avatar.lottie.json> (--spec <name>.character.json | --species NAME) [--trait NAME] [--assigned TEMPERAMENT] [--team DIR] [--svg FILE] [--json] [--metrics]';
if (!file && !flag('--traits') && !option('--resolve')) fail(USAGE);
if (!flag('--traits') && !option('--resolve') && !option('--spec') && !option('--species') && !flag('--metrics')) fail(`say what the avatar is meant to be. ${USAGE}`);

// ---------- species knowledge ----------
// hue in degrees; accessories are the signature parts; zone is where their centre sits on the head.
const SPECIES = {
  rex: { hue: 239, head: 'head', aspect: [1.0, 1.5], accessories: [
    { re: /^crest-(left|center|right)$/, count: 3, zone: 'top', layer: 'behind', shade: 'darker', material: 'soft' }], pairs: [['crest-left', 'crest-right']] },
  triceratops: { hue: 5, head: 'frill-head', aspect: [0.95, 1.4], accessories: [
    { re: /^horn-(left|right)$/, count: 2, zone: 'side', layer: 'front', material: 'rigid', rides: 'face' },
    { re: /^horn-center$/, count: 1, zone: 'front', layer: 'front', material: 'rigid', rides: 'face' }], pairs: [['horn-left', 'horn-right']] },
  stego: { hue: 173, head: 'head', aspect: [1.0, 1.5], accessories: [
    { re: /^plate-(left|center|right)$/, count: 3, zone: 'top', layer: 'behind', shade: 'darker', material: 'rigid' }], pairs: [['plate-left', 'plate-right']] },
  sauropod: { hue: 43, head: 'head', aspect: [0.6, 1.0], accessories: [], eyesMin: { ry: 32 } },
  parasaur: { hue: 262, head: 'head', aspect: [0.85, 1.3], accessories: [
    { re: /^crest$/, count: 1, zone: 'top', layer: 'behind', shade: 'darker', material: 'rigid' },
    { re: /^side-plate-(upper|middle)$/, count: 2, zone: 'side', layer: 'behind', shade: 'darker', material: 'soft' }] },
  ankylo: { hue: 210, head: 'head', aspect: [1.1, 1.8], accessories: [
    { re: /^cheek-spike-(left|right)$/, count: 2, zone: 'side', layer: 'behind', shade: 'darker', material: 'rigid' }], pairs: [['cheek-spike-left', 'cheek-spike-right']] },
};
// Accessory vocabulary: with a reference design, a part named like another species' signature is a wrong-species tell.
const VOCAB = /^(crest|horn|plate|side-plate|cheek-spike|spike|frill|fin|sail|hood|ear)(-|$)/;
const FX = /^(fx-|emote-|mark-|lid|lash|mouth|blush|arc|steam|dust|bubble|star|heart|z-|question|bang|vein)/;
const EMOTE = /^(emote-|star|heart|z-|question|bang|dust)/;
const INSIDE_FX = /^(fx-|mark-|lid|lash|mouth|blush|arc|vein)/;

// ---------- temperaments ----------
// Bands are warn-level. The six reference avatars anchor eager (Rex, Ankylosaurus), curious (Stego),
// diligent (Parasaur), calm and dreamy (Sauropod); the other bands are reasoned, not measured.
const norm = t => String(t ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/đ/g, 'd').toLowerCase().replace(/[^a-z0-9]/g, '');
const TRAITS = {
  eager: { aliases: ['hanghai', 'nhiettinh', 'cheerful', 'vuive'], bands: { meanSpeed: [0.55, 1.7], travelMax: [14, 45], beats: [5, 14], stillFraction: [0, 0.6], mouthCurve: [0.1, 1] } },
  grumpy: { aliases: ['khotinh', 'caukinh', 'gatgong'], bands: { meanSpeed: [0.2, 0.9], travelMax: [0, 24], beats: [1, 8], saccades: [0, 5], blinks: [0, 2], browSlope: [8, 60], mouthCurve: [-1, 0.1] } },
  diligent: { aliases: ['chamchi', 'siengnang', 'tantuy'], bands: { meanSpeed: [0.3, 0.95], beats: [4, 10], stillFraction: [0.3, 0.75], beatSpacingCv: [0, 0.55], saccades: [1, 9] } },
  freespirited: { aliases: ['phongkhoang', 'tudo', 'thoaimai'], bands: { travelMax: [16, 50], headRotMax: [4, 14], stillFraction: [0, 0.55], beatSpacingCv: [0.45, 3] } },
  shy: { aliases: ['nhutnhat', 'ethen', 'ruere'], bands: { travelMax: [0, 15], headRotMax: [1, 6.5], meanSpeed: [0.1, 0.55], saccades: [4, 16], blinks: [2, 8] } },
  calm: { aliases: ['diemtinh', 'binhtinh', 'thothai'], bands: { meanSpeed: [0.1, 0.55], travelMax: [0, 15], headRotMax: [0.5, 6], stillFraction: [0.5, 1], beats: [1, 6], saccades: [0, 4], blinks: [0, 3] } },
  dreamy: { aliases: ['momang', 'thotha'], bands: { meanSpeed: [0.1, 0.5], stillFraction: [0.5, 1], saccades: [0, 3], halfLidFraction: [0.15, 1] } },
  mischievous: { aliases: ['tinhnghich', 'nghichngom', 'lemlinh'], bands: { meanSpeed: [0.45, 1.5], beats: [6, 14], saccades: [5, 16], stillFraction: [0, 0.55], mouthCurve: [0.1, 1] } },
  curious: { aliases: ['tomo', 'hieuky'], bands: { meanSpeed: [0.25, 0.95], beats: [5, 12], saccades: [6, 16], gazeRange: [6, 24] } },
  stern: { aliases: ['nghiemtuc', 'nghiemkhac', 'cuongnghi'], bands: { meanSpeed: [0.15, 0.7], travelMax: [0, 18], beats: [1, 6], saccades: [0, 4], blinks: [0, 2], mouthCurve: [-1, 0.1] } },
};
if (flag('--traits')) { console.log(JSON.stringify(Object.fromEntries(Object.entries(TRAITS).map(([k, v]) => [k, v.bands])), null, 1)); process.exit(0); }
const traitKey = name => { const n = norm(name); return Object.keys(TRAITS).find(k => k === n || TRAITS[k].aliases.includes(n)); };
if (option('--resolve')) { console.log(traitKey(option('--resolve')) ?? 'null'); process.exit(0); }
const HINTS = {
  meanSpeed: ['lengthen the beats and add holds', 'shorten the beats and remove holds'],
  travelMax: ['shrink hops and leans', 'give the hops and leans more travel'],
  headRotMax: ['reduce tilt and nod angles', 'increase tilt and nod angles'],
  stillFraction: ['add still frames between beats', 'fill the rest with idle motion'],
  beats: ['drop beats', 'add beats'],
  beatSpacingCv: ['space the beats evenly', 'vary the gaps between beats'],
  saccades: ['hold the gaze steadier', 'add glances'],
  gazeRange: ['keep the pupils closer to centre', 'let the pupils travel further'],
  blinks: ['blink less often', 'blink more often'],
  browSlope: ['lower the inner ends of the brows less', 'lower the inner ends of the brows at rest'],
  mouthCurve: ['flatten or frown the mouth at rest', 'curve the mouth into a smile at rest'],
  halfLidFraction: ['keep the eyes open', 'hold the lids half closed for longer'],
};

// ---------- Lottie evaluation ----------
const bezierCache = new WeakMap();
function bezier(x1, y1, x2, y2) {
  return u => {
    let lo = 0, hi = 1;
    for (let n = 0; n < 30; n++) {
      const s = (lo + hi) / 2;
      const x = 3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s ** 3;
      if (x < u) lo = s; else hi = s;
    }
    const s = (lo + hi) / 2;
    return 3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s ** 3;
  };
}
const at = (v, d) => (Array.isArray(v) ? v[Math.min(d, v.length - 1)] : v);
function easing(key, d) {
  let list = bezierCache.get(key);
  if (!list) { list = []; bezierCache.set(key, list); }
  if (!list[d]) {
    const o = key.o || { x: 0.167, y: 0.167 }, i = key.i || { x: 0.833, y: 0.833 };
    list[d] = bezier(at(o.x, d), at(o.y, d), at(i.x, d), at(i.y, d));
  }
  return list[d];
}
function segment(keys, t) {
  if (t <= keys[0].t) return [keys[0], keys[0], 0];
  for (let n = 0; n < keys.length - 1; n++) {
    if (t < keys[n + 1].t) return [keys[n], keys[n + 1], (t - keys[n].t) / (keys[n + 1].t - keys[n].t)];
  }
  return [keys.at(-1), keys.at(-1), 0];
}
const endOf = (k0, k1) => (k1 !== k0 && k1.s ? k1.s : k0.e ?? k0.s);
function prop(p, t) {
  if (!p) return [0];
  if (!p.a) return Array.isArray(p.k) ? p.k : [p.k];
  const [k0, k1, u] = segment(p.k, t);
  const a = k0.s ?? p.k.at(-2)?.e, b = endOf(k0, k1) ?? a;
  if (k0.h || k0 === k1) return a;
  return a.map((v, d) => v + (b[d] - v) * easing(k0, d)(u));
}
function shapeAt(ks, t) {
  if (!ks.a) return ks.k;
  const [k0, k1, u] = segment(ks.k, t);
  const a = k0.s[0], b = (endOf(k0, k1) ?? k0.s)[0];
  if (k0.h || k0 === k1) return a;
  const e = easing(k0, 0)(u);
  const mix = (p, q) => p.map((v, n) => [v[0] + (q[n][0] - v[0]) * e, v[1] + (q[n][1] - v[1]) * e]);
  return { c: a.c, v: mix(a.v, b.v), i: mix(a.i, b.i), o: mix(a.o, b.o) };
}

const mul = (m, n) => [
  m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
  m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
const apply = (m, p) => [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]];
const invert = m => {
  const det = m[0] * m[3] - m[1] * m[2];
  if (Math.abs(det) < 1e-9) return null;
  return [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det];
};
function local(tr, t) {
  if (!tr) return [1, 0, 0, 1, 0, 0];
  const a = prop(tr.a, t), p = prop(tr.p, t), s = prop(tr.s, t), r = (prop(tr.r, t)[0] * Math.PI) / 180;
  const T = [1, 0, 0, 1, p[0], p[1]], R = [Math.cos(r), Math.sin(r), -Math.sin(r), Math.cos(r), 0, 0];
  const S = [s[0] / 100, 0, 0, (s[1] ?? s[0]) / 100, 0, 0], A = [1, 0, 0, 1, -a[0], -a[1]];
  return mul(mul(mul(T, R), S), A);
}

function flatten(shape, n = 10) {
  const { v, i, o, c } = shape, count = v.length, pts = [];
  const segs = c ? count : count - 1;
  for (let k = 0; k < segs; k++) {
    const k2 = (k + 1) % count, p0 = v[k], p3 = v[k2];
    const p1 = [p0[0] + o[k][0], p0[1] + o[k][1]], p2 = [p3[0] + i[k2][0], p3[1] + i[k2][1]];
    for (let s = 0; s < n; s++) {
      const t = s / n, u = 1 - t;
      pts.push([
        u * u * u * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t * t * t * p3[0],
        u * u * u * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t * t * t * p3[1]]);
    }
  }
  if (!c) pts.push(v[count - 1]);
  return pts;
}
function ellipsePoints(el, t, n = 28) {
  const p = prop(el.p, t), s = prop(el.s, t);
  return Array.from({ length: n }, (_, k) => [p[0] + (s[0] / 2) * Math.cos((2 * Math.PI * k) / n), p[1] + (s[1] / 2) * Math.sin((2 * Math.PI * k) / n)]);
}

const ALLOWED = new Set(['gr', 'sh', 'el', 'fl', 'st', 'tr']);
const problems = [];
function build(items, nm, depth = 0) {
  const node = { nm, geoms: [], kids: [], tr: null, fills: [], strokes: [] };
  for (const it of items) {
    if (!ALLOWED.has(it.ty)) problems.push(`item type "${it.ty}" (${it.nm ?? nm}) is not allowed`);
    if (it.ty === 'gr') node.kids.push(build(it.it, it.nm, depth + 1));
    else if (it.ty === 'tr') node.tr = it;
    else if (it.ty === 'el' || it.ty === 'sh') node.geoms.push(it);
    else if (it.ty === 'fl') node.fills.push(it);
    else if (it.ty === 'st') node.strokes.push(it);
  }
  return node;
}

// ---------- geometry ----------
const area = poly => Math.abs(poly.reduce((s, p, k) => { const q = poly[(k + 1) % poly.length]; return s + p[0] * q[1] - q[0] * p[1]; }, 0)) / 2;
const bbox = polys => {
  const pts = polys.flat();
  if (!pts.length) return null;
  const xs = pts.map(p => p[0]), ys = pts.map(p => p[1]);
  return { x0: Math.min(...xs), y0: Math.min(...ys), x1: Math.max(...xs), y1: Math.max(...ys) };
};
const centre = polys => { const b = bbox(polys); return b ? [(b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2] : null; };
function inPoly(p, poly) {
  let inside = false;
  for (let a = 0, b = poly.length - 1; a < poly.length; b = a++) {
    const [xi, yi] = poly[a], [xj, yj] = poly[b];
    if (yi > p[1] !== yj > p[1] && p[0] < ((xj - xi) * (p[1] - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}
function edgeDistance(p, poly) {
  let best = Infinity;
  for (let a = 0; a < poly.length; a++) {
    const q = poly[a], r = poly[(a + 1) % poly.length];
    const dx = r[0] - q[0], dy = r[1] - q[1], len = dx * dx + dy * dy;
    const u = len ? Math.max(0, Math.min(1, ((p[0] - q[0]) * dx + (p[1] - q[1]) * dy) / len)) : 0;
    best = Math.min(best, Math.hypot(p[0] - q[0] - u * dx, p[1] - q[1] - u * dy));
  }
  return best;
}
const distanceTo = (p, polys) => polys.some(poly => inPoly(p, poly)) ? 0 : Math.min(...polys.map(poly => edgeDistance(p, poly)));
const contained = (inner, outer, tol) => {
  const pts = inner.flat();
  return pts.length ? pts.filter(p => distanceTo(p, outer) <= tol).length / pts.length : 1;
};
const gap = (a, b) => Math.min(...a.flat().map(p => distanceTo(p, b)), ...b.flat().map(p => distanceTo(p, a)));
const filled = polys => polys.filter(p => p.length > 2 && area(p) > 0.5);

// ---------- frame evaluation ----------
let lottie;
try { lottie = JSON.parse(readFileSync(file, 'utf8')); } catch (e) { fail(`cannot read ${file}: ${e.message}`); }
const layer = lottie.layers?.[0];
if (!layer?.shapes) fail('the file has no shape layer');
const root = build(layer.shapes, 'layer');
const names = new Map();
(function index(n) { if (n.nm) names.set(n.nm, n); n.kids.forEach(index); })(root);

function evaluate(t) {
  const states = new Map();
  (function visit(node, parentM, parentOp) {
    const tr = node.tr;
    const M = mul(parentM, local(tr, t));
    const op = parentOp * (tr ? prop(tr.o, t)[0] : 100) / 100;
    const own = node.geoms.map(g => (g.ty === 'el' ? ellipsePoints(g, t) : flatten(shapeAt(g.ks, t))).map(p => apply(M, p)));
    const st = { nm: node.nm, M, op, own, polys: own.slice(), hasFill: node.fills.length > 0, node };
    for (const kid of node.kids) { const k = visit(kid, M, op); if (k.op > 0.05) st.polys.push(...k.polys); }
    if (node.nm) states.set(node.nm, st);
    return st;
  })(root, local(layer.ks, t), 1);
  return states;
}
let speciesName;
const issues = [];
const report = (id, severity, part, message, fix, at = []) => issues.push({ id, severity, part, message, fix, frames: ranges(at) });
// A crash must not discard the findings already collected: print them, add one error that says the check stopped, exit 1.
process.on('uncaughtException', error => {
  report('X0', 'error', 'check', `the check stopped before it finished: ${error.message}`, 'fix the errors above and run it again; if there are none, the file is malformed in a way the check cannot read');
  try { printResult(); } catch { console.error(`anatomy_check: ${error.message}`); }
  process.exit(1);
});
const times = [];
for (let t = 0; t <= FRAMES + 1e-9; t += STEP) times.push(t);
const frames = times.map(evaluate);
const rest = frames[0];

// ---------- reporting ----------
function ranges(list) {
  const out = [];
  for (const f of list) {
    const last = out.at(-1);
    if (last && f - last[1] <= STEP + 1e-9) last[1] = f; else out.push([f, f]);
  }
  return out.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join(', ');
}
const framesWhere = pred => times.filter((_, k) => pred(frames[k], k));

// ---------- format checks ----------
if (lottie.w !== 256 || lottie.h !== 256 || lottie.fr !== 24 || lottie.ip !== 0 || lottie.op !== FRAMES) report('F1', 'error', 'header', `header is ${lottie.w}x${lottie.h} at ${lottie.fr} fps, frames ${lottie.ip}-${lottie.op}`, 'use w 256, h 256, fr 24, ip 0, op 120');
if ((lottie.assets || []).length || lottie.layers.length !== 1) report('F1', 'error', 'layers', 'the file must have no assets and exactly one shape layer', 'flatten everything into one shape layer');
if (JSON.stringify(lottie).includes('"x":"') || layer.ef || layer.masksProperties || layer.tt) report('F2', 'error', 'features', 'expressions, effects, masks or mattes are present', 'remove them; only shape groups with transforms are allowed');
for (const p of problems) report('F2', 'error', 'items', p, 'use only gr, sh, el, fl, st and tr items');
const size = statSync(file).size;
if (size > 120 * 1024) report('F5', 'warn', 'size', `${(size / 1024).toFixed(0)} KB is over 120 KB`, 'key only the frames where a property moves and round to 2 decimals');
(function walkProps(node) {
  for (const f of [...node.fills, ...node.strokes]) if (f.c?.a) report('F3', 'error', node.nm, 'a colour is animated', 'keep colours constant; animate opacity or scale instead');
  const props = node.tr ? Object.entries(node.tr).filter(([k, v]) => v?.a === 1 && k !== 'ty') : [];
  for (const g of node.geoms) for (const [k, v] of Object.entries(g)) if (v?.a === 1) props.push([k, v]);
  for (const [k, v] of props) {
    const keys = v.k, ascending = keys.every((key, n) => n === 0 || key.t > keys[n - 1].t);
    const first = JSON.stringify(keys[0].s), last = JSON.stringify(keys.at(-1).s ?? keys.at(-2).e);
    if (!ascending || keys[0].t !== 0 || keys.at(-1).t !== FRAMES || first !== last) {
      report('F4', 'error', `${node.nm}.${k}`, `keyframes ${!ascending ? 'are out of order' : keys[0].t !== 0 || keys.at(-1).t !== FRAMES ? `run ${keys[0].t}-${keys.at(-1).t}, not 0-120` : 'end on a different value than they start'}`, 'key frame 0 and frame 120 with the same rest value');
    }
  }
  node.kids.forEach(walkProps);
})(root);

// ---------- what the avatar is meant to be ----------
let spec, character = null, traitName = option('--trait');
if (option('--spec')) {
  try { character = JSON.parse(readFileSync(option('--spec'), 'utf8')); } catch (e) { fail(`cannot read the character file: ${e.message}`); }
  const body = character.body ?? character;
  speciesName = character.species ?? body.species ?? character.name ?? 'custom';
  spec = { ...body, custom: true };
  spec.accessories = (body.accessories || []).map(a => ({ ...a, material: a.material ?? (a.rigid ? 'rigid' : undefined), re: new RegExp(a.re ?? `^${a.id}$`), count: a.count ?? 1 }));
  spec.head ||= 'head';
  traitName ??= character.temperament?.trait;
} else if (option('--species')) {
  speciesName = option('--species');
  if (!SPECIES[speciesName]) fail(`unknown species "${speciesName}"; reference designs: ${Object.keys(SPECIES).join(', ')} (or pass --spec)`);
  spec = { ...SPECIES[speciesName], custom: false };
} else {
  spec = { head: option('--head') ?? 'head', accessories: [], custom: true };
}
const declaredEmotes = new Set(character?.emotes ?? spec.emotes ?? []);
const isEmote = nm => EMOTE.test(nm) || declaredEmotes.has(nm);
const omit = new Set(spec.omit ?? []);
const hsl = ([r, g, b]) => {
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, d = mx - mn;
  if (!d) return [0, 0, l];
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = mx === r ? ((g - b) / d) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [(h * 60 + 360) % 360, s, l];
};
const fillOf = nm => { const f = names.get(nm)?.fills[0]?.c?.k; return f ? f.slice(0, 3) : null; };
const hueGap = (a, b) => Math.min(Math.abs(a - b), 360 - Math.abs(a - b));
const accessoryIds = [...names.keys()].filter(nm => VOCAB.test(nm) && !FX.test(nm) && !isEmote(nm) && names.get(nm).geoms.length > 0 && !/^(frill-head|frill-horns)$/.test(nm));

// species signature (runs even when the head is missing)
const fill = fillOf(spec.head);
if (fill && spec.hue != null) {
  const [h, s] = hsl(fill);
  if (hueGap(h, spec.hue) > (spec.hueTolerance ?? 20) || s < 0.3) report('S2', 'error', spec.head, `body colour hue ${Math.round(h)} (saturation ${s.toFixed(2)}) does not fit ${speciesName} (${spec.hue})`, `paint the head near hue ${spec.hue} with saturation of at least 0.3`);
}
const known = new Set();
for (const a of spec.accessories) {
  const found = [...names.keys()].filter(k => a.re.test(k) && names.get(k).geoms.length + names.get(k).kids.length > 0);
  found.forEach(k => known.add(k));
  if (found.length !== a.count) report('S2', 'error', a.re.source, `${speciesName} needs ${a.count} of ${a.re.source}, found ${found.length}${found.length ? ` (${found.join(', ')})` : ''}`, `draw exactly ${a.count} matching parts with those names`);
}
for (const nm of accessoryIds) if (!known.has(nm) && !spec.accessories.some(a => a.re.test(nm))) {
  const owner = spec.custom ? null : Object.entries(SPECIES).find(([, sp]) => sp.accessories.some(a => a.re.test(nm)))?.[0];
  report('S2', 'error', nm, owner ? `"${nm}" belongs to ${owner}, not ${speciesName}` : `"${nm}" is an accessory that the character file does not declare`, spec.custom ? 'declare it in body.accessories so its attachment is checked, or remove it' : 'remove it');
}
if (spec.custom && option('--spec') && spec.accessories.length === 0) report('S2', 'warn', 'accessories', 'no signature accessory is declared', 'make sure the silhouette alone still reads as a dinosaur, or add a crest, horn, plate, frill, fin or spike');

// ---------- temperament ----------
const SHEET = ['rest', 'idle', 'gaze', 'blink', 'beat', 'emote', 'followThrough'];
const traitKeyResolved = traitName ? traitKey(traitName) : undefined;
if (character) {
  const t = character.temperament;
  if (!t?.trait) report('P0', 'error', 'temperament', 'the character file declares no temperament', 'add temperament.trait (for example "khó tính" or "eager") and the personality sheet');
  else {
    if (!traitKeyResolved && !t.bands) report('P0', 'warn', 'temperament', `"${t.trait}" is not a known trait, so motion cannot be checked against it`, `use one of ${Object.keys(TRAITS).join(', ')} (Vietnamese names work), or give temperament.bands`);
    const missing = SHEET.filter(k => !String(t.sheet?.[k] ?? '').trim());
    if (missing.length) report('P0', 'error', 'temperament.sheet', `the personality sheet has no line for: ${missing.join(', ')}`, 'write one line for each of rest, idle, gaze, blink, beat, emote and followThrough saying how the trait shows there');
    else {
      const words = [t.trait, traitKeyResolved, ...(TRAITS[traitKeyResolved]?.aliases ?? [])].filter(Boolean).map(norm);
      const vague = SHEET.filter(k => !words.some(w => norm(t.sheet[k]).includes(w)));
      if (vague.length) report('P0', 'warn', 'temperament.sheet', `these lines never name the trait "${t.trait}": ${vague.join(', ')}`, 'each line should say how that layer shows the same trait');
    }
  }
}
if (option('--assigned') && character) {
  const asKey = t => traitKey(t) ?? norm(t);
  const split = text => String(text ?? '').split(',').map(x => x.trim()).filter(Boolean);
  const want = split(option('--assigned')).map(asKey);
  const t = character.temperament ?? {};
  const have = [t.trait, ...split(t.secondary)].filter(Boolean).map(asKey);
  if (want.length && have[0] !== want[0]) report('P0', 'error', 'temperament', `the character file says "${t.trait ?? 'nothing'}", but the agent's assigned temperament is "${option('--assigned')}"`, 'redraw the temperament the agent was assigned; a personality never changes, so a different one means replacing the agent');
  else if (want[1] && have[1] !== want[1]) report('P0', 'warn', 'temperament', `the agent's secondary trait is "${split(option('--assigned'))[1]}", but the character file says "${t.secondary ?? 'nothing'}"`, 'add the secondary trait as temperament.secondary');
}
if (option('--team') && character) {
  const self = basename(option('--spec'));
  let others = [];
  try { others = readdirSync(option('--team')).filter(f => f.endsWith('.character.json') && f !== self); } catch (e) { fail(`cannot read the team folder: ${e.message}`); }
  const signature = c => JSON.stringify([(c.body ?? c).headShape ?? '', ((c.body ?? c).accessories ?? []).map(a => a.id ?? a.re).sort()]);
  for (const f of others) {
    let other; try { other = JSON.parse(readFileSync(join(option('--team'), f), 'utf8')); } catch { continue; }
    const ob = other.body ?? other, label = other.name ?? f;
    if (spec.hue != null && ob.hue != null && hueGap(spec.hue, ob.hue) < 30) report('S7', 'error', 'hue', `hue ${spec.hue} is within 30 degrees of ${label} (${ob.hue})`, 'pick a hue at least 30 degrees from every teammate');
    if (signature(character) === signature(other)) report('S7', 'warn', 'silhouette', `same head shape and accessories as ${label}`, 'change the head shape or the accessory family');
    const mine = character.temperament, theirs = other.temperament;
    if (mine?.signature && mine.signature === theirs?.signature) report('P0', 'warn', 'temperament.signature', `${label} already uses the signature beat "${mine.signature}"`, 'give this character its own signature beat');
  }
}

const head = rest.get(spec.head);
if (!head || !filled(head.polys).length) {
  report('S1', 'error', spec.head, `no head shape named "${spec.head}"`, `name the head shape "${spec.head}"`);
} else {
  const headPolys = () => filled(head.polys);
  const headBox = bbox(headPolys());
  const hw = headBox.x1 - headBox.x0, hh = headBox.y1 - headBox.y0;

  // required face parts
  const need = [['eye-left', 'left eye'], ['eye-right', 'right eye'], ['pupil-left', 'left pupil'], ['pupil-right', 'right pupil'], ['brow-left', 'left brow'], ['brow-right', 'right brow'], ['smile', 'mouth'], ...(spec.face || []).map(n => [n, n])].filter(([nm]) => !omit.has(nm));
  for (const [nm, label] of need) if (!rest.has(nm) || !rest.get(nm).polys.length) report('S1', 'error', nm, `the ${label} is missing`, `add a part named "${nm}"${nm === 'smile' ? ' (a beak or other mouth may use it too)' : ''}`);
  // A part named -left or -right comes in a pair: a lone brow, plate, spike or lid reads as a missing one. One of a pair may
  // move differently (a raised brow, a wink), but it still has a partner at rest.
  const allNames = new Set(names.keys());
  for (const nm of allNames) {
    const m = nm.match(/^(.*?-)(left|right)(-.*)?$/);
    if (!m) continue;
    const partner = `${m[1]}${m[2] === 'left' ? 'right' : 'left'}${m[3] ?? ''}`;
    if (allNames.has(partner) || omit.has(partner) || (spec.face || []).includes(partner) || (spec.pairs || []).some(pr => pr.includes(nm)) || !(names.get(nm).geoms.length + names.get(nm).kids.length)) continue;
    report('S6', 'error', partner, `the design has ${nm} but no ${partner}, so it looks like one is missing`, `draw ${partner} too (a raised brow reads as curious or mischievous only against a resting one), or list "${partner}" in body.omit`);
  }
  // The face sits on one centre line, in order: eyes above nostrils above mouth, the nostrils and the mouth under the eyes.
  {
    const box = parts => { const polys = parts.flatMap(nm => { const st = rest.get(nm); return st ? (filled(st.polys).length ? filled(st.polys) : st.polys.filter(p => p.length > 1)) : []; }); return bbox(polys); };
    const eyes = box(['eye-left', 'eye-right']), nose = box(names.has('nostrils') ? ['nostrils'] : ['nostril-left', 'nostril-right']), mouth = box(['smile']);
    if (eyes && nose && mouth) {
      const mid = b => (b.x0 + b.x1) / 2, low = b => (b.y0 + b.y1) / 2;
      if (Math.abs(mid(nose) - mid(mouth)) > 14) report('S11', 'error', 'smile', `the mouth is ${Math.abs(mid(nose) - mid(mouth)).toFixed(0)} px to the side of the nostrils, so the face is not on one centre line`, 'put the mouth under the nostrils; the nostrils and the mouth sit on the line between the eyes');
      if (Math.abs(mid(eyes) - mid(nose)) > 14) report('S11', 'error', 'nostrils', `the nostrils are ${Math.abs(mid(eyes) - mid(nose)).toFixed(0)} px to the side of the middle of the eyes`, 'centre the nostrils between the eyes');
      if (!(low(eyes) + 6 < low(nose) && low(nose) + 6 < low(mouth))) report('S11', 'error', 'face', 'the eyes, nostrils and mouth are not in order from top to bottom', 'draw the eyes above the nostrils and the nostrils above the mouth');
    }
  }
  // Face parts move as one: eyes, brows, nostrils, mouth, cheeks and lids all live inside the face group, so none of them
  // slides over the head on its own.
  if (names.has('face')) {
    const inside = new Set(); (function mark(n, on) { if (on) inside.add(n.nm); n.kids.forEach(k => mark(k, on || n.nm === 'face')); })(root, false);
    for (const nm of names.keys()) {
      if (/^(eye|pupil|brow|nostril|smile|mouth|blush|lid|lash)/.test(nm) && !inside.has(nm)) report('S10', 'error', nm, 'is a face part outside the face group, so it will not move with the other face parts', 'move it inside the face group');
    }
  }
  if (!omit.has('nostrils') && ![...names.keys()].some(k => /^nostril/.test(k))) report('S1', 'error', 'nostrils', 'no nostrils', 'add nostril-left / nostril-right or a nostrils group, or list "nostrils" in body.omit');

  const aspect = hw / hh;
  if (spec.aspect && (aspect < spec.aspect[0] || aspect > spec.aspect[1])) report('S2', 'warn', spec.head, `head is ${aspect.toFixed(2)} wide-to-tall; ${speciesName} is ${spec.aspect[0]}-${spec.aspect[1]}`, 'check the silhouette against the species reference');

  // rest-pose placement
  const roots = new Map();
  const zone = (c, z) => {
    const rx = (c[0] - (headBox.x0 + headBox.x1) / 2) / hw, ry = (c[1] - headBox.y0) / hh;
    return z === 'top' ? ry < 0.3 : z === 'side' ? Math.abs(rx) > 0.15 : z === 'front' ? Math.abs(rx) < 0.2 && ry > 0.4 : true;
  };
  for (const nm of known) {
    const st = rest.get(nm), def = spec.accessories.find(a => a.re.test(nm));
    const polys = filled(st.polys);
    if (!polys.length) { report('S3', 'error', nm, 'has no visible area at rest', 'draw it as a filled shape'); continue; }
    const g = gap(polys, headPolys());
    if (g > 1.5) report('S3', 'error', nm, `floats ${g.toFixed(1)} px away from the head at rest`, 'overlap it with the head along its base');
    const c = centre(polys), ratio = polys.reduce((s, p) => s + area(p), 0) / headPolys().reduce((s, p) => s + area(p), 0);
    if (def?.zone && c && !zone(c, def.zone)) report('S3', 'error', nm, `sits in the wrong place: a ${speciesName} ${def.zone === 'side' ? 'has it on the side of the head' : def.zone === 'top' ? 'has it on top of the head' : 'has it on the front of the head'}`, 'move it to the correct part of the head');
    if (ratio < 0.003 || ratio > 0.9) report('S3', 'error', nm, `is ${(ratio * 100).toFixed(1)}% of the head's area`, 'size it between 0.3% and 90% of the head');
    roots.set(nm, polys.flatMap((p, pi) => p.map((pt, k) => [pi, k, distanceTo(pt, headPolys())])).filter(r => r[2] <= 2));
    if (!roots.get(nm).length) report('S3', 'error', nm, 'has no point touching the head', 'draw its base on the head outline');
    if (def?.layer) {
      const order = []; (function z(n) { order.push(n.nm); n.kids.forEach(z); })(root);
      const ai = order.indexOf(nm), hi = order.indexOf(spec.head);
      const behind = ai > hi; // Lottie draws the first item on top, so later items are behind
      if (def.layer === 'behind' && !behind) report('S4', 'error', nm, 'is drawn over the head but should sit behind it', 'put it below the head in the layer order');
      if (def.layer === 'front' && behind) report('S4', 'error', nm, 'is hidden behind the head but should show in front', 'put it above the head in the layer order');
    }
    if (def?.shade === 'darker') {
      const f = fillOf(nm), h = fillOf(spec.head);
      if (f && h && hsl(f)[2] >= hsl(h)[2] - 0.03) report('S3', 'warn', nm, 'is not darker than the body', 'use a darker shade of the body hue for accessories');
    }
  }
  for (const [a, b] of spec.pairs || []) {
    const ca = rest.has(a) && centre(filled(rest.get(a).polys)), cb = rest.has(b) && centre(filled(rest.get(b).polys));
    if (ca && cb) {
      const mid = (headBox.x0 + headBox.x1) / 2;
      if (Math.abs(ca[0] - mid + (cb[0] - mid)) > hw * 0.12 || Math.abs(ca[1] - cb[1]) > hh * 0.1) report('S5', 'error', `${a}/${b}`, 'are not mirrored about the head', 'place the pair symmetrically');
    }
  }

  // eyes and face at rest
  const side = s => {
    const eye = rest.get(`eye-${s}`), pupil = rest.get(`pupil-${s}`);
    if (!eye || !pupil) return null;
    const white = eye.node.kids.filter(k => k.nm !== `pupil-${s}`).flatMap(k => rest.get(k.nm)?.polys ?? []).concat(eye.own);
    return { white: filled(white), pupil: filled(pupil.polys) };
  };
  const L = side('left'), R = side('right');
  if (L && R && L.white.length && R.white.length) {
    const cl = centre(L.white), cr = centre(R.white), bl = bbox(L.white), br = bbox(R.white);
    const rx = (bl.x1 - bl.x0) / 2, ry = (bl.y1 - bl.y0) / 2;
    if (Math.abs(cl[1] - cr[1]) > 10) report('S6', 'error', 'eyes', `eyes are ${Math.abs(cl[1] - cr[1]).toFixed(0)} px apart vertically`, 'level the eyes (a small tilt is fine, not more than 10 px)');
    const E = { gap: [28, 100], rx: [8, 36], ry: [10, 46], row: [0.28, 0.72], ...(spec.eyes || {}) };
    const gapX = cr[0] - cl[0];
    if (gapX < E.gap[0] || gapX > E.gap[1]) report('S6', 'error', 'eyes', `eyes are ${gapX.toFixed(0)} px apart; the allowed spacing is ${E.gap[0]}-${E.gap[1]} px`, 'move the eyes into the allowed spacing, or widen body.eyes.gap if the design calls for it');
    if (rx < E.rx[0] || rx > E.rx[1] || ry < E.ry[0] || ry > E.ry[1]) report('S6', 'error', 'eyes', `eye radii ${rx.toFixed(0)}x${ry.toFixed(0)} are outside ${E.rx[0]}-${E.rx[1]} x ${E.ry[0]}-${E.ry[1]}`, 'resize the eyes, or set body.eyes.rx and body.eyes.ry if the design calls for it');
    if (spec.eyesMin && ry < spec.eyesMin.ry) report('S6', 'error', 'eyes', `${speciesName} has large eyes (ry at least ${spec.eyesMin.ry}); these have ry ${ry.toFixed(0)}`, 'enlarge the eyes');
    const row = ((cl[1] + cr[1]) / 2 - headBox.y0) / hh;
    if (row < E.row[0] || row > E.row[1]) report('S6', 'error', 'eyes', `the eye row sits ${Math.round(row * 100)}% down the head; the allowed row is ${Math.round(E.row[0] * 100)}-${Math.round(E.row[1] * 100)}%`, 'move the eyes, or set body.eyes.row if the design calls for it');
    if (br.x0 < bl.x1 - 1) report('S6', 'error', 'eyes', 'the eyes overlap', 'separate them');
  }

  // ---------- motion ----------
  const headStates = frames.map(f => f.get(spec.head));
  const headInv = frames.map((_, k) => invert(headStates[k].M));
  const local0 = (k, pt) => (headInv[k] ? apply(headInv[k], pt) : pt);
  const headArea0 = headPolys().reduce((s, p) => s + area(p), 0);
  const headBad = framesWhere((f, k) => Math.abs(filled(headStates[k].polys).reduce((s, p) => s + area(p), 0) / headArea0 - 1) > 0.15);
  if (headBad.length) report('D4', 'error', spec.head, 'changes size by more than 15%, so it is not keeping its volume', 'keep sx x sy near 100% x 100% (squash one axis, stretch the other)', headBad);

  // Every accessory has a material, and the material decides how it may move against what it is attached to.
  // rigid (bone, horn, plate, beak, hood crest): no motion of its own. soft (ear, tuft, ruff, fleshy lobe): a limited swing.
  // It is measured in the frame it rides: the face for a part that sits on the face (a nose horn, brow horns), else the head.
  const layerOrder = []; (function z(n) { layerOrder.push(n.nm); n.kids.forEach(z); })(root);
  const spin = m => (Math.atan2(m[1], m[0]) * 180) / Math.PI;
  const turn = (a, b) => { let d = a - b; while (d > 180) d -= 360; while (d < -180) d += 360; return d; };
  // Largest stretch or squash a 2x2 matrix applies, as the distance of its singular values from 1.
  const stretch = m => {
    const e = m[0] * m[0] + m[1] * m[1], g = m[2] * m[2] + m[3] * m[3], f = m[0] * m[2] + m[1] * m[3];
    const t = e + g, root2 = Math.sqrt(Math.max(0, (e - g) ** 2 + 4 * f * f));
    return Math.max(Math.abs(Math.sqrt(Math.max(0, (t + root2) / 2)) - 1), Math.abs(Math.sqrt(Math.max(0, (t - root2) / 2)) - 1));
  };
  for (const nm of known) {
    const def = spec.accessories.find(a => a.re.test(nm));
    const b = bbox(filled(rest.get(nm)?.polys ?? [])), inv0 = rest.get(nm)?.M && invert(rest.get(nm).M);
    if (!b || !inv0) continue;
    if (!['rigid', 'soft'].includes(def?.material)) {
      report('S9', 'error', nm, 'its material is not declared, so nothing says how it may move', 'declare "material" in the character file: "rigid" (horn, hood crest, plate, spike, dome, beak: it rides what it grows from) or "soft" (ear, tuft, ruff, fleshy lobe: it may swing up to 16 degrees)');
      continue;
    }
    const front = layerOrder.indexOf(nm) < layerOrder.indexOf(spec.head);
    const c = centre(filled(rest.get(nm).polys));
    const headTop = bbox(filled(headStates[0].polys));
    // On the face: drawn over the head with its centre inside the head and below the top third (a crest, plate or dome is on the skull).
    const sitsOnFace = front && c && headTop && c[1] > headTop.y0 + 0.3 * (headTop.y1 - headTop.y0) && filled(headStates[0].polys).some(q => inPoly(c, q));
    const ridesFace = rest.has('face') && (def.rides ? def.rides === 'face' : sitsOnFace);
    const frameInv = ridesFace ? frames.map(f => (f.get('face')?.M ? invert(f.get('face').M) : null)) : headInv;
    const rel = k => (frameInv[k] && frames[k].get(nm)?.M ? mul(frameInv[k], frames[k].get(nm).M) : null);
    const R0 = rel(0), inv0R = R0 && invert(R0);
    if (!R0 || !inv0R) continue;
    const probes = [[b.x0, b.y0], [b.x1, b.y0], [b.x0, b.y1], [b.x1, b.y1], [(b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2]].map(pt => apply(inv0, pt));
    const home = probes.map(pt => apply(R0, pt));
    const moved = [], grown = [], swung = [];
    times.forEach((_, k) => {
      const R = rel(k);
      if (!R) { moved.push(0); grown.push(0); swung.push(0); return; }
      moved.push(Math.max(...probes.map((pt, n) => Math.hypot(...apply(R, pt).map((v, c) => v - home[n][c])))));
      grown.push(stretch(mul(inv0R, R)));
      swung.push(Math.abs(turn(spin(R), spin(R0))));
    });
    const against = ridesFace ? 'face' : 'head';
    if (def.material === 'rigid') {
      const drift = Math.max(...moved), pulse = Math.max(...grown);
      if (drift > 3 || pulse > 0.03) report('D10', 'error', nm, `moves against the ${against} (up to ${drift.toFixed(1)} px, size change ${Math.round(pulse * 100)}%), but it is rigid`, ridesFace ? 'an accessory that sits on the face lives inside the face group, so it slides with the eyes, nostrils and mouth, and has no motion of its own' : 'a rigid accessory rides the head: remove its own rotation, slide and scale, and put the follow-through on soft parts such as ears, tufts or a ruff', framesWhere((f, k) => moved[k] > 3 || grown[k] > 0.03));
    } else {
      const angle = Math.max(...swung), pulse = Math.max(...grown);
      if (angle > 18 || pulse > 0.2) report('D11', 'error', nm, `swings ${angle.toFixed(1)} degrees and changes size by ${Math.round(pulse * 100)}% against the ${against}, more than a soft part can`, 'keep a soft accessory within 16 degrees and about 15% squash', framesWhere((f, k) => swung[k] > 18 || grown[k] > 0.2));
      else if (angle > 16) report('D11', 'warn', nm, `swings ${angle.toFixed(1)} degrees against the ${against}`, 'keep a soft accessory within 16 degrees');
    }
  }
  // A front accessory never covers an eye, the mouth or the nostrils: only parts it is drawn above count.
  for (const nm of known) {
    if (layerOrder.indexOf(nm) > layerOrder.indexOf(spec.head)) continue;
    const bad = framesWhere((f, k) => {
      if (k % 4) return false;
      const acc = filled(f.get(nm)?.polys ?? []);
      return acc.length > 0 && ['eye-left', 'eye-right', 'smile', 'nostrils'].some(part => {
        if (layerOrder.indexOf(nm) > layerOrder.indexOf(part)) return false;
        const pts = filled(f.get(part)?.polys ?? []).flat();
        return pts.length > 0 && pts.filter(pt => acc.some(q => inPoly(pt, q))).length / pts.length > 0.05;
      });
    });
    if (bad.length) report('D12', 'error', nm, 'covers an eye, the mouth or the nostrils', 'keep a front accessory off the face parts, or draw it below them', bad);
  }
  // An accessory must grow from the head, not rest on it: a big shape with little of it inside the head, or a big
  // shape drawn over the head, reads as a hat laid on top and looks detached. Shares are of the accessory's own area.
  const inHead = (nm, k) => {
    const acc = filled(frames[k].get(nm)?.polys ?? []), head = filled(headStates[k].polys), b = bbox(acc);
    if (!b || !head.length) return null;
    let all = 0, inside = 0;
    for (let x = b.x0; x <= b.x1; x += 3) for (let y = b.y0; y <= b.y1; y += 3) {
      if (acc.some(q => inPoly([x, y], q))) { all++; if (head.some(q => inPoly([x, y], q))) inside++; }
    }
    return all ? inside / all : null;
  };
  // Background pixels that a 2 px closing of head + accessory fills are thin channels between them: a hairline gap.
  const channel = (acc, head) => {
    const pad = 4, b = bbox([...acc, ...head]);
    const x0 = Math.floor(b.x0) - pad, y0 = Math.floor(b.y0) - pad, w = Math.ceil(b.x1) - x0 + pad, h = Math.ceil(b.y1) - y0 + pad;
    const mask = new Uint8Array(w * h);
    for (const q of [...acc, ...head]) {
      const qb = bbox([q]);
      for (let y = Math.max(0, Math.floor(qb.y0) - y0); y <= Math.min(h - 1, Math.ceil(qb.y1) - y0); y++)
        for (let x = Math.max(0, Math.floor(qb.x0) - x0); x <= Math.min(w - 1, Math.ceil(qb.x1) - x0); x++)
          if (inPoly([x + x0 + 0.5, y + y0 + 0.5], q)) mask[y * w + x] = 1;
    }
    const disc = []; for (let dy = -2; dy <= 2; dy++) for (let dx = -2; dx <= 2; dx++) if (dx * dx + dy * dy <= 4) disc.push([dx, dy]);
    const sweep = (src, grow) => {
      const out = new Uint8Array(w * h);
      for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
        let v = grow ? 0 : 1;
        for (const [dx, dy] of disc) {
          const xx = x + dx, yy = y + dy, c = xx < 0 || yy < 0 || xx >= w || yy >= h ? 0 : src[yy * w + xx];
          if (grow ? c : !c) { v = grow ? 1 : 0; break; }
        }
        out[y * w + x] = v;
      }
      return out;
    };
    const closed = sweep(sweep(mask, true), false);
    let filled = 0; for (let i = 0; i < mask.length; i++) if (closed[i] && !mask[i]) filled++;
    return filled;
  };
  for (const nm of known) {
    const acc0 = filled(rest.get(nm)?.polys ?? []);
    if (!acc0.length) continue;
    const share = acc0.reduce((t, p) => t + area(p), 0) / headArea0;
    const buried = Math.min(...times.map((_, k) => k % 8 === 0 ? inHead(nm, k) : null).filter(v => v != null));
    const over = layerOrder.indexOf(nm) < layerOrder.indexOf(spec.head);
    const hairline = Math.max(...times.map((_, k) => k % 80 === 0 ? channel(filled(frames[k].get(nm)?.polys ?? []), filled(headStates[k].polys)) : 0));
    if (hairline >= 24) report('S8', 'error', nm, `a hairline channel of background (about ${hairline} px2) runs between it and the head, so it looks detached`, 'overlap its base with the head by at least 4 px along the whole base, or move it off the head by more than 4 px');
    const pct = v => `${Math.round(v * 100)}%`;
    if (share >= 0.15 && buried < 0.25) report('S8', 'error', nm, `rests on the head instead of growing from it: it is ${pct(share)} of the head's area but only ${pct(buried)} of it is inside the head`, 'draw it behind the head and bury its base well inside the head outline (at least a quarter of its area) so it looks grown from it');
    else {
      if (over && share >= 0.15 && spec.accessories.find(a => a.re.test(nm))?.layer !== 'front') report('S8', 'warn', nm, `is drawn over the head and covers ${pct(share)} of its area, so it reads as a hat`, 'put it behind the head and let only its tip show, or make it small');
      if (buried < 0.1) report('S8', 'warn', nm, `only ${pct(buried)} of it is inside the head at its worst frame, so a swing can open a gap`, 'extend its base deeper into the head');
    }
  }
  for (const nm of known) {
    const cache = frames.map((f, k) => f.get(nm)?.polys ?? []);
    const detached = framesWhere((f, k) => {
      const polys = filled(f.get(nm).polys);
      return !polys.length || gap(polys, filled(headStates[k].polys)) > 2;
    });
    if (detached.length) {
      const worst = Math.max(...detached.map(t => gap(filled(frames[times.indexOf(t)].get(nm).polys), filled(headStates[times.indexOf(t)].polys))));
      report('D1', 'error', nm, `separates from the head (gap up to ${Number.isFinite(worst) ? worst.toFixed(1) : 'n/a'} px)`, 'set the pivot (a and p) on the base where it meets the head, and reduce its swing or travel', detached);
    }
    const r = roots.get(nm) ?? [];
    const box = bbox(filled(rest.get(nm).polys)), diag = Math.hypot(box.x1 - box.x0, box.y1 - box.y0);
    const slid = [], lost = [];
    let worstDrift = 0;
    frames.forEach((f, k) => {
      const polys = f.get(nm).polys, head = filled(headStates[k].polys);
      let d = 0, kept = 0;
      for (const [pi, pk] of r) {
        const now = local0(k, polys[pi][pk]), was = local0(0, rest.get(nm).polys[pi][pk]);
        d = Math.max(d, Math.hypot(now[0] - was[0], now[1] - was[1]));
        if (distanceTo(polys[pi][pk], head) <= 3) kept++;
      }
      if (r.length && kept / r.length < 0.6) lost.push(times[k]);
      if (d > Math.max(12, 0.3 * diag)) slid.push(times[k]);
      worstDrift = Math.max(worstDrift, d);
    });
    if (lost.length) report('D1', 'error', nm, 'pulls its base off the head', 'pivot on the base where it meets the head and shorten the travel', lost);
    if (slid.length) report('D1', 'error', nm, `its base slides ${worstDrift.toFixed(1)} px along the head`, 'rotate or scale around the base, not around the far tip', slid);
    const a0 = filled(rest.get(nm).polys).reduce((s, p) => s + area(p), 0);
    const size = framesWhere(f => { const a = filled(f.get(nm).polys).reduce((s, p) => s + area(p), 0); return a0 && (a / a0 < 0.55 || a / a0 > 1.6); });
    if (size.length) report('D4', 'error', nm, 'grows or shrinks beyond 55%-160% of its size', 'keep squash and stretch within 10% on each axis', size);
  }

  // face parts stay in the head; pupils stay in the eyes
  const inside = (nm, outerOf, minFraction, tol, code, what) => {
    const bad = framesWhere((f, k) => {
      const st = f.get(nm);
      if (!st || st.op < 0.05) return false;
      const polys = filled(st.polys).length ? filled(st.polys) : st.polys.filter(p => p.length > 1);
      if (!polys.length) return false;
      return contained(polys, outerOf(f, k), tol) < minFraction;
    });
    if (bad.length) report(code, 'error', nm, `leaves ${what} while moving`, 'limit its travel so it stays inside', bad);
  };
  const eyeWhite = (s, f) => { const eye = f.get(`eye-${s}`); if (!eye) return []; return filled(eye.node.kids.filter(k => k.nm !== `pupil-${s}`).flatMap(k => f.get(k.nm)?.polys ?? []).concat(eye.own)); };
  for (const s of ['left', 'right']) {
    if (!rest.has(`eye-${s}`)) continue;
    inside(`pupil-${s}`, f => eyeWhite(s, f), 0.9, 1.5, 'D2', 'the eye white');
    const white = frames.map(f => eyeWhite(s, f));
    const bad = framesWhere((f, k) => white[k].length && contained(white[k], filled(f.get(spec.head).polys), 2) < 0.95);
    if (bad.length) report('D2', 'error', `eye-${s}`, 'leaves the head while moving', 'limit the face slide to a few pixels', bad);
    // squashing an eye into a slit instead of using a lid
    const w0 = eyeWhite(s, rest).reduce((sum, p) => sum + area(p), 0);
    const slit = framesWhere((f, k) => w0 && white[k].reduce((sum, p) => sum + area(p), 0) / w0 < 0.35);
    if (slit.length) report('D6', 'error', `eye-${s}`, 'the eye white is squashed to a slit', 'blink with a head-coloured lid over the eye, not by scaling the eye', slit);
  }
  for (const nm of names.keys()) {
    if (INSIDE_FX.test(nm) && rest.has(nm) && names.get(nm).geoms.length) {
      const bad = framesWhere((f, k) => { const st = f.get(nm); const polys = st.polys.filter(p => p.length > 1 && (area(p) > 0.5 || st.op > 0)); return st.op > 0.05 && polys.length && polys[0].some(pt => distanceTo(pt, filled(f.get(spec.head).polys)) > 3) && filled(st.polys).length > 0; });
      if (bad.length) report('D2', 'error', nm, 'pokes out of the head', 'keep face extras inside the head outline', bad);
    }
    if (/^(nostril|smile|brow)/.test(nm) && rest.has(nm) && names.get(nm).geoms.length) inside(nm, f => filled(f.get(spec.head).polys), 0.98, 2, 'D2', 'the head');
    if (isEmote(nm) && names.get(nm).geoms.length + names.get(nm).kids.length) {
      const bad = framesWhere((f, k) => {
        const st = f.get(nm), pts = st.polys.filter(p => p.length > 1);
        if (st.op < 0.05 || !filled(st.polys).length && !pts.length) return false;
        const b = bbox(pts); if (!b) return false;
        const covers = ['left', 'right'].some(s => eyeWhite(s, f).length && pts.flat().some(pt => distanceTo(pt, eyeWhite(s, f)) === 0));
        const w = b.x1 - b.x0, h = b.y1 - b.y0;
        return covers || (w > 1 && h > 1 && (b.x0 < 2 || b.x1 > 254 || b.y0 < 2 || b.y1 > 254));
      });
      if (bad.length) report('D7', 'error', nm, 'covers an eye or leaves the canvas', 'keep emotes off the eyes and at least 2 px inside the canvas', bad);
    }
  }

  // ---------- face layout ----------
  // The face read as a whole (centred, eyes clear of the outline and of each other) and part by part, at every half frame:
  // brows clear of the eyes and over their own eye, lids that are caps sweeping from the top, the closed-eye line only on
  // a closed eye, both eyes looking the same way, and nostrils, mouth and cheeks clear of the eyes and of each other.
  {
    const subtree = nm => { const out = []; (function walk(n) { out.push(n); n.kids.forEach(walk); })(names.get(nm)); return out; };
    const isLine = nm => names.has(nm) && subtree(nm).some(n => n.strokes.length) && !subtree(nm).some(n => n.fills.length);
    const halfStroke = (nm, f) => {
      const n = subtree(nm).find(x => x.strokes.length);
      if (!n) return 0;
      const M = f.get(n.nm)?.M ?? [1, 0, 0, 1, 0, 0];
      return (prop(n.strokes[0].w, 0)[0] * Math.sqrt(Math.abs(M[0] * M[3] - M[1] * M[2]))) / 2;
    };
    const lineDistance = (p, line) => {
      let best = Infinity;
      for (let a = 0; a + 1 < line.length; a++) {
        const q = line[a], r = line[a + 1], dx = r[0] - q[0], dy = r[1] - q[1], len = dx * dx + dy * dy;
        const u = len ? Math.max(0, Math.min(1, ((p[0] - q[0]) * dx + (p[1] - q[1]) * dy) / len)) : 0;
        best = Math.min(best, Math.hypot(p[0] - q[0] - u * dx, p[1] - q[1] - u * dy));
      }
      return best;
    };
    // A visible face part as points, closed areas and stroked lines.
    const surface = (nm, f) => {
      const st = f.get(nm);
      if (!st || st.op < 0.05) return null;
      if (isLine(nm)) { const lines = st.polys.filter(p => p.length > 1); return lines.length ? { lines, areas: [], half: halfStroke(nm, f) } : null; }
      const areas = filled(st.polys);
      return areas.length ? { lines: [], areas, half: 0 } : null;
    };
    const pointsOf = s => [...s.lines, ...s.areas].flat();
    const signedTo = (p, s) => Math.min(
      ...s.lines.map(l => lineDistance(p, l) - s.half),
      ...s.areas.map(q => (inPoly(p, q) ? -edgeDistance(p, q) : edgeDistance(p, q))));
    const clearance = (a, b) => Math.min(...pointsOf(a).map(p => signedTo(p, b) - a.half), ...pointsOf(b).map(p => signedTo(p, a) - b.half));
    const eyeSurface = (s, f) => { const w = eyeWhite(s, f); return w.length ? { lines: [], areas: w, half: 0 } : null; };
    const fmt = v => v.toFixed(1);
    const sides = ['left', 'right'].filter(s => rest.has(`eye-${s}`) && eyeWhite(s, rest).length);
    const other = s => (s === 'left' ? 'right' : 'left');
    const visibleAt = (nm, f) => { const st = f.get(nm); return !!st && st.op > 0.05 && st.polys.some(p => p.length > 1); };
    const order = nm => layerOrder.indexOf(nm);

    // L1, L2: each brow keeps clear of both eyes at every frame, and sits over its own eye at rest.
    for (const s of ['left', 'right']) {
      const brow = `brow-${s}`;
      if (!rest.has(brow) || !surface(brow, rest)) continue;
      let worst = Infinity;
      const touching = [], close = [];
      frames.forEach((f, k) => {
        const b = surface(brow, f);
        if (!b) return;
        const c = Math.min(...sides.map(e => clearance(b, eyeSurface(e, f))));
        worst = Math.min(worst, c);
        if (c < 0.5) touching.push(times[k]); else if (c < 2) close.push(times[k]);
      });
      if (touching.length) report('L1', 'error', brow, `touches the eye white (clearance down to ${fmt(worst)} px), so the brow reads as part of the eye`, 'raise the brow, or move it out over the eye, so at least 2 px of head shows between the brow stroke and the eye at every frame, including when the eye widens', touching);
      else if (close.length) report('L1', 'warn', brow, `comes within ${fmt(worst)} px of the eye white`, 'keep at least 2 px between the brow stroke and the eye', close);
      const own = sides.includes(s) && bbox(eyeWhite(s, rest)), bb = bbox(pointsOf(surface(brow, rest)).map(p => [p]));
      if (own && bb) {
        const overlap = Math.min(bb.x1, own.x1) - Math.max(bb.x0, own.x0), span = Math.min(bb.x1 - bb.x0, own.x1 - own.x0);
        const cx = (bb.x0 + bb.x1) / 2, mine = Math.abs(cx - (own.x0 + own.x1) / 2), theirs = sides.includes(other(s)) ? Math.abs(cx - centre(eyeWhite(other(s), rest))[0]) : Infinity;
        const over = pointsOf(surface(brow, rest)).filter(p => p[0] >= own.x0 && p[0] <= own.x1);
        const lift = over.length ? own.y0 - over.reduce((a, p) => a + p[1], 0) / over.length : Infinity, eh = own.y1 - own.y0;
        if (overlap < 0.4 * span || theirs < mine) report('L2', 'error', brow, 'is not over its own eye', `centre the brow over the ${s} eye; it may reach past the outer corner, but at least 40% of it lies over that eye`);
        else if (lift < 0) report('L2', 'error', brow, 'the part of the brow over the eye sits lower than the top of the eye', 'draw the brow above the eye');
        else if (lift > 0.8 * eh) report('L2', 'warn', brow, `floats ${fmt(lift)} px above its eye, more than 80% of the eye's height`, 'bring the brow down toward the eye so the two read together');
      }
    }

    // Lids: sample the eye white on a grid and test which samples the lid covers.
    const grid = new Map();
    const samples = (s, k) => {
      const key = `${s}:${k}`;
      if (grid.has(key)) return grid.get(key);
      const white = eyeWhite(s, frames[k]), b = bbox(white), cols = [];
      for (let x = Math.ceil(b.x0) + 1; x < b.x1 - 1; x += 2) {
        const col = [];
        for (let y = Math.ceil(b.y0); y <= b.y1; y += 2) if (white.some(q => inPoly([x, y], q))) col.push([x, y]);
        if (col.length > 1) cols.push(col);
      }
      grid.set(key, cols);
      return cols;
    };
    const lidCover = (s, k) => {
      const st = frames[k].get(`lid-${s}`);
      const lid = st && st.op > 0.05 ? filled(st.polys) : [];
      const cols = samples(s, k), all = cols.flat().length;
      if (!lid.length || !all) return { cover: 0, above: 0 };
      let covered = 0, above = 0;
      for (const col of cols) {
        const hit = col.map(p => lid.some(q => inPoly(p, q)));
        covered += hit.filter(Boolean).length;
        const first = hit.indexOf(true);
        if (first > 0) above = Math.max(above, col[first][1] - col[0][1]);
      }
      return { cover: covered / all, above };
    };
    const cover = new Map();
    for (const s of sides) if (rest.has(`lid-${s}`)) cover.set(s, times.map((_, k) => lidCover(s, k)));

    // L3: a lid is a cap from the top of the eye, never a blob, a lens or a crescent with white above it.
    for (const [s, list] of cover) {
      const bad = framesWhere((f, k) => list[k].cover > 0.02 && list[k].above > 3);
      if (bad.length) report('L3', 'error', `lid-${s}`, `leaves eye white above the lid (up to ${fmt(Math.max(...list.map(c => (c.cover > 0.02 ? c.above : 0))))} px), so mid-blink it reads as a blob or a lens instead of a lid`, 'key the lid every half frame while it moves, computed from its coverage (references/motion.md), and give it the same scale as its eye', bad);
    }
    // L4: a lid is drawn over the brows and marks, so it must not reach them.
    for (const s of ['left', 'right']) {
      const lid = `lid-${s}`;
      if (!names.has(lid)) continue;
      const below = [...names.keys()].filter(nm => /^(brow|mark)-/.test(nm) && order(nm) > order(lid) && rest.has(nm) && names.get(nm).geoms.length);
      for (const nm of below) {
        const bad = framesWhere(f => {
          const l = f.get(lid), part = surface(nm, f);
          if (!l || l.op < 0.05 || !part) return false;
          const caps = filled(l.polys);
          return caps.length && pointsOf(part).some(p => caps.some(q => inPoly(p, q)));
        });
        if (bad.length) report('L4', 'error', lid, `covers ${nm} while it closes`, `move ${nm} clear of the eye (the lid only covers the eye white plus about 1 px)`, bad);
      }
    }
    // L5, L6: the closed-eye line (a lash, or a happy-eye arc) shows only on a closed eye, and a closed eye shows one.
    for (const [s, list] of cover) {
      const marks = [`lash-${s}`, `arc-${s}`].filter(nm => names.has(nm));
      const open = framesWhere((f, k) => marks.some(nm => visibleAt(nm, f)) && list[k].cover < 0.95);
      if (open.length) report('L5', 'error', marks.join('/'), `the closed-eye line shows while the ${s} eye is still open (lid coverage down to ${Math.round(100 * Math.min(...open.map(t => list[times.indexOf(t)].cover)))}%)`, 'show the line on hold keys only while the lid covers the whole eye', open);
      const bare = framesWhere((f, k) => list[k].cover >= 0.999 && !marks.some(nm => visibleAt(nm, f)));
      if (bare.length) report('L6', 'warn', `lid-${s}`, 'the eye is fully closed but no closed-eye line shows, so the face looks eyeless', `show lash-${s} (or a happy-eye arc) while the lid is closed`, bare);
    }

    // L7: both eyes look the same way, and each glint sits in its pupil on the same side.
    const gaze = (s, f) => {
      const w = eyeWhite(s, f), p = f.get(`pupil-${s}`);
      if (!w.length || !p || !filled(p.polys).length) return null;
      const b = bbox(w), c = centre(filled(p.polys)), M = f.get(spec.head)?.M ?? [1, 0, 0, 1, 0, 0], r = Math.atan2(M[1], M[0]);
      const d = [c[0] - (b.x0 + b.x1) / 2, c[1] - (b.y0 + b.y1) / 2], u = [Math.cos(r) * d[0] + Math.sin(r) * d[1], -Math.sin(r) * d[0] + Math.cos(r) * d[1]];
      return [u[0] / ((b.x1 - b.x0) / 2), u[1] / ((b.y1 - b.y0) / 2)];
    };
    if (sides.length === 2) {
      const cross = framesWhere(f => { const a = gaze('left', f), b = gaze('right', f); return a && b && Math.hypot(a[0] - b[0], a[1] - b[1]) > 0.35; });
      if (cross.length) report('L7', 'warn', 'pupils', 'the two pupils look different ways', 'move both pupils together; a glance or side-eye moves both eyes', cross);
      const glint = s => [...names.keys()].find(nm => nm.includes('glint') && nm.includes(s) && names.get(nm).geoms.length);
      const quadrant = [];
      for (const s of sides) {
        const g = glint(s);
        if (!g) continue;
        const out = framesWhere(f => { const gs = f.get(g), p = f.get(`pupil-${s}`); return gs && p && gs.op > 0.05 && filled(gs.polys).length && contained(filled(gs.polys), filled(p.polys), 1.5) < 0.9; });
        if (out.length) report('L7', 'error', g, 'leaves its pupil', 'keep the glint inside the pupil, up and toward the light', out);
        let poke = 0;
        const rim = framesWhere(f => {
          const p = f.get(`pupil-${s}`), w = eyeWhite(s, f);
          if (!p || p.op < 0.05 || !w.length) return false;
          const d = Math.max(...filled(p.polys).flat().map(pt => (w.some(q => inPoly(pt, q)) ? 0 : Math.min(...w.map(q => edgeDistance(pt, q))))));
          poke = Math.max(poke, d);
          return d > 0.75;
        });
        if (rim.length) report('L7', 'error', `pupil-${s}`, `pokes ${fmt(poke)} px out of the eye white, where no lid covers it, so a dark sliver shows on the head`, 'keep the whole pupil inside the eye white as it looks around', rim);
        const gc = centre(filled(rest.get(g).polys)), pc = centre(filled(rest.get(`pupil-${s}`).polys));
        quadrant.push([Math.sign(Math.round(gc[0] - pc[0])), Math.sign(Math.round(gc[1] - pc[1]))]);
      }
      if (quadrant.length === 2 && (quadrant[0][0] !== quadrant[1][0] || quadrant[0][1] !== quadrant[1][1])) report('L7', 'warn', 'glints', 'the two glints sit on different sides of their pupils, as if lit from two directions', 'put both glints up and to the same side');
    }

    // L8: nostrils, mouth and cheeks keep clear of the eyes and of each other.
    const parts = { eye: s => (f => eyeSurface(s, f)) };
    const nose = names.has('nostrils') ? ['nostrils'] : ['nostril-left', 'nostril-right'].filter(nm => names.has(nm));
    const pairs = [];
    for (const s of sides) {
      for (const nm of [...nose, 'smile', 'mouth']) if (names.has(nm)) pairs.push([`eye-${s}`, nm, parts.eye(s), 1.5]);
      if (names.has(`blush-${s}`)) pairs.push([`eye-${s}`, `blush-${s}`, parts.eye(s), -1]);
    }
    for (const n of nose) for (const m of ['smile', 'mouth']) if (names.has(m)) pairs.push([n, m, f => surface(n, f), 1.5]);
    for (const s of ['left', 'right']) for (const m of ['smile', 'mouth', ...nose]) if (names.has(`blush-${s}`) && names.has(m)) pairs.push([`blush-${s}`, m, f => surface(`blush-${s}`, f), -1]);
    for (const [aName, bName, aAt, min] of pairs) {
      let worst = Infinity;
      const bad = framesWhere(f => {
        const a = aAt(f), b = surface(bName, f);
        if (!a || !b) return false;
        const c = clearance(a, b);
        worst = Math.min(worst, c);
        return c < min;
      });
      if (bad.length) report('L8', 'error', bName, min < 0 ? `overlaps ${aName} by ${fmt(-worst)} px` : `comes within ${fmt(worst)} px of ${aName}`, min < 0 ? `move it off ${aName}` : `keep at least ${min} px of head between them`, bad);
    }

    // L9: the face as a whole sits centred on the head, with room around and between the eyes.
    if (sides.length === 2) {
      const hb = headBox, hcx = (hb.x0 + hb.x1) / 2;
      const block = bbox(['eye-left', 'eye-right', 'brow-left', 'brow-right', ...nose, 'smile'].flatMap(nm => { const s = nm.startsWith('eye-') ? eyeSurface(nm.slice(4), rest) : surface(nm, rest); return s ? [pointsOf(s)] : []; }));
      const off = (block.x0 + block.x1) / 2 - hcx;
      if (Math.abs(off) > 0.06 * hw) report('L9', 'warn', 'face', `the face sits ${fmt(Math.abs(off))} px ${off > 0 ? 'right' : 'left'} of the head's middle`, 'centre the eyes, nostrils and mouth on the head, or tilt the whole head if the pose leans');
      for (const s of sides) {
        const room = Math.min(...eyeWhite(s, rest).flat().map(p => edgeDistance(p, headPolys().reduce((a, q) => (area(q) > area(a) ? q : a)))));
        if (room < 4) report('L9', 'warn', `eye-${s}`, `the eye white is only ${fmt(room)} px from the head outline, so it looks cramped`, 'move the eye inward or shrink it so at least 4 px of head surrounds it');
      }
      const bl = bbox(eyeWhite('left', rest)), br = bbox(eyeWhite('right', rest)), inner = br.x0 - bl.x1;
      if (inner < 3) report('L9', 'warn', 'eyes', `only ${fmt(inner)} px between the eyes, so at 44 px they merge into one shape`, 'keep at least 3 px of head between the eyes');
      const sm = surface('smile', rest);
      if (sm) {
        const mb = bbox(sm.lines.length ? sm.lines : sm.areas), span = centre(eyeWhite('right', rest))[0] - centre(eyeWhite('left', rest))[0];
        if (mb.x1 - mb.x0 > span) report('L9', 'warn', 'smile', `the mouth is ${fmt(mb.x1 - mb.x0)} px wide, wider than the ${fmt(span)} px between the eye centres`, 'narrow the mouth so it sits between the eyes');
      }
    }
  }

  // teleporting: no visible main part jumps more than 12 px between frames
  for (const nm of [...known, 'eye-left', 'eye-right', 'pupil-left', 'pupil-right', 'nostrils', 'smile']) {
    if (!rest.has(nm)) continue;
    const jumps = [];
    for (let k = 2; k < frames.length; k += 2) {
      const a = frames[k - 2].get(nm), b = frames[k].get(nm);
      if (!a || !b || !a.polys.length || !b.polys.length || a.op < 0.05 || b.op < 0.05) continue;
      const ca = centre(a.polys), cb = centre(b.polys);
      const la = local0(k - 2, ca), lb = local0(k, cb);
      const bb = bbox(filled(rest.get(nm).polys)), limit = bb ? Math.max(12, 0.14 * Math.hypot(bb.x1 - bb.x0, bb.y1 - bb.y0)) : 12;
      if (Math.hypot(la[0] - lb[0], la[1] - lb[1]) > limit) jumps.push(times[k]);
    }
    if (jumps.length) report('D3', 'error', nm, 'jumps too far in one frame (over 12 px, or 14% of its size)', 'spread the move over more frames', jumps);
  }
  const headJumps = [];
  for (let k = 2; k < frames.length; k += 2) {
    const a = centre(filled(headStates[k - 2].polys)), b = centre(filled(headStates[k].polys));
    if (Math.hypot(a[0] - b[0], a[1] - b[1]) > 20) headJumps.push(times[k]);
  }
  if (headJumps.length) report('D3', 'error', spec.head, 'the whole head jumps more than 20 px in one frame', 'ease the hop over more frames', headJumps);

  // canvas margin during motion
  const escaped = framesWhere(f => {
    const polys = filled(f.get(spec.head).polys).concat(known.size ? [...known].flatMap(nm => filled(f.get(nm).polys)) : []);
    const b = bbox(polys); return b && (b.x0 < 2 || b.y0 < 2 || b.x1 > 254 || b.y1 > 254);
  });
  if (escaped.length) report('D8', 'error', 'canvas', 'the head or an accessory reaches the canvas edge', 'reduce travel, tilt or squash so at least 2 px stay clear', escaped);
}

// ---------- loop closure ----------
{
  const end = frames.at(-1);
  let worst = 0, where = '';
  for (const [nm, st] of rest) {
    const e = end.get(nm);
    if (!e || e.polys.length !== st.polys.length) continue;
    st.polys.forEach((poly, pi) => poly.forEach((pt, k) => { const d = Math.hypot(pt[0] - e.polys[pi][k][0], pt[1] - e.polys[pi][k][1]); if (d > worst) { worst = d; where = nm; } }));
  }
  if (worst > 0.1) report('D5', 'error', where, `frame 120 differs from frame 0 by ${worst.toFixed(2)} px, so the loop jumps`, 'end every property on its rest value');
}

// ---------- SVG parity ----------
if (option('--svg')) {
  const svg = readFileSync(option('--svg'), 'utf8');
  const fit = svg.match(/id="canvas-fit"[^>]*transform="translate\(([-\d.e]+) ([-\d.e]+)\) scale\(([-\d.e]+) ([-\d.e]+)\)"/);
  const F = fit ? [Number(fit[3]), 0, 0, Number(fit[4]), Number(fit[1]), Number(fit[2])] : [1, 0, 0, 1, 0, 0];
  const ids = new Map();
  for (const m of svg.matchAll(/<path id="([^"]+)" d="([^"]+)"/g)) ids.set(m[1], svgPath(m[2]));
  for (const m of svg.matchAll(/<ellipse id="([^"]+)" cx="([-\d.]+)" cy="([-\d.]+)" rx="([-\d.]+)" ry="([-\d.]+)"/g)) {
    const [cx, cy, rx, ry] = m.slice(2).map(Number);
    ids.set(m[1], Array.from({ length: 28 }, (_, k) => [cx + rx * Math.cos((2 * Math.PI * k) / 28), cy + ry * Math.sin((2 * Math.PI * k) / 28)]));
  }
  const mismatched = [];
  for (const [id, pts] of ids) {
    const st = rest.get(id);
    if (!st) { mismatched.push(`${id} (missing in the Lottie)`); continue; }
    const a = bbox([pts.map(p => apply(F, p))]), b = bbox(st.own);
    if (!b || [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].some(d => Math.abs(d) > 0.75)) mismatched.push(id);
  }
  if (mismatched.length) report('D9', 'error', 'svg', `Lottie frame 0 differs from the SVG at: ${mismatched.slice(0, 8).join(', ')}`, 'generate both files from the same parts list');
  const extra = [];
  for (const [nm, st] of rest) {
    if (ids.has(nm) || !st.own.length || !nm) continue;
    const seen = st.op > 0.05 && st.own.some(p => (p.length > 2 && area(p) > 0.5) || (st.node.strokes.length && p.length > 1 && bbox([p]).x1 - bbox([p]).x0 > 0.5));
    if (seen) extra.push(nm);
  }
  if (extra.length) report('D9', 'error', 'rest pose', `visible at frame 0 but absent from the SVG: ${extra.slice(0, 8).join(', ')}`, 'start extra parts hidden (opacity 0 or zero scale)');
}
function svgPath(d) {
  const t = d.match(/[MLCQZ]|-?\d*\.?\d+/g) || [], pts = [];
  let i = 0, cur = [0, 0], start = [0, 0];
  const num = () => Number(t[i++]);
  while (i < t.length) {
    const c = t[i++];
    if (c === 'M') { cur = [num(), num()]; start = cur; pts.push(cur); }
    else if (c === 'L') { cur = [num(), num()]; pts.push(cur); }
    else if (c === 'C') { const a = [num(), num()], b = [num(), num()], e = [num(), num()]; for (let s = 1; s <= 10; s++) { const u = s / 10, v = 1 - u; pts.push([v ** 3 * cur[0] + 3 * v * v * u * a[0] + 3 * v * u * u * b[0] + u ** 3 * e[0], v ** 3 * cur[1] + 3 * v * v * u * a[1] + 3 * v * u * u * b[1] + u ** 3 * e[1]]); } cur = e; }
    else if (c === 'Q') { const a = [num(), num()], e = [num(), num()]; for (let s = 1; s <= 10; s++) { const u = s / 10, v = 1 - u; pts.push([v * v * cur[0] + 2 * v * u * a[0] + u * u * e[0], v * v * cur[1] + 2 * v * u * a[1] + u * u * e[1]]); } cur = e; }
    else if (c === 'Z') { cur = start; }
  }
  return pts;
}

// ---------- personality dials ----------
// Measured from the frames already evaluated, so a declared temperament can be compared with how the avatar moves.
function measure(headName) {
  const H = frames.map(f => f.get(headName));
  if (H.some(h => !h)) return null;
  const angle = M => (Math.atan2(M[1], M[0]) * 180) / Math.PI;
  const whole = k => Number.isInteger(times[k]);
  const idx = times.map((_, k) => k).filter(whole);
  const ctr = idx.map(k => centre(filled(H[k].polys)));
  const rot = idx.map(k => angle(H[k].M));
  const dy = ctr.map(c => c[1] - ctr[0][1]), dx = ctr.map(c => c[0] - ctr[0][0]);
  const speed = ctr.map((c, n) => (n ? Math.hypot(c[0] - ctr[n - 1][0], c[1] - ctr[n - 1][1]) : 0));
  const spin = rot.map((r, n) => (n ? Math.abs(r - rot[n - 1]) : 0));
  const activity = speed.map((v, n) => v + 1.5 * spin[n]);
  const smooth = activity.map((_, n) => (activity[Math.max(0, n - 1)] + activity[n] + activity[Math.min(activity.length - 1, n + 1)]) / 3);
  const beats = [];
  for (let n = 1; n < smooth.length - 1; n++) if (smooth[n] > 1.0 && smooth[n] >= smooth[n - 1] && smooth[n] > smooth[n + 1] && (!beats.length || n - beats.at(-1) >= 6)) beats.push(n);
  const gaps = beats.slice(1).map((b, n) => b - beats[n]);
  const mean = a => a.reduce((x, y) => x + y, 0) / a.length;
  const cv = gaps.length >= 2 ? Math.sqrt(mean(gaps.map(g => (g - mean(gaps)) ** 2))) / mean(gaps) : null;
  const dials = {
    headRotMax: +Math.max(...rot.map(r => Math.abs(r - rot[0]))).toFixed(1),
    travelMax: +Math.max(Math.max(...dy) - Math.min(...dy), Math.max(...dx) - Math.min(...dx)).toFixed(1),
    meanSpeed: +mean(speed).toFixed(2),
    stillFraction: +(idx.filter((_, n) => speed[n] < 0.25 && spin[n] < 0.15).length / idx.length).toFixed(2),
    beats: beats.length,
    beatSpacingCv: cv == null ? null : +cv.toFixed(2),
    restTilt: +rot[0].toFixed(1),
  };
  // blinks: lids that cover the eye briefly
  const lidArea = frames.map(f => filled(f.get('lid-left')?.polys ?? []).reduce((a, p) => a + area(p), 0));
  const eyeArea = eyeWhiteArea();
  if (rest.has('lid-left') && eyeArea) {
    const closed = lidArea.map(a => a / eyeArea > 0.9);
    let blinks = 0, run = 0;
    closed.forEach((c, k) => { if (c) run++; if ((!c || k === closed.length - 1) && run) { if (run * STEP <= 8) blinks++; run = 0; } });
    dials.blinks = blinks;
    dials.restLid = +(lidArea[0] / eyeArea).toFixed(2);
    dials.peakLid = +Math.min(1, Math.max(...lidArea) / eyeArea).toFixed(2);
    dials.halfLidFraction = +(lidArea.filter(x => x / eyeArea > 0.25 && x / eyeArea < 0.85).length / lidArea.length).toFixed(2);
  }
  // gaze: quick pupil moves inside the head
  const pup = frames.map((f, k) => { const p = f.get('pupil-left'); return p && filled(p.polys).length ? local0Of(k, centre(filled(p.polys)), H) : null; });
  if (pup.every(Boolean)) {
    let saccades = 0, cooldown = 0, range = 0;
    for (let k = 4; k < pup.length; k += 2) {
      const d = Math.hypot(pup[k][0] - pup[k - 4][0], pup[k][1] - pup[k - 4][1]);
      range = Math.max(range, Math.hypot(pup[k][0] - pup[0][0], pup[k][1] - pup[0][1]));
      if (cooldown > 0) cooldown -= 2;
      else if (d > 3.5) { saccades++; cooldown = 6; }
    }
    dials.saccades = saccades;
    dials.gazeRange = +range.toFixed(1);
  }
  // rest face: brow slope (positive = inner end lower, angry) and mouth curve (positive = smile)
  const mid = centre(filled(H[0].polys))[0];
  const slopes = ['brow-left', 'brow-right'].map(nm => {
    const pts = rest.get(nm)?.polys.flat();
    if (!pts?.length) return null;
    const a = pts[0], b = pts.at(-1), inner = Math.abs(a[0] - mid) < Math.abs(b[0] - mid) ? a : b, outer = inner === a ? b : a;
    return (Math.atan2(inner[1] - outer[1], Math.abs(inner[0] - outer[0]) || 1) * 180) / Math.PI;
  }).filter(v => v != null);
  if (slopes.length) dials.browSlope = +mean(slopes).toFixed(1);
  const sm = rest.get('smile')?.polys.flat();
  if (sm?.length > 2) {
    const a = sm[0], b = sm.at(-1), m = sm[Math.floor(sm.length / 2)], chord = Math.abs(b[0] - a[0]) || 1;
    dials.mouthCurve = +((m[1] - (a[1] + b[1]) / 2) / chord).toFixed(2);
  }
  return dials;
}
function eyeWhiteArea() {
  const eye = rest.get('eye-left');
  if (!eye) return 0;
  return filled(eye.node.kids.filter(k => k.nm !== 'pupil-left').flatMap(k => rest.get(k.nm)?.polys ?? []).concat(eye.own)).reduce((a, p) => a + area(p), 0);
}
function local0Of(k, pt, H) { const inv = invert(H[k].M); return inv ? apply(inv, pt) : pt; }
const dialsMeasured = (traitKeyResolved || character?.temperament?.bands) ? measure(spec.head) : null;
if (dialsMeasured) {
  const bands = { ...(TRAITS[traitKeyResolved]?.bands ?? {}), ...(character?.temperament?.bands ?? {}) };
  for (const [dial, [lo, hi]] of Object.entries(bands)) {
    const v = dialsMeasured[dial];
    if (v == null || (v >= lo && v <= hi)) continue;
    const label = traitName ?? character?.temperament?.trait;
    report('P1', 'warn', dial, `${dial} is ${v}; the "${label}" temperament keeps it within ${lo} to ${hi}`, HINTS[dial]?.[v > hi ? 0 : 1] ?? 'adjust the motion to the temperament');
  }
}
if (flag('--metrics')) { console.log(JSON.stringify(measure(option('--head') ?? 'head') ?? measure('frill-head'), null, 1)); process.exit(0); }

// ---------- output ----------
function printResult() {
  const errors = issues.filter(i => i.severity === 'error'), warnings = issues.filter(i => i.severity === 'warn');
  const result = { file, species: speciesName, passed: errors.length === 0, errors: errors.length, warnings: warnings.length, issues };
  if (flag('--json')) console.log(JSON.stringify(result, null, 2));
  else {
    console.log(`avatar anatomy: ${file} (species ${speciesName ?? 'not resolved'})`);
    for (const i of issues) console.log(`${i.severity === 'error' ? 'FAIL' : 'warn'} ${i.id} ${i.part}: ${i.message}${i.frames ? ` [frames ${i.frames}]` : ''}\n     fix: ${i.fix}`);
    console.log(errors.length ? `RESULT: ${errors.length} error(s), ${warnings.length} warning(s)` : `RESULT: pass${warnings.length ? ` with ${warnings.length} warning(s)` : ''}`);
  }
  return errors.length;
}
process.exit(printResult() ? 1 : 0);
