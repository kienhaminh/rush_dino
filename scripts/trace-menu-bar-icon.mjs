#!/usr/bin/env node
import { createHash } from "node:crypto";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(join(root, "landing/package.json"));
const sharp = require("sharp");
const source = join(root, "docs/brand/assets/ready-to-rush-head.png");
const input = await readFile(source);
const { data, info } = await sharp(input).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
if (info.width !== 1024 || info.height !== 1024) throw new Error("Expected the approved 1024 px head export");
const mask = Uint8Array.from({ length: info.width * info.height }, (_, p) => data[p * 4 + 3] >= 128 ? 1 : 0);

function components(box, matches) {
  const seen = new Set();
  const groups = [];
  for (let y = box[1]; y < box[3]; y++) for (let x = box[0]; x < box[2]; x++) {
    const start = y * info.width + x;
    if (seen.has(start) || !matches(start)) continue;
    const pixels = [start];
    seen.add(start);
    for (let next = 0; next < pixels.length; next++) {
      const px = pixels[next] % info.width;
      const py = Math.floor(pixels[next] / info.width);
      for (const [nx, ny] of [[px - 1, py], [px + 1, py], [px, py - 1], [px, py + 1]]) {
        const neighbor = ny * info.width + nx;
        if (nx < box[0] || nx >= box[2] || ny < box[1] || ny >= box[3] || seen.has(neighbor) || !matches(neighbor)) continue;
        seen.add(neighbor);
        pixels.push(neighbor);
      }
    }
    groups.push({ pixels });
  }
  return groups.sort((a, b) => b.pixels.length - a.pixels.length);
}

function cut(group) {
  if (!group || group.pixels.length < 500) throw new Error("Approved face feature could not be traced");
  for (const p of group.pixels) mask[p] = 0;
}

const dark = p => data[p * 4 + 3] >= 128 && data[p * 4] < 100 && data[p * 4 + 1] < 100 && data[p * 4 + 2] < 190;
for (const box of [[110, 370, 240, 465], [485, 340, 695, 460]]) cut(components(box, dark)[0]);

const nostrils = [];
for (const [box, width, height] of [[[100, 655, 250, 795], 46, 50], [[405, 605, 530, 750], 50, 54]]) {
  const group = components(box, dark)[0];
  if (!group || group.pixels.length < 500) throw new Error("Approved nostril position could not be traced");
  const cx = group.pixels.reduce((sum, p) => sum + p % info.width + 0.5, 0) / group.pixels.length;
  const cy = group.pixels.reduce((sum, p) => sum + Math.floor(p / info.width) + 0.5, 0) / group.pixels.length;
  for (let y = Math.floor(cy - height / 2); y < Math.ceil(cy + height / 2); y++) {
    for (let x = Math.floor(cx - width / 2); x < Math.ceil(cx + width / 2); x++) {
      if (((x + 0.5 - cx) / (width / 2)) ** 2 + ((y + 0.5 - cy) / (height / 2)) ** 2 <= 1) mask[y * info.width + x] = 0;
    }
  }
  nostrils.push({ center: [cx, cy], width, height });
}

function cutEye(group) {
  if (!group || group.pixels.length < 10000) throw new Error("Approved eye outline could not be traced");
  const points = group.pixels.map(p => [p % info.width + 0.5, Math.floor(p / info.width) + 0.5]).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const cross = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
  const lower = [], upper = [];
  for (const point of points) {
    while (lower.length >= 2 && cross(lower.at(-2), lower.at(-1), point) <= 0) lower.pop();
    lower.push(point);
  }
  for (const point of points.toReversed()) {
    while (upper.length >= 2 && cross(upper.at(-2), upper.at(-1), point) <= 0) upper.pop();
    upper.push(point);
  }
  const hull = [...lower.slice(0, -1), ...upper.slice(0, -1)];
  const minX = Math.floor(Math.min(...hull.map(p => p[0]))), maxX = Math.ceil(Math.max(...hull.map(p => p[0])));
  const minY = Math.floor(Math.min(...hull.map(p => p[1]))), maxY = Math.ceil(Math.max(...hull.map(p => p[1])));
  for (let y = minY; y < maxY; y++) for (let x = minX; x < maxX; x++) {
    if (hull.every((p, i) => cross(p, hull[(i + 1) % hull.length], [x + 0.5, y + 0.5]) >= 0)) mask[y * info.width + x] = 0;
  }
}
for (const box of [[90, 465, 260, 665], [510, 425, 750, 650]]) cutEye(components(box, dark)[0]);

const mouth = p => {
  const r = data[p * 4], g = data[p * 4 + 1], b = data[p * 4 + 2];
  const x = p % info.width, y = Math.floor(p / info.width);
  return (r > g * 1.3 && r > b * 0.85) || (x >= 475 && x < 556 && y >= 765 && y < 835 && r > 165 && g > 155 && b > 150 && r > b * 0.92);
};
const mouthGroup = components([265, 695, 670, 920], mouth)[0];
if (!mouthGroup || mouthGroup.pixels.length < 10000) throw new Error("Approved smile could not be traced");
const dilation = new Uint8Array(mask.length);
for (const p of mouthGroup.pixels) {
  const x = p % info.width, y = Math.floor(p / info.width);
  for (let dy = -4; dy <= 4; dy++) for (let dx = -4; dx <= 4; dx++) dilation[(y + dy) * info.width + x + dx] = 1;
}
for (let y = 695; y < 920; y++) for (let x = 265; x < 670; x++) {
  let keep = true;
  for (let dy = -4; dy <= 4 && keep; dy++) for (let dx = -4; dx <= 4; dx++) if (!dilation[(y + dy) * info.width + x + dx]) { keep = false; break; }
  if (keep) mask[y * info.width + x] = 0;
}

