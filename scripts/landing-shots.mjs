#!/usr/bin/env node
// Capture every landing slide in light and dark at desktop, laptop, tablet and mobile sizes.
// Usage: [SECTIONS=a,b] [VIEWPORTS=desktop,laptop,tablet,portrait,mobile] [SCHEMES=light,dark] [MOTION=reduce] node scripts/landing-shots.mjs [url] [outDir]
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const url = process.argv[2] ?? "http://localhost:3107";
const outDir = resolve(process.argv[3] ?? "dist/brand-shots");
const chrome = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const port = 9333;
const viewports = [
  { name: "desktop", width: 1440, height: 900, mobile: false },
  { name: "laptop", width: 1280, height: 720, mobile: false },
  { name: "tablet", width: 1024, height: 768, mobile: false },
  { name: "portrait", width: 820, height: 1180, mobile: true },
  { name: "mobile", width: 390, height: 844, mobile: true },
].filter((vp) => !process.env.VIEWPORTS || process.env.VIEWPORTS.split(",").includes(vp.name));
const schemes = (process.env.SCHEMES ?? "light,dark").split(",");
const sections = (
  process.env.SECTIONS ?? "top,agents,workflows,playbooks,memory,learning,tokens,messaging,models,safety,start"
).split(",");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const browser = spawn(chrome, [
  "--headless=new",
  `--remote-debugging-port=${port}`,
  `--user-data-dir=${join(tmpdir(), "rushdino-landing-shots")}`,
  `--use-angle=${process.env.ANGLE ?? "metal"}`,
  "--enable-unsafe-swiftshader",
  "--hide-scrollbars",
  "about:blank",
]);

async function target() {
  for (let i = 0; i < 50; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = list.find((t) => t.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(200);
  }
  throw new Error("Chrome did not start");
}

const ws = new WebSocket(await target());
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let nextId = 0;
const pending = new Map();
ws.addEventListener("message", (event) => {
  const msg = JSON.parse(event.data);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
});
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = ++nextId;
    const timer = setTimeout(() => rej(new Error(`${method}: timed out`)), 30000);
    pending.set(id, (msg) => {
      clearTimeout(timer);
      msg.error ? rej(new Error(`${method}: ${msg.error.message}`)) : res(msg.result);
    });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) =>
  (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;

mkdirSync(outDir, { recursive: true });
await send("Page.enable");
await send("Runtime.enable");
const errors = [];
ws.addEventListener("message", (event) => {
  const msg = JSON.parse(event.data);
  if (msg.method === "Runtime.exceptionThrown") {
    const details = msg.params.exceptionDetails;
    errors.push(details.exception?.description ?? details.text);
  }
  if (msg.method === "Runtime.consoleAPICalled" && msg.params.type === "error")
    errors.push(msg.params.args.map((a) => a.value ?? a.description).join(" "));
});

try {
  for (const vp of viewports) {
    await send("Emulation.setDeviceMetricsOverride", {
      width: vp.width,
      height: vp.height,
      deviceScaleFactor: Number(process.env.SCALE ?? 2),
      mobile: vp.mobile,
    });
    for (const scheme of schemes) {
      await send("Emulation.setEmulatedMedia", {
        features: [
          { name: "prefers-color-scheme", value: scheme },
          { name: "prefers-reduced-motion", value: process.env.MOTION ?? "no-preference" },
        ],
      });
      await send("Storage.clearDataForOrigin", { origin: new URL(url).origin, storageTypes: "local_storage" });
      await send("Page.navigate", { url });
      await sleep(4500);
      const origin = await evaluate("performance.timeOrigin");
      for (const section of sections) {
        if (section !== "top") {
          await evaluate(`document.getElementById(${JSON.stringify(section)})?.scrollIntoView({ behavior: "instant" })`);
          await sleep(4200);
        }
        const state = await evaluate(
          `({ origin: performance.timeOrigin, dark: document.documentElement.dataset.theme === "dark", at: [...document.querySelectorAll("[data-slide]")].find((s) => Math.abs(s.offsetTop - scrollY) < 2)?.id })`,
        );
        if (state.origin !== origin || state.dark !== (scheme === "dark") || state.at !== section) {
          errors.push(`${vp.name}/${scheme}/${section}: page state ${JSON.stringify(state)}`);
        }
        const { data } = await send("Page.captureScreenshot", { format: "png" });
        const suffix = process.env.MOTION === "reduce" ? "-reduced" : "";
        const file = join(outDir, `landing-${section}-${vp.name}-${scheme}${suffix}.png`);
        writeFileSync(file, Buffer.from(data, "base64"));
        console.log(file);
      }
    }
  }
} finally {
  ws.close();
  browser.kill();
}
if (errors.length) {
  console.error("page errors:\n" + errors.join("\n"));
  process.exit(1);
}
