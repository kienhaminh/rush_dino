// Drives what a page of My Space gets (src/web_page/page.js, acts.js) in Chromium, with a
// stand-in for the app that keeps its data and answers it. Run: node tests/page/run.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const source = (name) => readFileSync(new URL(`../../src/web_page/${name}`, import.meta.url), "utf8");
const only = process.argv[2];
const browser = await chromium.launch();

const open = async (html, { data = {}, answer = () => "" } = {}) => {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  const asked = [], acts = [], failed = [], reads = [];
  page.on("pageerror", (error) => failed.push(error.message));
  await page.exposeFunction("askApp", async (text) => {
    const what = JSON.parse(text);
    asked.push(what);
    try {
      return { said: await answer(what) };
    } catch (error) {
      return { failed: error.message };
    }
  });
  await page.exposeFunction("tellApp", (text) => acts.push(JSON.parse(text.slice(text.indexOf("\n") + 1))));
  await page.addInitScript(() => {
    window.webkit = { messageHandlers: {
      rush: { postMessage: async (text) => {
        const { said, failed } = await window.askApp(text);
        if (failed) throw new Error(failed);
        return said;
      } },
      rushPage: { postMessage: (text) => void window.tellApp(text) },
    } };
  });
  await page.addInitScript({ content: source("acts.js") });
  await page.addInitScript({ content: source("page.js") });
  await page.route("**/*", (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/.data") {
      reads.push(1);
      return route.fulfill({ contentType: "application/json", body: JSON.stringify(data) });
    }
    return pathname === "/Plans/plan.html"
      ? route.fulfill({ contentType: "text/html", body: `<!doctype html><meta charset="utf-8">${html}` })
      : route.fulfill({ status: 404, body: "" });
  });
  await page.goto("http://page.test/Plans/plan.html");
  const saved = () => asked.filter((one) => one.do === "save").map((one) => one.changes);
  const tell = (kind, detail) => page.evaluate(([kind, detail]) =>
    document.dispatchEvent(new CustomEvent(kind, { detail: JSON.stringify(detail) })), [kind, detail]);
  const until = async (what, test) => {
    for (let i = 0; i < 100; i++) {
      if (await test()) return;
      await page.waitForTimeout(20);
    }
    throw new Error(`never: ${what}`);
  };
  const end = async () => {
    assert.deepEqual(failed, []);
    await page.close();
  };
  return { page, asked, acts, failed, reads, data, saved, tell, until, end };
};

