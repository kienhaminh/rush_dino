// Drives the canvas board (src/web_page/board.js, frame.js) in Chromium: real pointer, wheel and
// keys, with a stand-in for the app that keeps the messages. Run: node tests/board/run.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const source = (name) => readFileSync(new URL(`../../src/web_page/${name}`, import.meta.url), "utf8")
  .replaceAll("%KEY%", "secret");
const only = process.argv[2];

const HOME = `<!doctype html><style>body{margin:0;font:16px sans-serif}li{height:30px}</style>
<body data-rd="0"><h1 data-rd="1" style="margin:20px;width:300px">Hello <br data-rd="2">there</h1>
<p data-rd="3" style="margin:20px;padding:10px">Save <b data-rd="4">all</b> now</p>
<div data-rd="5" style="position:absolute;left:200px;top:200px;width:100px;height:50px;background:#ccc"></div>
<ul data-rd="6" style="position:absolute;left:0;top:300px;margin:0;padding:0;width:200px"><li data-rd="7">a</li><li data-rd="8">b</li><li data-rd="9">c</li></ul>
<a data-rd="10" href="Second.html" style="position:absolute;left:350px;top:10px">Go</a>
<script>window.seen=[];addEventListener("message",e=>seen.push(e.data));
try{parent.postMessage({rush:"guess"},"*",[new MessageChannel().port2])}catch{}</script></body>`;
// Two frames that share a stylesheet and a script, whose elements the app has named.
const LOOK = `@import "base.css";
.button{background:var(--accent);color:white;border-radius:8px;padding:10px}
.title{font-size:28px;font-weight:700}.note{font-size:12px}`;
const PARTS = `customElements.define("app-nav",class extends HTMLElement{connectedCallback(){
this.innerHTML=\`<nav data-rd="1000000" style="display:flex;gap:10px;height:40px"><a data-rd="1000001" href="A.html">Home</a><a data-rd="1000002" href="B.html">Plan</a></nav>\`}})`;
const DESIGNED = (name) => `<!doctype html><link rel="stylesheet" href="../design/look.css"><script src="../design/parts.js"></script>
<style>body{margin:0;color:var(--ink)}#own{color:green}</style>
<body data-rd="0"><app-nav data-rd="1"></app-nav><h1 data-rd="2" class="title" style="margin:0;height:50px;font-weight:400">${name}</h1>
<button data-rd="3" class="button big" style="position:absolute;left:20px;top:200px;width:200px;height:50px">Go</button>
<p data-rd="4" id="own" style="margin:0;height:40px">Own</p><app-nav data-rd="5"></app-nav></body>`;
const DESIGN = {
  frames: ["A", "B"].map((name, i) => ({ path: `Home/${name}.html`, x: i * 620, y: 0, w: 500, h: 400, html: true, body: DESIGNED(name) })),
  files: () => ({
    "design/look.css": LOOK, "design/parts.js": PARTS,
    "design/base.css": ":root{--accent:rgb(79,70,229);--ink:rgb(17,24,39)}",
  }),
};
const DRAWING = `<!doctype html><style>html,body{margin:0;overflow:hidden}body>svg{display:block}</style><svg data-rd="0" xmlns="http://www.w3.org/2000/svg" width="400" height="300" viewBox="0 0 800 600"><rect data-rd="1" x="100" y="100" width="200" height="100" fill="red"/><g data-rd="2" transform="translate(400 300)"><path data-rd="3" d="M0 0h100v100h-100z"/></g><text data-rd="4" x="40" y="500" font-size="40">Label</text></svg>`;

const SLIDE = (name) => `<!doctype html><style>body{margin:0;font:40px sans-serif;height:1080px;position:relative}</style>
<body data-rd="0"><h1 data-rd="1" style="position:absolute;left:100px;top:100px;margin:0;width:800px;height:120px">${name}</h1>
<div data-rd="2" style="position:absolute;left:1000px;top:600px;width:400px;height:200px;background:#cde"></div>
<button data-rd="3" onclick="this.textContent++" style="position:absolute;left:200px;top:900px;width:100px;height:60px">0</button>
<input data-rd="4" style="position:absolute;left:400px;top:900px;width:200px;height:60px">
<a data-rd="5" href="Two.html" style="position:absolute;left:700px;top:890px;width:100px;height:60px">Two</a></body>`;
const SLIDES = ["One", "Two"].map((name) => ({ path: `${name}.html`, x: 0, y: 0, w: 1920, h: 1080, html: true, body: SLIDE(name) }));

