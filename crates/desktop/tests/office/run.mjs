// Drives the page of an Office file (src/web_page/office.js) in Chromium, on markup as macOS's
// converters write it. Run: node tests/office/run.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const script = readFileSync(new URL("../../src/web_page/office.js", import.meta.url), "utf8");
const only = process.argv[2];

const SLIDE = `<div class="slide" style="top:0; left:0;"><div class="s0"></div>
<div style="position:absolute; top:60; left:60; width:600; height:100;"><p class="s3"><span class="s4"><span class="s6">ế </span><span class="s5">ho</span><span class="s6">ạ</span><span class="s7">ch</span><span class="s6">ộ</span></span></p><p class="s3"><span class="s6">ờ</span></p></div></div>`;
const deck = (slides) => `<html><head><meta charset="utf-8"><style>div.slide{position:relative;overflow:hidden;margin-top:5px}
div.slide{margin-left:8px;margin-right:8px}body{background:#ACB2BB}</style><style>div.slide{width:959;height:540;}</style></head><body><style>
.s0.s0.s0 {background-color:#ffffff; top:0; left:0; width:959; height:540; position:absolute;}
.s3.s3.s3 {font-family:"Calibri"; font-size:44;}
.s5.s5.s5 {font-family:"Arial";}
.s6.s6.s6 {font-family:"";}
.s7.s7.s7 {font-family:"Times New Roman";}
</style>${SLIDE.repeat(slides)}</body></html>`;
const letter = (body) => `<html><head><style>body{font-size:12;}table{border-collapse:collapse;font-size:12;}</style></head><style>
.s1.s1.s1 {overflow:hidden; position:relative; width:432; padding-left:90; padding-right:90; min-height:844;}
.s9.s9.s9 {border-style:solid;border-width:thin;border-color:#cc3333;}
</style><body><div class="s1">${body}</div></body></html>`;
const cell = (text, face = "", after = 10) =>
  `<td class="${face}"><div style="max-width:113px;"><p style="margin:0 0 ${after}px">${text}</p></div></td>`;
const SHEET = `<html><head><style>td{white-space:pre}table{border-collapse:collapse;table-layout:fixed}.s0.s0.s0 {font-family:Calibri;font-size:11px;}</style></head>
<body><div><table style="width:2120;"><tr>${"<td class=\"s0\">1</td>".repeat(40)}</tr></table><img class="s6"></div></body></html>`;

// With its scroll bars in view, as on a Mac with a mouse.
const browser = await chromium.launch({ ignoreDefaultArgs: ["--hide-scrollbars"] });
const open = async (text, note, size = { width: 1200, height: 800 }) => {
  const page = await browser.newPage({ viewport: size });
  const said = [];
  const failed = [];
  page.on("pageerror", (error) => failed.push(error));
  await page.exposeFunction("tellApp", (what) => said.push(JSON.parse(what.replace(/^board\n/, ""))));
  await page.addInitScript(() => {
    window.webkit = { messageHandlers: { rushPage: { postMessage: (what) => window.tellApp(what) } } };
  });
  await page.addInitScript({ content: script });
  const content = JSON.stringify({ zoom: 1, ...note }).replaceAll("&", "&amp;").replaceAll('"', "&quot;");
  await page.route("**/*", (route) => route.fulfill({
    contentType: "text/html; charset=utf-8",
    body: `<meta name="rushdino" content="${content}"><style>html{visibility:hidden;background:#eee}</style>${text}`,
  }));
  await page.goto("http://office.test/Preview.html");
  const settle = () => page.evaluate(() => new Promise((done) =>
    requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 30)))));
  await settle();
  const run = async (what) => { await page.evaluate(what); await settle(); };
  const box = (selector, at = 0) => page.evaluate(([selector, at]) => {
    const { x, y, width, height } = document.querySelectorAll(selector)[at].getBoundingClientRect();
    return { x, y, width, height };
  }, [selector, at]);
  const style = (selector, name, at = 0) => page.evaluate(([selector, name, at]) =>
    getComputedStyle(document.querySelectorAll(selector)[at])[name], [selector, name, at]);
  const room = () => page.evaluate(() => {
    const { clientWidth, scrollWidth } = document.documentElement;
    return { width: clientWidth, over: scrollWidth - clientWidth };
  });
  const at = () => said.findLast((one) => one.said === "at");
  assert.equal(await style("html", "visibility"), "visible");
  return { page, said, run, settle, box, style, room, at, end: async () => { assert.deepEqual(failed, []); await page.close(); } };
};
const near = (a, b, by = 1.5) => assert.ok(Math.abs(a - b) <= by, `${a} is not ${b}`);