const stride = info.width + 1;
const edges = new Map();
function edge(x1, y1, x2, y2) {
  const from = y1 * stride + x1, to = y2 * stride + x2;
  if (!edges.has(from)) edges.set(from, []);
  edges.get(from).push(to);
}
const filled = (x, y) => x >= 0 && y >= 0 && x < info.width && y < info.height && mask[y * info.width + x];
for (let y = 0; y < info.height; y++) for (let x = 0; x < info.width; x++) if (filled(x, y)) {
  if (!filled(x, y - 1)) edge(x, y, x + 1, y);
  if (!filled(x + 1, y)) edge(x + 1, y, x + 1, y + 1);
  if (!filled(x, y + 1)) edge(x + 1, y + 1, x, y + 1);
  if (!filled(x - 1, y)) edge(x, y + 1, x, y);
}

function simplify(points, tolerance = 2) {
  if (points.length <= 2) return points;
  const a = points[0], b = points.at(-1), dx = b[0] - a[0], dy = b[1] - a[1];
  let farthest = 0, index = 0;
  for (let i = 1; i < points.length - 1; i++) {
    const p = points[i];
    const t = dx || dy ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy))) : 0;
    const distance = Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
    if (distance > farthest) { farthest = distance; index = i; }
  }
  if (farthest <= tolerance) return [a, b];
  return [...simplify(points.slice(0, index + 1), tolerance).slice(0, -1), ...simplify(points.slice(index), tolerance)];
}

const contours = [];
const direction = (from, to) => to === from + 1 ? 0 : to === from + stride ? 1 : to === from - 1 ? 2 : 3;
while (edges.size) {
  const start = edges.keys().next().value;
  const points = [];
  let current = start, incoming = 0;
  do {
    points.push([current % stride, Math.floor(current / stride)]);
    const choices = edges.get(current);
    if (!choices?.length) throw new Error("Open contour in head mask");
    choices.sort((a, b) => [1, 0, 3, 2].indexOf((direction(current, a) - incoming + 4) % 4) - [1, 0, 3, 2].indexOf((direction(current, b) - incoming + 4) % 4));
    const next = choices.shift();
    if (!choices.length) edges.delete(current);
    incoming = direction(current, next);
    current = next;
  } while (current !== start);
  const area = Math.abs(points.reduce((sum, p, i) => { const q = points[(i + 1) % points.length]; return sum + p[0] * q[1] - q[0] * p[1]; }, 0)) / 2;
  if (area >= 40) contours.push({ area, points: simplify([...points, points[0]]).slice(0, -1) });
}
contours.sort((a, b) => b.area - a.area);
if (contours.length !== 8 || contours[0].area < 500000) throw new Error("Expected head, two eyes, two brows, two nostrils and smile");

const path = contours.map(({ points }) => {
  const n = points.length;
  const segments = points.map((p, i) => {
    const previous = points[(i + n - 1) % n], next = points[(i + 1) % n], after = points[(i + 2) % n];
    const c1 = [p[0] + (next[0] - previous[0]) / 6, p[1] + (next[1] - previous[1]) / 6];
    const c2 = [next[0] - (after[0] - p[0]) / 6, next[1] - (after[1] - p[1]) / 6];
    return `C${[...c1, ...c2, ...next].map(v => Number(v.toFixed(3))).join(" ")}`;
  });
  return `M${points[0].join(" ")}${segments.join("")}Z`;
}).join("");
const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024"><path fill="#000" fill-rule="evenodd" d="${path}"/></svg>\n`;
const silhouette = Buffer.from(svg.replace(/ d="[^"]+"/, ` d="${path.split("Z")[0]}Z"`));
const outline = await sharp(silhouette).ensureAlpha().raw().toBuffer();
let intersection = 0, union = 0;
for (let i = 3; i < data.length; i += 4) {
  const original = data[i] >= 128, traced = outline[i] >= 128;
  if (original && traced) intersection++;
  if (original || traced) union++;
}
const silhouetteMatch = intersection / union;
if (silhouetteMatch < 0.995) throw new Error("Traced silhouette does not match the approved logo");
const geometry = `import AppKit\n\nenum MenuBarIconContours {\n    static let paths: [[CGPoint]] = [\n${contours.map(({ points }) => `        [\n${points.map(p => `            .init(x: ${p[0]}, y: ${p[1]}),`).join("\n")}\n        ],`).join("\n")}\n    ]\n}\n`;
const geometryPath = join(root, "macos/Sources/RushDinoMac/MenuBarIconContours.swift");
if (await readFile(geometryPath, "utf8").catch(() => "") !== geometry) await writeFile(geometryPath, geometry);
await writeFile(join(root, "docs/brand/assets/rushdino-menu-bar.svg"), svg);
const previewDir = join(root, "dist/brand-assets");
await mkdir(previewDir, { recursive: true });
await writeFile(join(previewDir, "menu-bar-trace.json"), JSON.stringify({ source: "docs/brand/assets/ready-to-rush-head.png", sha256: createHash("sha256").update(input).digest("hex"), contours: contours.length, points: contours.reduce((sum, c) => sum + c.points.length, 0), contourTolerancePx: 2, silhouetteMatch, tooth: "removed", pupils: "removed", eyebrows: "restored from logo", nostrils }, null, 2) + "\n");
console.log(`Traced approved head: ${contours.length} contours, ${contours.reduce((sum, c) => sum + c.points.length, 0)} points`);