// Each frame in a process of its own, as WebKit may do too.
const browser = await chromium.launch({ args: ["--site-per-process"] });
const open = async (frames = [
  { path: "Home.html", x: 0, y: 0, w: 500, h: 400, html: true, body: HOME },
  { path: "Second.html", x: 620, y: 0, w: 500, h: 400, html: true, body: HOME.replace("Hello", "Second") },
  { path: "Icon.svg", x: 0, y: 520, w: 400, h: 300, html: false, body: DRAWING },
], drawn = true, files = {}, as) => {
  // A deck shows one of its frames, and `held` is one that does not answer yet.
  let on = frames[0].path, held = null, free = null;
  const page = await browser.newPage({ viewport: { width: 1200, height: 900 } });
  const said = [];
  const failed = [];
  page.on("pageerror", (error) => failed.push(error));
  page.on("console", (message) => message.type() === "error" && failed.push(message.text()));
  await page.exposeFunction("tellApp", (text) => {
    const [kind, body] = [text.slice(0, text.indexOf("\n")), text.slice(text.indexOf("\n") + 1)];
    if (kind === "board") said.push(JSON.parse(body));
  });
  await page.addInitScript(() => {
    window.webkit = { messageHandlers: { rushPage: { postMessage: (text) => top === window && window.tellApp(text) } } };
  });
  if (!drawn) await page.addInitScript(() => { window.requestAnimationFrame = () => 0; });
  await page.addInitScript({ content: source("board.js") });
  await page.addInitScript({ content: source("frame.js") });
  const bodies = new Map(frames.map((frame, i) => [`f${i}.test`, frame]));
  await page.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.host === "board.test") return route.fulfill({ contentType: "text/html", body: source("board.html") });
    const frame = bodies.get(url.host), path = decodeURIComponent(url.pathname.slice(1));
    if (frame && path === held) await new Promise((then) => { free = then; });
    if (frame && path === frame.path) return route.fulfill({ contentType: "text/html", body: frame.body });
    return files[path] === undefined ? route.fulfill({ status: 404, body: "" })
      : route.fulfill({ contentType: path.endsWith(".css") ? "text/css" : "text/javascript", body: files[path] });
  });
  await page.goto("http://board.test/");
  const sync = (more = {}) => page.evaluate((message) => board.sync(message), {
    frames: frames.map((f, i) => ({
      path: f.path, name: f.path, x: f.x, y: f.y, w: f.w, h: f.h, html: f.html, note: f.note ?? null,
      rev: f.rev ?? 1, look: f.look ?? f.rev ?? 1, url: `http://f${i}.test/${f.path}?r=${f.rev ?? 1}`,
    })).filter((f) => !as || f.path === on), as, ...more,
  });
  const heard = async (kind, test = () => true) => {
    for (let i = 0; i < 100; i++) {
      const at = said.findIndex((one) => one.said === kind && test(one));
      if (at >= 0) return said.splice(0, at + 1).at(-1);
      await page.waitForTimeout(20);
    }
    throw new Error(`never said ${kind}; said ${JSON.stringify(said).slice(0, 800)}`);
  };
  const view = () => page.evaluate(() => {
    const m = new DOMMatrix(getComputedStyle(document.getElementById("world")).transform);
    return { x: m.e, y: m.f, z: m.a };
  });
  // The place on screen of a point in a frame.
  const spot = async (path, x, y) => {
    const f = frames.find((one) => one.path === path), v = await view();
    return [v.x + (f.x + x) * v.z, v.y + (f.y + y) * v.z];
  };
  const click = async (path, x, y, options) => page.mouse.click(...await spot(path, x, y), options);
  const drag = async (from, to, held) => {
    if (held) await page.keyboard.down(held);
    await page.mouse.move(...from);
    await page.mouse.down();
    await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 4 });
    await page.mouse.move(...to, { steps: 4 });
    await page.waitForTimeout(60);
    await page.mouse.up();
    if (held) await page.keyboard.up(held);
  };
  const inside = (path) => page.frames().filter((f) => f.url().includes(`/${path}`)).at(-1);
  const close = async () => { await page.close(); assert.deepEqual(failed, []); };
  await sync({ fit: true });
  await heard("shown");
  await page.waitForTimeout(40);
  said.length = 0;
  const show = (path) => { on = path; };
  const hold = (path) => { held = path; if (!path && free) free(); };
  return { show, hold, page, frames, bodies, said, sync, heard, view, spot, click, drag, inside, close };
};

