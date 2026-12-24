// Drives the scripts of an export in Chromium: which words of a slide become text (words.js),
// where a document is cut into pages (paper.js), and what a page that is one file does on its own
// (alone.js, page.js). Run: node tests/export/run.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const source = (name) => readFileSync(new URL(`../../src/web_page/${name}`, import.meta.url), "utf8");
const only = process.argv[2];
const browser = await chromium.launch();

const open = async (html, width, height) => {
  const page = await browser.newPage({ viewport: { width, height } });
  const failed = [];
  page.on("pageerror", (error) => failed.push(error.message));
  await page.route("**/*", (route) => route.fulfill(route.request().url() === "http://page.test/Plans/plan.html"
    ? { contentType: "text/html", body: html } : { status: 404, body: "" }));
  await page.goto("http://page.test/Plans/plan.html");
  return { page, failed };
};
const run = (page, script) => page.evaluate(`(async () => {${script}\n})()`).then(JSON.parse);

const slide = async (body, style = "") => {
  const { page, failed } = await open(`<!doctype html><meta charset="utf-8">
<style>body{margin:0;width:800px;height:450px;position:relative;font:20px/30px Arial}h1,p,ul{margin:0}${style}</style>${body}`, 800, 450);
  const words = await run(page, source("words.js"));
  const text = words.map((box) => box.paragraphs.map((one) => one.runs.map((run) => run.br ? "/" : run.text).join("")).join("|"));
  // Whether there is anything but the ground at a place.
  const drawn = async (x, y, width, height) => {
    const png = (await page.screenshot({ clip: { x, y, width, height } })).toString("base64");
    return page.evaluate(async (png) => {
      const picture = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
      const pen = new OffscreenCanvas(picture.width, picture.height).getContext("2d");
      pen.drawImage(picture, 0, 0);
      const { data } = pen.getImageData(0, 0, picture.width, picture.height);
      return data.some((part, i) => part !== data[i % 4]);
    }, png);
  };
  return { words, text, drawn, end: async () => { assert.deepEqual(failed, []); await page.close(); } };
};