const tests = {
  // Failure case: every "ế" and "ộ" on a slide shows in another font than its word.
  async "a letter without a font takes that of the letters beside it"() {
    const { style, end } = await open(deck(1), { kind: "deck" });
    const fonts = [];
    for (let i = 0; i < 4; i++) fonts.push(await style(".s6", "fontFamily", i));
    assert.match(fonts[0], /^Arial/);
    assert.match(fonts[1], /^Arial/);
    assert.match(fonts[2], /^"Times New Roman"/);
    assert.match(fonts[3], /^Calibri, "Rush Narrow", "Helvetica Neue"/, "alone, that of its line");
    await end();
  },
  // Failure cases: a slide is cut off or lies under the dock; the number in the dock is off.
  async "a slide fits between the header and the dock, and the number follows"() {
    const { box, at, run, room, end } = await open(deck(5), { kind: "deck" }, { width: 1500, height: 800 });
    const first = await box(".slide");
    near(first.y, 32);
    near(first.width / first.height, 959 / 540, .02);
    near(first.height, 800 - 32 - 72);
    near(first.x + first.width / 2, (await room()).width / 2);
    assert.deepEqual(at(), { said: "at", page: 0, pages: 5 });
    await run("office.go(3)");
    assert.equal(at().page, 3);
    near((await box(".slide", 3)).y, 32);
    await run("office.move('right')");
    assert.equal(at().page, 4);
    await run("office.go(0)");
    await run("office.move('right'); office.move('right')");
    assert.equal(at().page, 2, "two quick keys are two slides");
    await run("office.go(99)");
    assert.equal(at().page, 4);
    await run("office.move('home')");
    assert.equal(at().page, 0);
    await end();
  },
  // Failure cases: the team chat opens beside slide 3 and the user is at slide 5; the slides are
  // a little wider than the window and it scrolls sideways.
  async "another width or zoom keeps the slide that is read"() {
    const { page, box, at, run, room, settle, end } = await open(deck(12), { kind: "deck" });
    await run("office.go(6)");
    await page.setViewportSize({ width: 860, height: 800 });
    await settle();
    assert.equal(at().page, 6);
    const { width, over } = await room();
    assert.ok(width < 860, "the scroll bar is in view");
    assert.equal(over, 0);
    near((await box(".slide", 6)).width, width - 64);
    await run("office.zoom(2)");
    assert.equal(at().page, 6);
    const large = await box(".slide", 6);
    near(large.width, 2 * (width - 64), 3);
    near(large.x + large.width / 2, width / 2, 3);
    await run("scrollTo(-9999, scrollY)");
    near((await box(".slide", 6)).x, 32, 2);
    await run("office.zoom(1)");
    assert.equal(at().page, 6);
    await end();
  },
  async "command and plus zooms, as it does in the app"() {
    const { page, said, end } = await open(deck(2), { kind: "deck" });
    for (const key of ["Meta+=", "Meta+-", "Meta+0", "-"]) await page.keyboard.press(key);
    assert.deepEqual(said.filter((one) => one.said === "zoom").map((one) => one.by), [1, -1, 0]);
    await end();
  },
  // Failure cases: Word's plain table shows no lines or rows too tall, a layout table shows some,
  // columns shrink to their words, a table with lines of its own loses their color, and a room
  // the user set goes.
  async "a table has the lines and columns the file gives it"() {
    const row = (face) => `<tr>${cell("a", face)}${cell("bốn chữ ở đây", face, 4)}</tr>`;
    const tables = `<table>${row("")}</table><table>${row("")}</table><table>${row("s9")}</table>`;
    const { style, box, end } = await open(letter(tables), { kind: "letter", size: 11, after: 10, tables: [{ lined: false }, { lined: true, after: 0 }, { lined: true, after: 2 }] });
    assert.equal(await style("td", "borderTopStyle", 0), "none");
    assert.equal(await style("td", "borderTopStyle", 2), "solid");
    assert.equal(await style("td", "borderTopColor", 4), "rgb(204, 51, 51)");
    near((await box("td", 2)).width, 113 * 4 / 3, 3);
    near((await box("td", 3)).width, 113 * 4 / 3, 3);
    const rooms = [];
    for (let i = 0; i < 6; i++) rooms.push(await style("td p", "marginBottom", i));
    assert.deepEqual(rooms, ["10px", "4px", "0px", "4px", "2px", "4px"]);
    assert.equal(await style("td", "fontSize"), "11px", "a cell is written as the letter is");
    await end();
    // What the app counted differently is left as it is.
    const other = await open(letter(tables), { kind: "letter", tables: [{ lined: true }] });
    assert.equal(await other.style("td", "borderTopStyle", 0), "none");
    await other.end();
  },
  async "a letter is paper of its own size, narrower only in a narrow window"() {
    const { page, box, style, room, settle, end } = await open(letter("<p><span>Thư</span></p>"), { kind: "letter", font: "Aptos\"}", size: 11 });
    const paper = await box(".rush-paper");
    near(paper.width, 612 * 4 / 3);
    near(paper.x + paper.width / 2, (await room()).width / 2);
    assert.equal(await style(".rush-paper", "backgroundColor"), "rgb(255, 255, 255)");
    assert.match(await style("span", "fontFamily"), /^"?Aptos}"?, "Helvetica Neue"/);
    assert.equal(await style("body", "fontSize"), "11px");
    await page.setViewportSize({ width: 500, height: 800 });
    await settle();
    near((await box(".rush-paper")).width, (await room()).width - 64);
    await end();
  },
  // Failure cases: a list has no marks or has them twice, every level stands at one indent, and
  // a second line starts under the mark.
  async "a list has the marks and indents the file gives it"() {
    const words = "chữ ".repeat(60);
    const list = `<style>.p {margin:0 0 10px 36px; text-indent:0} .b {font-weight:bold}</style><p class="p">Trước</p>
      <div class="p"><span class="b">${words}</span></div><div class="p"><span>Hai</span></div>
      <div class="p"><span>• </span><span>Ba</span></div><div class="p"><span>2. </span><span>Bốn</span></div>
      <div class="p"><span>7. </span><span>Năm</span></div><table><tr><td><div style="max-width:90px"><p>Ô</p></div></td></tr></table>`;
    const item = (mark, left, first, close) => ({ mark, left, first, close });
    const items = [item("1.", 36, -18, true), item("a)", 72, -18), item("▪", 36, -18), item("2.", 0, 0), item("3.", 36, -18)];
    const { page, style, end } = await open(letter(list), { kind: "letter", items });
    const text = await page.evaluate(() => [...document.querySelectorAll("div.p")].map((line) => line.textContent.slice(0, 6).trim()));
    assert.deepEqual(text, ["1. chữ", "a) Hai", "▪ Ba", "2. Bốn", "7. Năm"]);
    assert.equal(await style("div.p", "marginBottom", 0), "0px");
    assert.equal(await style("div.p", "marginBottom", 1), "10px");
    assert.equal(await style("div.p > span", "fontWeight", 0), "700");
    const [mark, first, second, deeper] = await page.evaluate(() => {
      const [line, next] = document.querySelectorAll("div.p");
      const left = (rect) => rect.x;
      return [line.children[0].getBoundingClientRect(), ...[...line.children[1].getClientRects()].slice(0, 2),
        next.children[1].getBoundingClientRect()].map(left);
    });
    near(second, first);
    near(first - mark, 18 * 4 / 3);
    near(deeper - first, 36 * 4 / 3);
    await end();
    // Lists the app counted otherwise are left as they are.
    const other = await open(letter(list), { kind: "letter", items: items.slice(1) });
    assert.equal(await other.page.evaluate(() => document.querySelectorAll("div.p")[1].textContent), "Hai");
    await other.end();
    // One whose mark is there gets the room its indent leaves for it.
    const old = `<div class="q" style="margin-left:18; text-indent:-18"><span>• </span><span>${words}</span></div>`;
    const older = await open(letter(old), { kind: "letter" });
    const lefts = await older.page.evaluate(() =>
      [...document.querySelector(".q").children[1].getClientRects()].slice(0, 2).map((rect) => rect.x));
    near(lefts[0], lefts[1]);
    await older.end();
  },
  // Failure case: the marks of "ế" stand beside it, as Apple's own Times sets them.
  async "Apple's Times gives way to the one that sets every letter right"() {
    const { style, end } = await open(letter(`<style>.a.a.a {font-family:"Times"} .b.b.b {font-family:Helvetica}
      .c.c.c {font-family:"Times New Roman"}</style><p class="a">ế</p><p class="b">ế</p><p class="c">ế</p>`), { kind: "letter" });
    assert.match(await style(".a", "fontFamily"), /^"Times New Roman", Times, /);
    assert.match(await style(".b", "fontFamily"), /^Helvetica, "Helvetica Neue", /);
    assert.match(await style(".c", "fontFamily"), /^"Times New Roman", "Times New Roman", serif/);
    await end();
  },
  async "text without pages gets paper"() {
    const { box, page, end } = await open("<html><body><p class=\"p1\">Một</p><p class=\"p1\">Hai</p></body></html>", { kind: "letter" });
    near((await box(".rush-paper")).width, 612 * 4 / 3);
    assert.equal(await page.evaluate(() => document.querySelector(".rush-paper").innerText.replace(/\s+/g, " ")), "Một Hai");
    await end();
  },
  // Failure case: a wide sheet is squeezed to the window, or its far columns can't be reached.
  async "a sheet keeps its size and scrolls sideways"() {
    const { page, box, run, room, style, end } = await open(SHEET, { kind: "workbook" });
    near((await box("table")).width, 2120 * 4 / 3, 3);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth) >= 2120 * 4 / 3 + 64);
    assert.equal(await style("img", "display"), "none");
    assert.match(await style("td", "fontFamily"), /^Calibri, "Rush Narrow"/);
    // It grows from its first column, or around the one that is read.
    await run("office.zoom(1.5)");
    near((await box("table")).x, 32);
    await run("scrollTo(1500, 0)");
    const { width } = await room();
    const middle = async () => { const { x, width: all } = await box("table"); return (width / 2 - x) / all; };
    const before = await middle();
    await run("office.zoom(1)");
    near(await middle(), before, .02);
    await end();
  },
  async "a picture that is not there leaves its room and says so"() {
    const picture = `<p><img style="width:200px;height:90px" class="s5"><img style="width:20px;height:20px"></p>`;
    const { page, box, end } = await open(letter(picture), { kind: "letter" });
    near((await box(".rush-gone")).width, 200 * 4 / 3);
    near((await box(".rush-gone")).height, 90 * 4 / 3);
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll(".rush-gone")].map((one) => one.textContent)),
      ["Picture not shown", ""]);
    await end();
  },
};

let failures = 0;
await Promise.all(Object.entries(tests).filter(([name]) => !only || name.includes(only)).map(async ([name, test]) => {
  try {
    await test();
    console.log(`ok   ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`FAIL ${name}\n${error.stack}`);
  }
}));
await browser.close();
process.exit(failures ? 1 : 0);