const tests = {
  async "frames run, and one cannot pass for the app's script"() {
    const b = await open();
    assert.equal(await b.inside("Home.html").evaluate(() => document.querySelector("h1").innerText), "Hello\nthere");
    assert.deepEqual(await b.inside("Home.html").evaluate(() => window.seen), []);
    await b.click("Home.html", 400, 380);
    assert.deepEqual((await b.heard("select")).frames, ["Home.html"]);
    await b.close();
  },
  async "a window behind another, which draws nothing, still runs its frames"() {
    const b = await open(undefined, false);
    await b.page.evaluate(() => board.zoom({ to: 0.5 }));
    assert.equal((await b.heard("view", (v) => v.z === 0.5)).z, 0.5);
    await b.page.waitForFunction(() =>
      [...document.querySelectorAll("iframe")].filter((f) => f.style.visibility === "").length === 3);
    await b.close();
  },
  async "wheel pans, pinch zooms about the pointer"() {
    const b = await open();
    const before = await b.view();
    await b.page.mouse.move(300, 300);
    await b.page.mouse.wheel(30, 50);
    const panned = await b.heard("view", (v) => Math.abs(v.y - (before.y - 50)) < 0.01);
    assert.ok(Math.abs(panned.x - (before.x - 30)) < 0.01);
    const held = [(300 - panned.x) / panned.z, (300 - panned.y) / panned.z];
    await b.page.keyboard.down("Control");
    await b.page.mouse.wheel(0, -40);
    await b.page.keyboard.up("Control");
    const zoomed = await b.heard("view", (v) => v.z !== panned.z);
    assert.ok(zoomed.z > panned.z);
    assert.ok(Math.abs((300 - zoomed.x) / zoomed.z - held[0]) < 0.01);
    assert.ok(Math.abs((300 - zoomed.y) / zoomed.z - held[1]) < 0.01);
    await b.page.evaluate(() => board.zoom({ to: 1 }));
    assert.equal((await b.heard("view", (v) => v.z === 1)).z, 1);
    await b.close();
  },
  async "a frame is dragged, snaps to its neighbour, and Escape puts it back"() {
    const b = await open();
    const { z } = await b.view();
    await b.drag(await b.spot("Second.html", 250, 390), await b.spot("Second.html", 290, 394));
    const { places } = await b.heard("place");
    // 4 below the neighbour's top is close enough to line up with it.
    assert.equal(places[0].y, 0);
    assert.ok(Math.abs(places[0].x - 660) <= 6 / z + 1, String(places[0].x));
    const from = await b.spot("Home.html", 480, 390);
    await b.page.mouse.move(...from);
    await b.page.mouse.down();
    await b.page.mouse.move(from[0] + 80, from[1] + 90, { steps: 5 });
    await b.page.keyboard.press("Escape");
    await b.page.mouse.up();
    assert.equal(await b.page.evaluate(() => document.querySelector(".frame").style.left), "0px");
    assert.equal(b.said.some((one) => one.said === "place"), false);
    await b.close();
  },
  async "several frames are swept up, moved together and copied"() {
    const b = await open();
    const v = await b.view();
    await b.drag([v.x - 20, v.y - 40], await b.spot("Second.html", 100, 100));
    const swept = await b.heard("select", (one) => one.frames.length === 2);
    assert.deepEqual(swept.frames, ["Home.html", "Second.html"]);
    await b.drag(await b.spot("Home.html", 450, 390), await b.spot("Home.html", 450, 460), "Alt");
    const { places } = await b.heard("copy");
    assert.deepEqual(places.map((p) => p.path), ["Home.html", "Second.html"]);
    assert.equal(places[0].y, places[1].y);
    assert.equal(await b.page.evaluate(() => document.querySelector(".frame").style.top), "0px");
    await b.page.keyboard.down("Shift");
    await b.click("Icon.svg", 390, 290);
    await b.page.keyboard.up("Shift");
    assert.equal((await b.heard("select")).frames.length, 3);
    await b.page.keyboard.press("Backspace");
    assert.equal((await b.heard("command")).name, "delete");
    await b.close();
  },
  async "a frame's edge changes the size of its screen"() {
    const b = await open();
    await b.click("Home.html", 480, 390);
    await b.drag(await b.spot("Home.html", 500, 200), await b.spot("Home.html", 400, 200));
    const { places: [place] } = await b.heard("place");
    assert.ok(place.sized && place.w < 410 && place.w > 390 && place.h === 400, JSON.stringify(place));
    assert.ok(Math.abs(await b.inside("Home.html").evaluate(() => innerWidth) - place.w) <= 1);
    await b.close();
  },
  async "a click inside the picked frame picks an element and its fields change it"() {
    const b = await open();
    await b.click("Home.html", 480, 390);
    await b.heard("select");
    await b.click("Home.html", 60, 40);
    const { info, path } = await b.heard("select", (one) => one.info);
    assert.equal(path, "Home.html");
    assert.deepEqual([info.node, info.tag, info.text, info.chain], [1, "h1", "Hello\nthere", [1]]);
    await b.page.evaluate(() => board.set({ path: "Home.html", node: 1, fields: { color: "#ff0000", padding: "8px", width: 200, bogus: "1" } }));
    const edit = await b.heard("edit");
    assert.deepEqual(edit.changes, [{ node: 1, style: { color: "#ff0000", padding: "8px", width: "184px" }, attrs: {} }]);
    assert.equal(edit.rev, 1);
    assert.deepEqual((await b.heard("refused")).fields, ["bogus"]);
    const now = await b.heard("select");
    assert.equal(now.info.style.color, "rgb(255, 0, 0)");
    assert.equal(now.info.box[2], 200);
    await b.page.evaluate(() => board.set({ path: "Home.html", node: 1, fields: { text: "One\nTwo" } }));
    assert.deepEqual((await b.heard("edit")).changes[0].text, { was: "Hello\nthere", now: "One\nTwo", pre: false });
    await b.page.keyboard.press("Escape");
    assert.equal((await b.heard("select", (one) => !one.info)).frames[0], "Home.html");
    await b.close();
  },
  async "text is written in place, a stretch beside other elements too"() {
    const b = await open();
    await b.click("Home.html", 60, 40, { clickCount: 2 });
    await b.page.waitForTimeout(80);
    await b.page.keyboard.type("Xin chào");
    await b.page.keyboard.press("Enter");
    await b.page.keyboard.type("bạn");
    await b.page.keyboard.press("Escape");
    const whole = await b.heard("edit");
    assert.deepEqual(whole.changes[0].text, { run: null, was: "Hello\nthere", now: "Xin chào\nbạn", pre: false });
    await b.click("Home.html", 45, 120, { clickCount: 2 });
    await b.page.waitForTimeout(80);
    await b.page.keyboard.type("Keep");
    await b.click("Icon.svg", 390, 290);
    const run = await b.heard("edit");
    assert.equal(run.changes[0].node, 3);
    assert.equal(run.changes[0].text.run, 0);
    assert.equal(run.changes[0].text.was.trim(), "Save");
    assert.equal(run.changes[0].text.now.trim(), "Keep");
    assert.equal(await b.inside("Home.html").evaluate(() => document.querySelector("p").textContent), "Keep all now");
    // A look without a change writes nothing.
    b.said.length = 0;
    await b.click("Home.html", 60, 40, { clickCount: 2 });
    await b.page.waitForTimeout(80);
    await b.page.keyboard.press("Escape");
    await b.page.waitForTimeout(80);
    assert.equal(b.said.some((one) => one.said === "edit"), false);
    assert.equal(await b.inside("Home.html").evaluate(() => String(getSelection())), "");
    await b.close();
  },
  async "a frame picked in the list comes into sight, no nearer than it was"() {
    const b = await open();
    await b.page.evaluate(() => board.zoom({ to: 0.5 }));
    await b.page.mouse.move(300, 300);
    await b.page.mouse.wheel(4000, 0);
    const away = await b.heard("view", (v) => v.x < -3000);
    await b.page.evaluate(() => board.select({ frames: ["Second.html"], reveal: true }));
    const near = await b.heard("view", (v) => v.x !== away.x);
    assert.equal(near.z, 0.5);
    assert.equal(near.y, away.y);
    assert.equal(Math.round(near.x + 620 * near.z), 48);
    await b.page.evaluate(() => { board.zoom({ to: 4 }); board.select({ frames: ["Icon.svg"], reveal: true }); });
    const whole = await b.view();
    assert.ok(whole.y + 520 * whole.z >= 0 && whole.y + 820 * whole.z <= 900, "shown whole when it does not fit");
    await b.close();
  },
  async "a placed element moves and stretches, one in line changes its place"() {
    const b = await open();
    await b.click("Home.html", 480, 390);
    await b.click("Home.html", 250, 220);
    await b.heard("select", (one) => one.info?.node === 5);
    await b.drag(await b.spot("Home.html", 250, 220), await b.spot("Home.html", 280, 240));
    const [moved] = (await b.heard("edit")).changes;
    assert.ok(Math.abs(parseFloat(moved.style.left) - 230) <= 1 && Math.abs(parseFloat(moved.style.top) - 220) <= 1, JSON.stringify(moved));
    await b.heard("select", (one) => one.info?.node === 5);
    await b.drag(await b.spot("Home.html", 330, 270), await b.spot("Home.html", 360, 290));
    const [sized] = (await b.heard("edit")).changes;
    assert.ok(Math.abs(parseFloat(sized.style.width) - 130) <= 2 && Math.abs(parseFloat(sized.style.height) - 70) <= 2, JSON.stringify(sized));
    await b.click("Home.html", 100, 315);
    await b.heard("select", (one) => one.info?.node === 7);
    await b.drag(await b.spot("Home.html", 100, 315), await b.spot("Home.html", 100, 388));
    assert.deepEqual((await b.heard("edit")).order, { node: 7, beside: 9, after: true });
    assert.equal(await b.inside("Home.html").evaluate(() => document.querySelector("ul").textContent), "bca");
    await b.close();
  },
  async "a drawing's shapes change in their own units"() {
    const b = await open();
    await b.click("Icon.svg", 390, 10);
    await b.click("Icon.svg", 100, 75);
    const { info } = await b.heard("select", (one) => one.info?.node === 1);
    assert.deepEqual(info.box.map(Math.round), [50, 50, 100, 50]);
    await b.page.evaluate(() => board.set({ path: "Icon.svg", node: 1, fields: { x: 60, fill: "#00ff00" } }));
    assert.deepEqual((await b.heard("edit")).changes[0].attrs, { x: "120", y: "100", fill: "#00ff00" });
    await b.click("Icon.svg", 225, 175);
    await b.heard("select", (one) => one.info?.node === 3);
    await b.drag(await b.spot("Icon.svg", 225, 175), await b.spot("Icon.svg", 245, 175));
    const [moved] = (await b.heard("edit")).changes;
    assert.match(moved.attrs.transform, /^translate\((39|40|41)(\.\d)? -?0?(\.\d)?\)$/);
    await b.click("Icon.svg", 40, 243, { clickCount: 2 });
    await b.page.waitForTimeout(80);
    await b.page.keyboard.type("Nhãn");
    await b.page.keyboard.press("Enter");
    const [text] = (await b.heard("edit")).changes;
    assert.deepEqual([text.node, text.text.was, text.text.now], [4, "Label", "Nhãn"]);
    assert.equal(await b.inside("Icon.svg").evaluate(() => document.querySelector("text").textContent), "Nhãn");
    await b.close();
  },
  async "a changed file loads again in place, with the same element picked"() {
    const b = await open();
    await b.click("Home.html", 480, 390);
    await b.click("Home.html", 60, 40);
    await b.heard("select", (one) => one.info);
    b.frames[0].body = HOME.replace("Hello", "Changed");
    b.frames[0].rev = 2;
    await b.sync();
    const again = await b.heard("select", (one) => one.info?.text.startsWith("Changed"));
    assert.equal(again.info.node, 1);
    assert.equal(await b.page.evaluate(() => document.querySelectorAll("iframe").length), 3);
    await b.page.evaluate(() => board.select({ frames: ["Second.html"], node: 5 }));
    assert.equal((await b.heard("select", (one) => one.path === "Second.html")).info.node, 5);
    await b.close();
  },
  async "a double click while the frame loads again writes in the new one"() {
    const b = await open();
    await b.click("Home.html", 60, 40);
    await b.page.waitForTimeout(400);
    b.bodies.get("f0.test").body = HOME.replace("Hello", "Welcome");
    b.frames[0].rev = 2;
    const at = await b.spot("Home.html", 60, 40);
    // The new frame takes a while, so both clicks land in the old one.
    let go;
    const held = new Promise((then) => { go = then; });
    await b.page.route("http://f0.test/**", async (route) => { await held; await route.fallback(); });
    await b.sync();
    await b.page.mouse.dblclick(...at);
    await b.page.waitForTimeout(100);
    go();
    await b.page.waitForFunction(() => document.querySelector(".frame.open"));
    await b.page.waitForTimeout(100);
    await b.page.keyboard.press("ControlOrMeta+a");
    await b.page.keyboard.type("Goodbye");
    await b.page.keyboard.press("Escape");
    const edit = await b.heard("edit");
    assert.equal(edit.rev, 2);
    assert.match(edit.changes[0].text.was, /Welcome/);
    assert.equal(edit.changes[0].text.now, "Goodbye");
    await b.close();
  },
  async "a frame changed while someone writes in it waits until they are done"() {
    const b = await open();
    await b.click("Home.html", 60, 40);
    await b.page.mouse.dblclick(...await b.spot("Home.html", 60, 40));
    await b.page.waitForFunction(() => document.querySelector(".frame.open"));
    await b.page.waitForTimeout(100);
    await b.page.keyboard.press("ControlOrMeta+a");
    await b.page.keyboard.type("Good");
    b.bodies.get("f0.test").body = HOME.replace("Hello", "Welcome");
    b.frames[0].rev = 2;
    await b.sync();
    await b.heard("loaded");
    await b.page.waitForTimeout(100);
    await b.page.keyboard.type("bye");
    await b.page.keyboard.press("Escape");
    const edit = await b.heard("edit");
    assert.equal(edit.rev, 1);
    assert.equal(edit.changes[0].text.now, "Goodbye");
    await b.page.waitForFunction(() => document.querySelectorAll(".frame:first-child iframe").length === 1);
    await b.page.waitForTimeout(50);
    assert.match(await b.inside("Home.html").evaluate(() => document.querySelector("h1").innerText), /Welcome/);
    await b.close();
  },
  async "a drag ends where the pointer was, though the board never hears the button come up"() {
    const b = await open();
    const at = await b.spot("Home.html", 250, 225);
    await b.page.mouse.click(...at);
    await b.page.mouse.click(...at);
    await b.heard("select", (s) => s.info);
    await b.page.evaluate(() => addEventListener("pointerup", (event) => event.stopImmediatePropagation(), true));
    await b.page.mouse.move(...at);
    await b.page.mouse.down();
    await b.page.mouse.move(at[0] + 40, at[1] + 20, { steps: 4 });
    await b.page.mouse.up();
    await b.page.mouse.move(at[0] + 300, at[1] + 300);
    const { z } = await b.view();
    const { changes: [{ style }] } = await b.heard("edit");
    assert.ok(Math.abs(parseFloat(style.left) - (200 + 40 / z)) < 1, style.left);
    assert.ok(Math.abs(parseFloat(style.top) - (200 + 20 / z)) < 1, style.top);
    await b.close();
  },
  async "a frame in use follows its links to the other frames"() {
    const b = await open();
    await b.page.evaluate(() => board.use(true));
    await b.click("Home.html", 360, 20);
    assert.deepEqual((await b.heard("select")).frames, ["Second.html"]);
    await b.page.keyboard.press("Escape");
    assert.equal((await b.heard("command")).name, "stop-using");
    await b.close();
  },
  async "a frame that never ends is known by name and the others wait"() {
    const b = await open([
      { path: "A.html", x: 0, y: 0, w: 300, h: 300, html: true, body: "<p data-rd=1>a" },
      { path: "Big.html", x: 400, y: 0, w: 300, h: 300, html: true, note: "Too large", body: "" },
    ]);
    b.frames.push({ path: "C.html", x: 800, y: 0, w: 300, h: 300, html: true, body: "<p data-rd=1>c" });
    b.bodies.set("f2.test", b.frames[2]);
    await b.sync();
    assert.equal((await b.heard("loading")).path, "C.html");
    assert.equal((await b.heard("loaded")).path, "C.html");
    assert.equal(await b.page.evaluate(() => document.querySelector(".note").textContent), "Too large");
    assert.equal(b.page.frames().some((f) => f.url().includes("Big")), false);
    await b.close();
  },
  async "far out over many frames the board shows their pictures"() {
    const many = Array.from({ length: 16 }, (_, i) => ({
      path: `S${i}.html`, x: (i % 4) * 1560, y: Math.floor(i / 4) * 1020, w: 1440, h: 900, html: true, body: `<p data-rd=1>${i}`,
    }));
    const b = await open(many);
    await b.sync();
    const running = () => b.page.evaluate(() => [...document.querySelectorAll("iframe")].filter((f) => f.style.display !== "none").length);
    assert.equal(await running(), 0);
    const dot = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
    await b.page.evaluate((url) => { for (let i = 0; i < 16; i++) board.picture({ path: `S${i}.html`, look: 1, url }); }, dot);
    await b.page.waitForFunction(() => document.querySelectorAll("img").length === 16);
    await b.page.evaluate(() => board.zoom({ to: 1 }));
    await b.heard("loaded");
    await b.page.waitForTimeout(200);
    const live = await running();
    assert.ok(live >= 1 && live <= 6, String(live));
    await b.close();
  },
  async "a shared stylesheet that changed shows in the running frames, without a flash"() {
    const files = DESIGN.files();
    const b = await open(DESIGN.frames, true, files);
    await b.click("Home/A.html", 480, 390);
    await b.click("Home/A.html", 100, 220);
    const { info } = await b.heard("select", (one) => one.info?.node === 3);
    assert.equal(info.style["background-color"], "rgb(79, 70, 229)");
    assert.deepEqual([info.names, info.classes], [{ "background-color": "accent" }, ["button", "big"]]);
    const watch = (name) => b.inside(name).evaluate(() => {
      window.started = "once";
      window.sizes = new Set();
      const look = () => {
        window.sizes.add(getComputedStyle(document.querySelector("button")).borderTopLeftRadius);
        requestAnimationFrame(look);
      };
      look();
    });
    await watch("A.html");
    await watch("B.html");
    files["design/look.css"] = LOOK.replace("var(--accent)", "rgb(255, 0, 0)").replace("8px", "20px");
    await b.page.evaluate(() => board.restyle({ paths: ["Home/A.html", "Home/B.html"], file: "design/look.css", n: 1 }));
    const now = await b.heard("select", (one) => one.info?.node === 3);
    assert.equal(now.info.style["background-color"], "rgb(255, 0, 0)");
    assert.deepEqual(now.info.names, {});
    for (const name of ["A.html", "B.html"]) {
      await b.inside(name).waitForFunction(() => window.sizes.size > 1);
      assert.deepEqual(await b.inside(name).evaluate(() => [window.started, [...window.sizes],
        document.querySelectorAll("link").length]), ["once", ["8px", "20px"], 1]);
    }
    await b.close();
  },
  async "a color's name is that of the declaration that wins"() {
    const b = await open(DESIGN.frames, true, DESIGN.files());
    const names = async (node) => {
      await b.page.evaluate((node) => board.select({ frames: ["Home/A.html"], node }), node);
      return (await b.heard("select", (one) => one.info?.node === node)).info.names;
    };
    assert.deepEqual(await names(2), { color: "ink" });
    assert.deepEqual(await names(4), {});
    await b.page.evaluate(() => board.set({ path: "Home/A.html", node: 4, fields: { color: "var(--accent)" } }));
    assert.deepEqual((await b.heard("edit")).changes[0].style, { color: "var(--accent)" });
    const { info } = await b.heard("select", (one) => one.info?.node === 4);
    assert.deepEqual([info.names, info.style.color], [{ color: "accent" }, "rgb(79, 70, 229)"]);
    await b.close();
  },
  async "text takes another of the design's styles, and lets go of its own"() {
    const b = await open(DESIGN.frames, true, DESIGN.files());
    await b.page.evaluate(() => board.select({ frames: ["Home/A.html"], node: 2 }));
    await b.heard("select", (one) => one.info?.node === 2);
    const wear = (style, clear) => b.page.evaluate(([style, clear]) =>
      board.set({ path: "Home/A.html", node: 2, wear: { style, among: ["title", "note"], clear } }), [style, clear]);
    await wear("note", ["font-size", "font-weight"]);
    const [change] = (await b.heard("edit")).changes;
    assert.deepEqual(change, { node: 2, style: { "font-weight": null }, attrs: {}, classes: { add: "note", drop: ["title"] } });
    const { info } = await b.heard("select", (one) => one.info?.node === 2);
    assert.deepEqual([info.style["font-size"], info.classes], ["12px", ["note"]]);
    await wear(null, []);
    assert.deepEqual((await b.heard("edit")).changes[0].classes, { add: null, drop: ["note"] });
    assert.equal(await b.inside("A.html").evaluate(() => document.querySelector("h1").hasAttribute("class")), false);
    await b.close();
  },
  async "a deck shows one slide, which stays until the next has loaded"() {
    const b = await open(SLIDES, true, {}, "stage");
    const { z, x } = await b.view();
    assert.ok(Math.abs(z - (1200 - 64) / 1920) < 0.001, "as large as the stage lets it be");
    assert.ok(Math.abs(x - 32) < 0.01);
    assert.equal(await b.page.evaluate(() => document.querySelectorAll(".label, .ring").length), 0);
    b.show("Two.html");
    b.hold("Two.html");
    await b.sync();
    await b.page.waitForTimeout(80);
    const boxes = () => b.page.evaluate(() => [...document.querySelectorAll(".frame")]
      .map((box) => [box.querySelector("iframe").src.match(/(\w+)\.html/)[1], Number(box.style.zIndex) > 100]));
    assert.deepEqual((await boxes()).sort(), [["One", true], ["Two", false]]);
    b.hold(null);
    await b.heard("loaded", (one) => one.path === "Two.html");
    await b.page.waitForFunction(() => document.querySelectorAll(".frame").length === 1);
    assert.deepEqual(await boxes(), [["Two", false]]);
    await b.page.setViewportSize({ width: 900, height: 900 });
    await b.heard("view", (v) => Math.abs(v.z - (900 - 64) / 1920) < 0.001);
    // Zoomed in, the slide moves within the stage and the next one is seen as near.
    await b.page.evaluate(() => board.zoom({ to: 2 }));
    await b.page.mouse.move(300, 300);
    await b.page.mouse.wheel(-9000, 0);
    assert.equal((await b.heard("view", (v) => v.x === 32)).z, 2);
    b.show("One.html");
    await b.sync();
    await b.heard("loaded");
    assert.equal((await b.view()).z, 2);
    await b.close();
  },
  async "on a slide one click picks an element, and a drag takes it along"() {
    const b = await open(SLIDES, true, {}, "stage");
    await b.click("One.html", 200, 160);
    const { info, frames } = await b.heard("select", (one) => one.info);
    assert.deepEqual([info.tag, frames], ["h1", ["One.html"]]);
    await b.drag(await b.spot("One.html", 1050, 650), await b.spot("One.html", 1150, 650));
    const moved = await b.heard("edit");
    assert.equal(moved.changes[0].node, 2);
    const left = parseFloat(moved.changes[0].style.left);
    assert.ok(Math.abs(left - 1100) < 3, String(left));
    // Beside everything the slide itself stays picked.
    await b.page.mouse.click(600, 880);
    assert.deepEqual(await b.heard("select", (one) => !one.info), { said: "select", frames: ["One.html"], path: null, info: null });
    await b.page.keyboard.press("Backspace");
    await b.page.keyboard.press("ArrowDown");
    assert.equal((await b.heard("command")).name, "next");
    await b.page.keyboard.press("ArrowLeft");
    assert.equal((await b.heard("command")).name, "previous");
    await b.page.keyboard.press("Meta+a");
    await b.page.keyboard.press("Escape");
    assert.equal(b.said.some((one) => one.said === "select"), false);
    await b.close();
  },
  async "in the show keys and clicks turn the slides, but for what a slide uses itself"() {
    const b = await open(SLIDES, true, {}, "show");
    const { x, y, z } = await b.view();
    assert.deepEqual([x, z], [0, 1200 / 1920]);
    assert.equal(y, Math.round((900 - 675) / 2));
    const said = async (name) => assert.equal((await b.heard("command")).name, name);
    for (const [key, name] of [["ArrowRight", "next"], ["Space", "next"], ["Shift+Space", "previous"], ["PageUp", "previous"], ["End", "last"], ["Escape", "end"]]) {
      await b.page.keyboard.press(key);
      await said(name);
    }
    await b.page.mouse.click(600, 20);
    await said("next");
    await b.click("One.html", 1800, 1000);
    await said("next");
    // Now the slide has the keys.
    await b.page.keyboard.press("ArrowLeft");
    await said("previous");
    await b.click("One.html", 250, 910);
    await b.page.keyboard.press("Space");
    await b.click("One.html", 450, 910);
    await b.page.keyboard.type("a b");
    await b.page.waitForTimeout(80);
    assert.deepEqual(b.said.filter((one) => one.said === "command"), []);
    assert.equal(await b.inside("One.html").evaluate(() => document.querySelector("button").textContent), "2");
    await b.page.keyboard.press("Escape");
    await said("end");
    await b.page.mouse.wheel(0, 500);
    await b.click("One.html", 720, 910);
    assert.equal((await b.heard("open")).path, "Two.html");
    assert.equal(b.said.some((one) => one.said === "command" || one.said === "view"), false);
    await b.close();
  },
  async "a slide of the show that hangs is not called alive, though the board is"() {
    const b = await open(SLIDES, true, {}, "show");
    const ping = () => b.page.evaluate(() => { board.ping(); });
    await ping();
    await b.heard("alive");
    await b.inside("One.html").evaluate(() => {
      setTimeout(() => { for (const end = Date.now() + 1500; Date.now() < end;); });
    });
    await b.page.waitForTimeout(100);
    await ping();
    await b.page.waitForTimeout(400);
    assert.deepEqual(b.said.map((one) => one.said), []);
    b.show("Two.html");
    await b.sync();
    await b.heard("loaded");
    await b.page.waitForTimeout(150);
    b.said.length = 0;
    await ping();
    await b.heard("alive");
    await b.close();
  },
  async "a slide lies on whole pixels, so nothing shows along its edges"() {
    for (const as of ["show", "stage"]) {
      const b = await open(SLIDES, true, {}, as);
      for (const [width, height] of [[1470, 956], [1366, 768], [1001, 777]]) {
        await b.page.setViewportSize({ width, height });
        await b.page.waitForTimeout(200);
        const { x, y, right, bottom } = await b.page.evaluate(() =>
          document.querySelector(".frame").getBoundingClientRect().toJSON());
        for (const edge of [x, y, right, bottom]) assert.ok(Math.abs(edge - Math.round(edge)) < 0.01, String(edge));
        if (as === "show") assert.ok(Math.max(right - x - width, bottom - y - height) >= -1 && right <= width && bottom <= height);
      }
      await b.close();
    }
  },
  async "an element of a component is picked where it was clicked, and found again there"() {
    const files = DESIGN.files();
    const b = await open(DESIGN.frames, true, files);
    await b.click("Home/A.html", 480, 390);
    await b.click("Home/A.html", 55, 140);
    const { info } = await b.heard("select", (one) => one.info);
    assert.deepEqual([info.node, info.nth, info.part, info.text], [1000002, 1, "app-nav", "Plan"]);
    assert.ok(info.box[1] >= 130, "the second nav's");
    await b.page.evaluate(() => board.set({ path: "Home/A.html", node: 1000002, fields: { text: "Plans" } }));
    assert.equal((await b.heard("edit")).changes[0].node, 1000002);
    assert.deepEqual(await b.inside("A.html").evaluate(() => [...document.querySelectorAll("nav")].map((nav) => nav.textContent)),
      ["HomePlan", "HomePlans"]);
    files["design/parts.js"] = PARTS.replace("Plan", "Plans");
    b.frames.forEach((frame) => { frame.rev = 2; });
    await b.sync();
    const again = await b.heard("select", (one) => one.info?.text === "Plans" && one.info.nth === 1);
    assert.ok(again.info.box[1] >= 130, "the second nav's");
    await b.page.waitForTimeout(400);
    assert.equal(await b.inside("B.html").evaluate(() => document.querySelector("nav").textContent), "HomePlans");
    b.frames.forEach((frame) => { delete frame.rev; });
    await b.close();
  },
};

let failures = 0;
await Promise.all(Object.entries(tests).filter(([name]) => !only || name.includes(only)).map(async ([name, test]) => {
  try {
    await test();
    console.log(`ok   ${name}`);
  } catch (error) {
    failures++;
    console.log(`FAIL ${name}\n${error.stack}`);
  }
}));
await browser.close();
process.exitCode = failures ? 1 : 0;