const tests = {
  // Failure cases: the words stay in the picture under their own text; the lines of a wrapped
  // text end elsewhere; a list is many boxes; a link or a bold word loses its look.
  async "the words of a slide are text, and gone from its picture"() {
    const { words, text, drawn, end } = await slide(`<h1 style="position:absolute;left:40px;top:30px;font-size:40px;line-height:50px">Kế hoạch</h1>
<p style="position:absolute;left:40px;top:120px;width:300px">Một dòng dài <b>rất đậm</b> phải xuống dòng ở <a href="https://a.b/">đây</a></p>
<ul style="position:absolute;left:40px;top:260px;padding-left:30px"><li>Một</li><li style="color:rgb(255,0,0)">Hai</li></ul>
<p style="position:absolute;left:500px;top:40px;width:200px;text-align:center;text-transform:uppercase">giữa</p>`);
    assert.deepEqual(text, ["Kế hoạch", "Một dòng dài rất đậm phải xuống dòng ở đây", "Một|Hai", "GIỮA"]);
    const [title, long, list, middle] = words;
    assert.ok(title.title && !long.title);
    assert.ok(Math.abs(title.x - 40) < 1 && Math.abs(title.y - 32) < 4, `${title.x}, ${title.y}`);
    assert.ok(long.wraps && long.w < 330 && !title.wraps, `${long.w}`);
    const [, bold, , link] = long.paragraphs[0].runs;
    assert.deepEqual([bold.bold, link.link, title.paragraphs[0].runs[0].size], [true, "https://a.b/", 40]);
    assert.deepEqual(list.paragraphs.map((one) => one.mark.sign), ["•", "•"]);
    assert.equal(list.paragraphs[1].runs[0].color, "ff0000");
    assert.ok(list.x > 40 && list.hang > 5, `${list.x}, ${list.hang}`);
    assert.equal(middle.align, "center");
    assert.equal(await drawn(0, 0, 800, 450), false);
    await end();
  },

  // Failure case: words PowerPoint would lay out in another way are in neither, or in both.
  async "what cannot be text stays in the picture"() {
    const { text, drawn, end } = await slide(`<p style="position:absolute;left:40px;top:40px;transform:rotate(20deg)">Nghiêng</p>
<p style="position:absolute;left:240px;top:40px;background:linear-gradient(red,blue);-webkit-background-clip:text;color:transparent">Chuyển màu</p>
<p style="position:absolute;left:440px;top:40px;writing-mode:vertical-rl">Dọc</p>
<p style="position:absolute;left:40px;top:240px">Bị che</p><div style="position:absolute;left:30px;top:230px;width:200px;height:50px;background:#fff"></div>
<p style="position:absolute;left:440px;top:240px;visibility:hidden">Ẩn</p>
<svg style="position:absolute;left:600px;top:240px" width="100" height="40"><text x="0" y="20" fill="teal">Vẽ</text></svg>`);
    assert.deepEqual(text, ["Vẽ"]);
    for (const [x, y] of [[40, 30], [240, 40], [440, 40]]) assert.ok(await drawn(x, y, 100, 60), `at ${x}`);
    assert.equal(await drawn(600, 240, 100, 40), false);
    await end();
  },

  // Failure cases: a line, a row or a picture is cut through; a heading ends a page; some of the
  // document is on no page; lines whose letters touch are each on a page of their own.
  async "a document is cut between its lines"() {
    const text = (n) => `<p>${"Một câu của văn bản này. ".repeat(n)}</p>`;
    const rows = Array.from({ length: 30 }, (_, i) => `<tr><td>${i}</td><td>${"ô ".repeat(i % 7 * 20)}</td></tr>`).join("");
    const { page, failed } = await open(`<!doctype html><meta charset="utf-8"><style>${readFileSync(new URL("../../src/models/export/paper/paper.css", import.meta.url), "utf8")}</style>
<h1>A</h1>${text(40)}${text(90)}<h2>B</h2>${text(60)}<table>${rows}</table><h2>C</h2>${text(200)}<div style="line-height:1">${text(150)}</div><p><img src="gone.png" alt="Ảnh"></p>
<blockquote><p>[!NOTE]\nNhớ</p></blockquote><details><summary>Thêm</summary>${text(5)}</details>`, 451, 700);
    const cuts = await run(page, source("paper.js").replace('"%HEIGHT%"', "698"));
    assert.ok(cuts.length > 3, `${cuts.length} pages`);
    const said = await page.evaluate((cuts) => {
      const wrong = [];
      const onOne = (what, { top, bottom }) => {
        // Letters touch the edges of their room nowhere.
        if (!cuts.some(([from, high]) => top >= from - 2 && bottom <= from + high + 2)) wrong.push(what);
      };
      const range = document.createRange();
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) {
        if (!walker.currentNode.data.trim()) continue;
        range.selectNodeContents(walker.currentNode);
        for (const line of range.getClientRects()) if (line.width > 1) onOne(walker.currentNode.data.slice(0, 20), line);
      }
      for (const row of document.querySelectorAll("tr")) onOne(`row ${row.rowIndex}`, row.getBoundingClientRect());
      for (const heading of document.querySelectorAll("h2")) {
        const { top } = heading.getBoundingClientRect(), next = heading.nextElementSibling.getBoundingClientRect().top;
        if (!cuts.some(([from, high]) => top >= from - 1 && next + 16 <= from + high)) wrong.push(`${heading.textContent} alone`);
      }
      return { wrong, note: document.querySelector("blockquote").innerText, picture: document.images.length };
    }, cuts);
    assert.deepEqual(said, { wrong: [], note: "Note\n\nNhớ", picture: 0 });
    assert.ok(cuts.every(([, high], i) => high <= 698 && (high > 400 || i === cuts.length - 1)), JSON.stringify(cuts));
    assert.deepEqual(failed, []);
    await page.close();
  },

  // Failure cases: a script finds none of the files that came with it; what the page keeps is
  // gone at the next visit; what works only in RushDino hangs.
  async "a page that is one file runs on its own"() {
    const pixel = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="7" height="7"/>');
    const given = {
      files: { "../data/a b.json": "data:application/json,[1,2]", "dot.svg": pixel },
      root: "../", kept: { done: "1" }, name: "page-1",
    };
    const start = source("alone.js").replace('"%GIVEN%"', JSON.stringify(given));
    const { page, failed } = await open(`<!doctype html><meta charset="utf-8"><script>${start}\n${source("page.js")}\ndelete window.webkit;</script>
<body><div id="box"></div><a id="other" href="other.md">Other</a>`, 800, 600);
    const seen = await page.evaluate(async () => {
      const read = async (address) => {
        const answer = await fetch(address);
        return answer.ok ? answer.json() : answer.status;
      };
      const made = new Image();
      made.src = "./dot.svg";
      box.innerHTML = '<img src="dot.svg"><i style="background:url(dot.svg)"></i>';
      await made.decode();
      await new Promise((done) => setTimeout(done, 100));
      const asked = await rush.call("mail__send", {}).catch((error) => error.message);
      const kept = [localStorage.getItem("done"), localStorage.length];
      localStorage.setItem("done", "2");
      return {
        files: [await read("../data/a%20b.json"), await read("/data/a b.json"), await read("gone.json")],
        made: made.naturalWidth, put: box.querySelector("img").naturalWidth,
        ground: getComputedStyle(box.querySelector("i")).backgroundImage.startsWith('url("data:'),
        asked, kept, webkit: typeof webkit,
      };
    });
    assert.deepEqual(seen, {
      files: [[1, 2], [1, 2], 404], made: 7, put: 7, ground: true,
      asked: "This works only in RushDino", kept: ["1", 1], webkit: "undefined",
    });
    await page.waitForTimeout(700);
    await page.click("#other");
    assert.equal(page.url(), "http://page.test/Plans/plan.html");
    await page.reload();
    assert.equal(await page.evaluate(() => localStorage.getItem("done")), "2");
    assert.deepEqual(failed, []);
    await page.close();
  },
};

let bad = 0;
for (const [name, test] of Object.entries(tests)) {
  if (only && !name.includes(only)) continue;
  try {
    await test();
    console.log(`ok   ${name}`);
  } catch (error) {
    bad += 1;
    console.log(`FAIL ${name}\n${error.stack}`);
  }
}
await browser.close();
process.exit(bad ? 1 : 0);
