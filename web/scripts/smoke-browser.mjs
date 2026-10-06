import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";

const base = process.argv[2];
const output = resolve(process.argv[3] ?? "../dist/web-smoke/manual");
if (!base)
  throw new Error(
    "Usage: node scripts/smoke-browser.mjs <gateway-url> <evidence-dir>",
  );
await mkdir(output, { recursive: true });
const temporary = await mkdtemp(join(tmpdir(), "rushdino-web-chrome-"));
const listener = createServer();
await new Promise((resolveListen) =>
  listener.listen(0, "127.0.0.1", resolveListen),
);
const port = listener.address().port;
await new Promise((resolveClose) => listener.close(resolveClose));
const browser = spawn(
  process.env.CHROME ??
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  [
    "--headless=new",
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${temporary}`,
    "--no-first-run",
    "--no-default-browser-check",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
let socket;
let failureEvidence;
const pause = (milliseconds) =>
  new Promise((done) => setTimeout(done, milliseconds));
const results = [];
const exceptions = [];
try {
  let target;
  for (let i = 0; i < 100 && !target; i++) {
    try {
      target = (
        await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
      ).find((item) => item.type === "page");
    } catch {
      await pause(100);
    }
  }
  if (!target) throw new Error("Chrome did not start");
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((done, reject) => {
    socket.addEventListener("open", done, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  let sequence = 0;
  const pending = new Map();
  socket.addEventListener("message", (event) => {
    const frame = JSON.parse(event.data);
    if (frame.method === "Runtime.exceptionThrown")
      exceptions.push(frame.params.exceptionDetails.text);
    if (!frame.id) return;
    const entry = pending.get(frame.id);
    if (!entry) return;
    pending.delete(frame.id);
    clearTimeout(entry.timer);
    frame.error
      ? entry.reject(new Error(frame.error.message))
      : entry.resolve(frame.result);
  });
  const send = (method, params = {}) =>
    new Promise((resolveSend, reject) => {
      const id = ++sequence;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`${method} timed out`));
      }, 30000);
      pending.set(id, { resolve: resolveSend, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  const evaluate = async (expression) => {
    const result = await send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (result.exceptionDetails)
      throw new Error(
        result.exceptionDetails.exception?.description ??
          result.exceptionDetails.text,
      );
    return result.result.value;
  };
  const wait = async (expression, label, timeout = 20000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await pause(150);
    }
    throw new Error(`Timed out: ${label}`);
  };
  const click = async (label) => {
    const clicked = await evaluate(
      `(() => { const button = [...document.querySelectorAll('button')].find(node => node.textContent.trim() === ${JSON.stringify(label)} && node.checkVisibility() && !node.disabled); button?.click(); return !!button; })()`,
    );
    assert.ok(clicked, `Visible enabled button: ${label}`);
  };
  const input = async (selector, value) => {
    assert.ok(
      await evaluate(
        `(() => { const node = document.querySelector(${JSON.stringify(selector)}); if (!node) return false; const prototype = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : node instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype, 'value').set.call(node, ${JSON.stringify(value)}); node.dispatchEvent(new Event(node instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true })); return true; })()`,
      ),
      `Field exists: ${selector}`,
    );
  };
  const route = async (path, selector) => {
    await evaluate(`location.hash = ${JSON.stringify(path)}`);
    await wait(`!!document.querySelector(${JSON.stringify(selector)})`, path);
  };
  const screenshot = async (name) => {
    let result;
    try {
      result = await send("Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: false,
      });
    } catch (error) {
      if (error.message !== "Page.captureScreenshot timed out") throw error;
      process.stdout.write(
        `Screenshot ${name}: retrying Chrome capture after timeout\n`,
      );
      result = await send("Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: false,
      });
    }
    await writeFile(
      join(output, `${name}.png`),
      Buffer.from(result.data, "base64"),
    );
  };
  failureEvidence = async () => {
    await screenshot("failure");
    await writeFile(
      join(output, "failure-dom.txt"),
      await evaluate("document.body.innerText"),
    );
  };
  const pass = (contract) => {
    results.push({ contract, status: "passed" });
    process.stdout.write(`PASS ${contract}\n`);
  };
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.navigate", { url: base });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message Main"]')`,
    "Main composer",
  );
  await screenshot("chat-empty-light");
  await input('select[aria-label="Provider"]', "benchmark");
  await input('textarea[aria-label="Message Main"]', "web-smoke-chat");
  await click("Send");
  await wait(
    `document.querySelector('.transcript').textContent.includes('Local web smoke reply.')`,
    "chat result",
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('.transcript')?.textContent.includes('web-smoke-chat') && document.querySelector('.transcript')?.textContent.includes('Local web smoke reply.')`,
    "durable transcript after reload",
  );
  pass("Chat admits a real run and reload restores persisted transcript");

  await input('select[aria-label="Provider"]', "benchmark");
  await input('textarea[aria-label="Message Main"]', "web-smoke-question");
  await click("Send");
  await wait(`!!document.querySelector('.question-form')`, "agent question");
  await input('.question-form input[name="answer"]', "browser smoke answer");
  await click("Submit");
  await wait(
    `document.querySelector('.transcript').textContent.includes('Smoke answer received.')`,
    "question resumed run",
  );
  pass(
    "Agent question is answered through the browser and resumes its real run",
  );

  await input('textarea[aria-label="Message Main"]', "web-smoke-cancel");
  await click("Send");
  await wait(
    `[...document.querySelectorAll('button')].some(node => node.textContent.trim() === 'Stop run')`,
    "run stop button",
  );
  await click("Stop run");
  await wait(
    `![...document.querySelectorAll('button')].some(node => node.textContent.trim() === 'Stop run')`,
    "run cancellation",
  );
  const aborted = await evaluate(
    `(async () => (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].state)()`,
  );
  assert.equal(aborted, "aborted");
  pass("Stop run aborts the persisted runtime run");
  await screenshot("chat-transcript");

  await route("/projects", ".page-heading h1");
  await click("New project");
  await input('dialog input[name="name"]', "Web smoke project");
  await input('dialog textarea[name="description"]', "Created from React");
  await input('dialog input[name="dailyUsdCap"]', "1.25");
  await click("Create project");
  await wait(
    `!!document.querySelector('.detail-section') && document.querySelector('h1')?.textContent === 'Web smoke project'`,
    "new project detail",
  );
  await click("Edit project");
  await input('dialog input[name="name"]', "Web smoke updated");
  await click("Save changes");
  await wait(
    `!document.querySelector('dialog') && document.querySelector('h1')?.textContent === 'Web smoke updated'`,
    "project edited",
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('h1')?.textContent === 'Web smoke updated' && document.body.textContent.includes('$1.25')`,
    "project persisted",
  );
  await screenshot("project-detail");
  pass("Project create/edit/cap persists through browser reload");
  await click("Delete");
  await click("Delete project");
  await wait(
    `document.querySelector('h1')?.textContent === 'Projects' && !document.querySelector('dialog')`,
    "project deleted",
  );
  assert.equal(
    await evaluate(`document.body.textContent.includes('Web smoke updated')`),
    false,
  );
  pass(
    "Project delete confirmation removes the project from content and sidebar",
  );

  await route("/agents", ".filter-input");
  await click("New agent");
  await input('dialog input[name="name"]', "web-smoke-agent");
  await input('dialog input[name="description"]', "Browser verification agent");
  await input(
    'dialog textarea[name="systemPrompt"]',
    "Answer local test requests briefly.",
  );
  await click("Create agent");
  await wait(
    `!!document.querySelector('.file-item') && document.body.textContent.includes('Browser verification agent')`,
    "agent runtime",
  );
  await evaluate(
    `[...document.querySelectorAll('.file-item summary')].find(node => node.textContent.includes('SOUL.md')).click()`,
  );
  await click("Edit file");
  await input(
    'dialog textarea[name="content"]',
    "# web-smoke-agent\n\nBrowser-edited instructions.",
  );
  await click("Save file");
  await wait(
    `!document.querySelector('dialog') && [...document.querySelectorAll('.file-item pre')].some(node => node.textContent.includes('Browser-edited instructions.'))`,
    "agent file saved",
  );
  await screenshot("agent-runtime");
  pass("Agent creation and workspace file editing use real runtime endpoints");

  await route("/settings", ".settings-form");
  await input('input[name="globalCap"]', "7.50");
  await click("Save settings");
  await wait(
    `document.body.textContent.includes('Settings saved.')`,
    "settings saved",
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('input[name="globalCap"]')?.value === '7.5'`,
    "settings persisted",
  );
  await click("Add provider");
  await input('dialog input[name="name"]', "Web smoke Ollama");
  await input('dialog input[name="default_model"]', "smoke-model");
  await input('dialog input[name="base_url"]', "http://127.0.0.1:11434");
  await click("Save provider");
  await wait(
    `!document.querySelector('dialog') && document.body.textContent.includes('Web smoke Ollama')`,
    "provider created",
  );
  await screenshot("settings-light");
  await evaluate(
    `document.querySelector('.toolbar .appearance-button').click(); document.querySelector('.toolbar .appearance-button').click()`,
  );
  await wait(
    `document.documentElement.dataset.theme === 'dark'`,
    "dark appearance",
  );
  await screenshot("settings-dark");
  await send("Page.reload");
  await wait(
    `document.documentElement.dataset.theme === 'dark' && !!document.querySelector('.settings-form')`,
    "appearance retained",
  );
  pass("Settings, provider creation and appearance persist after reload");

  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await evaluate(`location.hash='/chat'`);
  await wait(`!!document.querySelector('.composer')`, "mobile chat");
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth <= window.innerWidth`),
    "No horizontal mobile overflow",
  );
  await screenshot("mobile-chat");
  await evaluate(
    `document.querySelector('button[aria-label="Toggle sidebar"]').click()`,
  );
  await wait(
    `document.querySelector('.workspace').classList.contains('sidebar-open')`,
    "mobile sidebar",
  );
  await screenshot("mobile-navigation");
  await evaluate(`document.querySelector('aside a[href="#/agents"]').click()`);
  await wait(
    `!!document.querySelector('.filter-input') && !document.querySelector('.workspace').classList.contains('sidebar-open')`,
    "mobile route closes sidebar",
  );
  pass(
    "Mobile layout has no overflow and navigation drawer closes on selection",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.navigate", {
    url: new URL(
      "../../docs/design/mock.html#screen=chat&dcl=1",
      import.meta.url,
    ).href,
  });
  await wait("!!document.querySelector('.win')", "native design reference");
  await evaluate(
    "(() => { const reference = document.querySelector('.win'); document.body.replaceChildren(reference); document.body.style.margin='0'; reference.style.borderRadius='0'; reference.style.boxShadow='none'; })()",
  );
  await screenshot("native-design-reference");
  assert.deepEqual(exceptions, [], "No uncaught browser exceptions");
  await writeFile(
    join(output, "results.json"),
    JSON.stringify(
      {
        base,
        results,
        exceptions,
        viewport: { desktop: [1180, 780], mobile: [390, 844] },
      },
      null,
      2,
    ),
  );
} catch (error) {
  await failureEvidence?.();
  await writeFile(
    join(output, "failure.json"),
    JSON.stringify({ error: error.message, results, exceptions }, null, 2),
  );
  throw error;
} finally {
  socket?.close();
  browser.kill("SIGTERM");
  await new Promise((resolveExit) => {
    if (browser.exitCode !== null) resolveExit();
    else browser.once("exit", resolveExit);
  });
  await rm(temporary, { recursive: true, force: true });
}
