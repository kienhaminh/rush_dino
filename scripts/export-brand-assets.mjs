#!/usr/bin/env node
import { mkdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(join(root, "landing/package.json"));
const sharp = require("sharp");
const source = join(root, "docs/brand/concepts/pocket-rex-sol/02-ready-to-rush.png");
const iconSource = join(root, "docs/brand/concepts/pocket-rex-icons/full-head-source.png");
const assets = join(root, "docs/brand/assets");
const iconset = join(root, "macos/Resources/Assets.xcassets/AppIcon.appiconset");
const previewDir = join(root, "dist/brand-assets");
const tokens = JSON.parse(await readFile(join(root, "docs/brand/tokens.json"), "utf8"));

await mkdir(assets, { recursive: true });
await mkdir(previewDir, { recursive: true });

const { data, info } = await sharp(source).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
const visited = new Uint8Array(info.width * info.height);
const queue = new Int32Array(visited.length);
let largest = [];
for (let start = 0; start < visited.length; start++) {
  if (visited[start] || data[start * 4 + 3] < 32) continue;
  let end = 1;
  queue[0] = start;
  visited[start] = 1;
  for (let next = 0; next < end; next++) {
    const pixel = queue[next];
    const x = pixel % info.width;
    const y = Math.floor(pixel / info.width);
    for (let dy = -1; dy <= 1; dy++) {
      for (let dx = -1; dx <= 1; dx++) {
        const nx = x + dx;
        const ny = y + dy;
        if (nx < 0 || nx >= info.width || ny < 0 || ny >= info.height) continue;
        const neighbor = ny * info.width + nx;
        if (visited[neighbor] || data[neighbor * 4 + 3] < 32) continue;
        visited[neighbor] = 1;
        queue[end++] = neighbor;
      }
    }
  }
  if (end > largest.length) largest = queue.slice(0, end);
}
if (largest.length < visited.length / 4) throw new Error("Mascot silhouette is unexpectedly small");

const matte = new Uint8Array(visited.length);
for (const pixel of largest) {
  const x = pixel % info.width;
  const y = Math.floor(pixel / info.width);
  for (let dy = -2; dy <= 2; dy++) {
    for (let dx = -2; dx <= 2; dx++) {
      const nx = x + dx;
      const ny = y + dy;
      if (nx >= 0 && nx < info.width && ny >= 0 && ny < info.height) matte[ny * info.width + nx] = 1;
    }
  }
}
for (let pixel = 0; pixel < matte.length; pixel++) {
  if (!matte[pixel]) data[pixel * 4 + 3] = 0;
}

const mascot = await sharp(data, { raw: info }).png().toBuffer();
await sharp(mascot).toFile(join(assets, "ready-to-rush.png"));
await sharp(mascot).resize(1024, 1024).toFile(join(root, "landing/public/mascot.png"));

const headMask = Buffer.from('<svg width="820" height="770" xmlns="http://www.w3.org/2000/svg"><path fill="white" d="M0 0H820V545C800 595 730 632 650 666C570 700 460 740 350 750C230 750 120 715 60 670L0 635Z"/></svg>');
const croppedHead = await sharp(mascot)
  .extract({ left: 100, top: 0, width: 820, height: 770 })
  .composite([{ input: headMask, blend: "dest-in" }])
  .png().toBuffer();
const head = await sharp(croppedHead)
  .resize(1024, 1024, { fit: "contain", background: "#00000000" })
  .png().toBuffer();
await sharp(head).toFile(join(assets, "ready-to-rush-head.png"));

const tileMask = Buffer.from('<svg width="824" height="824" xmlns="http://www.w3.org/2000/svg"><rect width="824" height="824" rx="184" fill="white"/></svg>');
const iconArt = await sharp(iconSource)
  .extract({ left: 108, top: 110, width: 1039, height: 1037 })
  .resize(824, 824)
  .composite([{ input: tileMask, blend: "dest-in" }])
  .png().toBuffer();
const appIcon = await sharp({ create: { width: 1024, height: 1024, channels: 4, background: "#00000000" } })
  .composite([{ input: iconArt, left: 100, top: 100 }]).png().toBuffer();
await sharp(appIcon).toFile(join(assets, "ready-to-rush-icon.png"));
await sharp(appIcon).resize(256, 256).toFile(join(root, "landing/public/app-icon.png"));
await sharp(appIcon).resize(512, 512).toFile(join(root, "landing/app/icon.png"));
await sharp(appIcon).toFile(join(iconset, "AppIcon.png"));
const catalog = JSON.parse(await readFile(join(iconset, "Contents.json"), "utf8"));
for (const entry of catalog.images) {
  const size = Number(entry.size.split("x")[0]) * Number.parseInt(entry.scale, 10);
  if (entry.filename !== "AppIcon.png") await sharp(appIcon).resize(size, size).toFile(join(iconset, entry.filename));
}

const previewLayers = [];
for (const [row, canvas] of [tokens.ramps.neutral[50], tokens.ramps.neutral[950]].entries()) {
  previewLayers.push({ input: await sharp({ create: { width: 1000, height: 320, channels: 4, background: canvas } }).png().toBuffer(), left: 0, top: row * 320 });
  for (const [image, size, left, top] of [[mascot, 280, 20, 20], [head, 240, 330, 40], [appIcon, 240, 610, 40], [appIcon, 32, 900, 100], [appIcon, 16, 908, 170]]) {
    previewLayers.push({ input: await sharp(image).resize(size, size).png().toBuffer(), left, top: row * 320 + top });
  }
}
await sharp({ create: { width: 1000, height: 640, channels: 4, background: "#00000000" } })
  .composite(previewLayers).png().toFile(join(previewDir, "ready-to-rush-preview.png"));
console.log("Exported Ready to Rush mascot, head, website icon and all macOS icon sizes.");
console.log(join(previewDir, "ready-to-rush-preview.png"));
