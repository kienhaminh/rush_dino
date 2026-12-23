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
const letter = (body) => `<html><head><style>body{font-size:12;}table{border-collapse:collapse;}</style></head><style>
.s1.s1.s1 {overflow:hidden; position:relative; width:432; padding-left:90; padding-right:90; min-height:844;}
.s9.s9.s9 {border-style:solid;border-width:thin;border-color:#cc3333;}
</style><body><div class="s1">${body}</div></body></html>`;
const cell = (text, face = "") => `<td class="${face}"><div style="max-width:113px;"><p>${text}</p></div></td>`;
const SHEET = `<html><head><style>td{white-space:pre}table{border-collapse:collapse;table-layout:fixed}.s0.s0.s0 {font-family:Calibri;font-size:11px;}</style></head>
<body><div><table style="width:2120;"><tr>${"<td class=\"s0\">1</td>".repeat(40)}</tr></table><img class="s6"></div></body></html>`;

const browser = await chromium.launch();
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
  const at = () => said.findLast((one) => one.said === "at");
  assert.equal(await style("html", "visibility"), "visible");
  return { page, said, run, settle, box, style, at, end: async () => { assert.deepEqual(failed, []); await page.close(); } };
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
    const { box, at, run, end } = await open(deck(5), { kind: "deck" }, { width: 1500, height: 800 });
    const first = await box(".slide");
    near(first.y, 32);
    near(first.width / first.height, 959 / 540, .02);
    near(first.height, 800 - 32 - 72);
    near(first.x + first.width / 2, 750);
    assert.deepEqual(at(), { said: "at", page: 0, pages: 5 });
    await run("office.go(3)");
    assert.equal(at().page, 3);
    near((await box(".slide", 3)).y, 32);
    await run("office.move('right')");
    assert.equal(at().page, 4);
    await run("office.go(99)");
    assert.equal(at().page, 4);
    await run("office.move('home')");
    assert.equal(at().page, 0);
    await end();
  },
  // Failure case: the team chat opens beside slide 3 and the user is at slide 5.
  async "another width or zoom keeps the slide that is read"() {
    const { page, box, at, run, settle, end } = await open(deck(12), { kind: "deck" });
    await run("office.go(6)");
    await page.setViewportSize({ width: 860, height: 800 });
    await settle();
    assert.equal(at().page, 6);
    near((await box(".slide", 6)).width, 860 - 64);
    await run("office.zoom(2)");
    assert.equal(at().page, 6);
    const large = await box(".slide", 6);
    near(large.width, 2 * (860 - 64), 3);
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
  // Failure cases: Word's plain table shows no lines, a layout table shows some, columns shrink
  // to their words, and a table with lines of its own loses their color.
  async "a table has the lines and columns the file gives it"() {
    const row = (face) => `<tr>${cell("a", face)}${cell("bốn chữ ở đây", face)}</tr>`;
    const tables = `<table>${row("")}</table><table>${row("")}</table><table>${row("s9")}</table>`;
    const { style, box, end } = await open(letter(tables), { kind: "letter", lined: [false, true, true] });
    assert.equal(await style("td", "borderTopStyle", 0), "none");
    assert.equal(await style("td", "borderTopStyle", 2), "solid");
    assert.equal(await style("td", "borderTopColor", 4), "rgb(204, 51, 51)");
    near((await box("td", 2)).width, 113 * 4 / 3, 3);
    near((await box("td", 3)).width, 113 * 4 / 3, 3);
    await end();
    // What the app counted differently is left as it is.
    const other = await open(letter(tables), { kind: "letter", lined: [true] });
    assert.equal(await other.style("td", "borderTopStyle", 0), "none");
    await other.end();
  },
  async "a letter is paper of its own size, narrower only in a narrow window"() {
    const { page, box, style, settle, end } = await open(letter("<p><span>Thư</span></p>"), { kind: "letter", font: "Aptos\"}", size: 11 });
    const paper = await box(".rush-paper");
    near(paper.width, 612 * 4 / 3);
    near(paper.x + paper.width / 2, 600);
    assert.equal(await style(".rush-paper", "backgroundColor"), "rgb(255, 255, 255)");
    assert.match(await style("span", "fontFamily"), /^"?Aptos}"?, "Helvetica Neue"/);
    assert.equal(await style("body", "fontSize"), "11px");
    await page.setViewportSize({ width: 500, height: 800 });
    await settle();
    near((await box(".rush-paper")).width, 500 - 64);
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
    const { page, box, style, end } = await open(SHEET, { kind: "workbook" });
    near((await box("table")).width, 2120 * 4 / 3, 3);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth) >= 2120 * 4 / 3 + 64);
    assert.equal(await style("img", "display"), "none");
    assert.match(await style("td", "fontFamily"), /^Calibri, "Rush Narrow"/);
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