const tests = {
  // Failure cases: each word typed is a message of its own; a key named like a method hides it;
  // a removed value comes back; a page that keeps nothing waits for its data.
  async "a page keeps and reads values as in any browser"() {
    const { page, saved, reads, end } = await open("<p>Plan</p>", { data: { theme: "dark", "2": "two" } });
    assert.equal(reads.length, 0);
    const seen = await page.evaluate(() => {
      const before = [localStorage.length, localStorage.getItem("theme"), localStorage.theme, localStorage.getItem("no"), localStorage.no];
      localStorage.setItem("tasks", JSON.stringify([{ done: true }]));
      localStorage.count = 3;
      localStorage.setItem("getItem", "mine");
      localStorage.setItem("theme", "dark");
      delete localStorage.theme;
      localStorage.removeItem("gone");
      return {
        before, keys: Object.keys(localStorage).sort(), count: localStorage.count, own: localStorage.getItem("getItem"),
        has: ["tasks" in localStorage, "theme" in localStorage], is: localStorage instanceof Storage,
        text: JSON.stringify(localStorage), key: localStorage.key(99), named: String(localStorage),
      };
    });
    assert.deepEqual(seen.before, [2, "dark", "dark", null, undefined]);
    assert.deepEqual(seen.keys, ["2", "count", "getItem", "tasks"]);
    assert.deepEqual([seen.count, seen.own, seen.is, seen.key, seen.named], ["3", "mine", true, null, "[object Storage]"]);
    assert.deepEqual(seen.has, [true, false]);
    assert.deepEqual(JSON.parse(seen.text).tasks, '[{"done":true}]');
    assert.deepEqual(saved(), [{ tasks: '[{"done":true}]', count: "3", getItem: "mine", theme: null }]);
    assert.equal(reads.length, 1);
    await page.evaluate(() => localStorage.clear());
    assert.deepEqual(saved()[1], { 2: null, count: null, getItem: null, tasks: null });
    await end();
  },
  // Failure cases: a page fills the file until no bot can read it, or the value that did not fit
  // is half kept.
  async "a page that keeps too much hears it"() {
    const { page, saved, end } = await open("<p>Plan</p>");
    const name = await page.evaluate(() => {
      localStorage.big = "ệ".repeat(300_000);
      try {
        localStorage.more = "x".repeat(200_000);
      } catch (error) {
        return [error.name, localStorage.getItem("more")];
      }
    });
    assert.deepEqual(name, ["QuotaExceededError", null]);
    assert.deepEqual(Object.keys(saved()[0]), ["big"]);
    await page.evaluate(() => { localStorage.big = "small"; localStorage.more = "x".repeat(200_000); });
    await end();
  },
  // Failure cases: a bot's change never shows, comes twice, or undoes what the user just did.
  async "a change from elsewhere reaches a page that listens"() {
    const { page, tell, until, end } = await open(`<script>window.heard = [];
      addEventListener("storage", (e) => heard.push([e.key, e.oldValue, e.newValue, e.storageArea === localStorage]));
      localStorage.mine = "1";</script>`, { data: { a: "old" } });
    await tell("rush-data", { a: "new", b: null, mine: "1" });
    await until("the event", () => page.evaluate(() => heard.length > 0));
    assert.deepEqual(await page.evaluate(() => [heard, localStorage.a]), [[["a", "old", "new", true]], "new"]);
    await end();
  },
  // Failure cases: the page starts again while the user types and their words are gone, or it
  // never does.
  async "a page that does not listen starts again once the user is done typing"() {
    const { page, data, tell, until, end } = await open(`<input><button>b</button><p></p>
      <script>document.querySelector("p").textContent = localStorage.a</script>`, { data: { a: "old" } });
    await page.focus("input");
    await page.keyboard.type("half");
    data.a = "new";
    await tell("rush-data", { a: "new" });
    await page.waitForTimeout(100);
    assert.equal(await page.inputValue("input"), "half");
    await page.focus("button");
    await until("the new data", async () => await page.textContent("p").catch(() => "") === "new");
    await page.evaluate(() => { window.before = true; });
    await tell("rush-again", null);
    await until("the page again", () => page.evaluate(() => !window.before).catch(() => false));
    await end();
  },
  async "a page calls a tool and asks the bot"() {
    const { page, asked, end } = await open("<p>Plan</p>", { answer: (what) => {
      if (what.tool === "mail__gone") throw new Error("No connected service has the tool mail__gone.");
      if (what.do === "call") return what.tool === "mail__list" ? '[{"from":"Lan"}]' : "two lines\nof text";
      return what.question.includes("JSON") ? '```json\n{"n": 3}\n```' : "Ba việc.";
    } });
    const seen = await page.evaluate(async () => [
      await rush.call("mail__list", { max: 5 }), await rush.call("notes__read"),
      await rush.ask("Có mấy việc?"), await rush.ask("Có mấy việc?", { json: true }),
      await rush.call("mail__gone").catch((error) => error.message),
    ]);
    assert.deepEqual(seen, [[{ from: "Lan" }], "two lines\nof text", "Ba việc.", { n: 3 }, "No connected service has the tool mail__gone."]);
    assert.deepEqual(asked.slice(0, 2), [
      { do: "call", tool: "mail__list", input: { max: 5 } }, { do: "call", tool: "notes__read", input: {} },
    ]);
    await end();
  },
  // Failure cases: a script's own click counts as the user's; the reviewer does not see to whom
  // the mail goes; a password leaves the page.
  async "the app hears what the user clicked and what stood around it"() {
    const { page, acts, end } = await open(`<h1>${"Tuần này ".repeat(400)}</h1><form onsubmit="return false">
      <h2>Gửi báo cáo</h2><label>Gửi tới <input name="to" value="lan@x.example"></label>
      <input type="password" name="code" value="hush"><label><input type="checkbox" checked> Kèm số liệu</label>
      <select aria-label="Kỳ"><option>Tuần</option><option selected>Tháng</option></select>
      <ul><li><input type="checkbox" checked><span>Doanh thu</span></li></ul>
      <button><b>Gửi ngay</b></button></form>`);
    await page.evaluate(() => document.querySelector("button").click());
    await page.waitForTimeout(50);
    assert.deepEqual(acts, []);
    await page.click("b");
    assert.equal(acts.length, 1);
    assert.equal(acts[0].control, "Gửi ngay");
    for (const part of ["Gửi báo cáo", "Gửi tới: lan@x.example", "Kèm số liệu: on", "Kỳ: Tháng", "Doanh thu: on"]) {
      assert.ok(acts[0].around.includes(part), `${part} in ${acts[0].around}`);
    }
    assert.ok(!/hush|Tuần này/.test(acts[0].around), acts[0].around);
    await page.focus("[name=code]");
    await page.keyboard.press("a");
    assert.equal(acts.length, 1);
    await page.keyboard.press("Enter");
    assert.equal(acts[1].control, "code");
    assert.ok(acts.every((act) => !JSON.stringify(act).includes("hush")));
    await end();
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
