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
const consoleIssues = [];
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
    if (
      frame.method === "Runtime.consoleAPICalled" &&
      ["error", "warning"].includes(frame.params.type)
    )
      consoleIssues.push({
        type: frame.params.type,
        text: frame.params.args
          .map((arg) => arg.value ?? arg.description)
          .join(" "),
      });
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
      `(() => { const button = [...document.querySelectorAll('button')].find(node => (node.textContent.trim() === ${JSON.stringify(label)} || node.getAttribute('aria-label') === ${JSON.stringify(label)}) && node.checkVisibility() && !node.disabled); button?.click(); return !!button; })()`,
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
  if (process.argv.includes("--scroll")) {
    await send("Page.navigate", { url: base + "/#/chat" });
    await wait("!!document.querySelector('.chat-model')", "chat ready");
    const post = async (message) => {
      const run = await evaluate(
        `(async()=>{const r=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({conversationId:'desktop',message:${JSON.stringify(message)}})});if(!r.ok)throw new Error(await r.text());return r.json()})()`,
      );
      await wait(
        `(async()=>['completed','failed'].includes((await (await fetch('/api/runs/${run.id}')).json()).snapshot.state))()`,
        "seed completed",
      );
    };
    await post(
      Array.from(
        { length: 45 },
        (_, i) =>
          `History ${i}: ${"A previous discussion with the team. ".repeat(6)}`,
      ).join("\n\n"),
    );
    await send("Page.reload");
    await wait(
      "document.querySelector('#cscroll')?.scrollHeight > 2500",
      "long transcript ready",
    );
    await pause(800);
    await input(
      'textarea[aria-label="Message RushDino"]',
      "web-smoke-scroll-new-message",
    );
    await wait(
      "!document.querySelector('[aria-label=\"Send message\"]').disabled",
      "send enabled",
    );
    await evaluate(
      `window.scrollSamples=[];window.scrollSampling=true;const sample=()=>{const e=document.querySelector('#cscroll');if(e)window.scrollSamples.push({top:e.scrollTop,height:e.scrollHeight,viewport:e.clientHeight,time:performance.now()});if(window.scrollSampling)requestAnimationFrame(sample)};sample()`,
    );
    await click("Send message");
    await wait(
      "document.querySelector('#cscroll')?.textContent.includes('web-smoke-scroll-new-message') && !document.querySelector('[aria-label=\"Stop run\"]')",
      "new exchange visible",
    );
    await pause(3500);
    const samples = await evaluate(
      "window.scrollSampling=false;window.scrollSamples",
    );
    await writeFile(
      join(output, "scroll-samples.json"),
      JSON.stringify(samples, null, 2),
    );
    const reversals = samples
      .slice(1)
      .filter((p, i) => p.top < samples[i].top - 4);
    assert.equal(
      reversals.length,
      0,
      `Scroll reversed while following a new exchange: ${JSON.stringify(reversals)}`,
    );
    const distanceToEnd = () =>
      evaluate(
        "(()=>{const e=document.querySelector('#cscroll');return e.scrollHeight-e.clientHeight-e.scrollTop})()",
      );
    assert.ok(
      (await distanceToEnd()) < 2,
      "new reply remains visible at the bottom",
    );
    pass("new exchange scrolls without backward jumps");
    const viewport = await evaluate(
      "(()=>{const r=document.querySelector('#cscroll').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2,top:document.querySelector('#cscroll').scrollTop}})()",
    );
    await send("Input.dispatchMouseEvent", {
      type: "mouseWheel",
      x: viewport.x,
      y: viewport.y,
      deltaX: 0,
      deltaY: -350,
    });
    await wait(
      `document.querySelector('#cscroll').scrollTop < ${viewport.top - 250}`,
      "reader scrolled up",
    );
    await pause(300);
    const readingTop = await evaluate(
      "document.querySelector('#cscroll').scrollTop",
    );
    await post("web-smoke-scroll-incoming");
    await wait(
      "document.querySelector('#cscroll').textContent.includes('web-smoke-scroll-incoming')",
      "incoming exchange loaded",
    );
    await pause(1200);
    const afterReply = await evaluate(
      "document.querySelector('#cscroll').scrollTop",
    );
    assert.ok(
      Math.abs(afterReply - readingTop) < 2,
      `Incoming exchange moved reader: ${readingTop} -> ${afterReply}`,
    );
    pass("incoming exchange preserves a reader's scroll position");
    await click("Scroll to latest");
    await wait(
      "(()=>{const e=document.querySelector('#cscroll');return e.scrollHeight-e.clientHeight-e.scrollTop<2})()",
      "explicit latest button reaches bottom",
    );
    pass("scroll to latest restores bottom following");
    const beforeSend = await evaluate(
      "document.querySelector('#cscroll').scrollTop",
    );
    await send("Input.dispatchMouseEvent", {
      type: "mouseWheel",
      x: viewport.x,
      y: viewport.y,
      deltaX: 0,
      deltaY: -350,
    });
    await wait(
      `document.querySelector('#cscroll').scrollTop < ${beforeSend - 250}`,
      "reader scrolls up before sending",
    );
    await input(
      'textarea[aria-label="Message RushDino"]',
      "web-smoke-scroll-send-from-history",
    );
    await wait(
      "!document.querySelector('[aria-label=\"Send message\"]').disabled",
      "send from history enabled",
    );
    await click("Send message");
    await wait(
      "document.querySelector('#cscroll').textContent.includes('web-smoke-scroll-send-from-history') && !document.querySelector('[aria-label=\"Stop run\"]')",
      "sent from history exchange loaded",
    );
    await pause(3500);
    assert.ok(
      (await distanceToEnd()) < 2,
      "sending from history resumes bottom following",
    );
    pass("sending from history resumes bottom following");
    await screenshot("chat-scroll");
  } else if (process.argv.includes("--model-choice")) {
    await send("Page.navigate", { url: base + "/#/chat" });
    await wait(
      "!!document.querySelector('[aria-label=\"Model: benchmark\"]') && document.querySelector('.chat-model')?.disabled === false",
      "server model ready",
    );
    await click("Model: benchmark");
    await wait(
      "document.querySelector('#chat-model option[value=\"gpt-5.2\"]') !== null",
      "server catalog loaded",
    );
    await input("#chat-model", "gpt-5.2");
    await wait(
      "(async()=> (await (await fetch('/api/config')).json()).chat_model_choice?.model === 'gpt-5.2')()",
      "choice saved automatically while picker is open",
    );
    assert.equal(
      await evaluate(
        "(async()=> (await (await fetch('/api/config')).json()).chat_model_choice.model)()",
      ),
      "gpt-5.2",
    );
    await evaluate("localStorage.clear()");
    await send("Page.reload");
    await wait(
      "!!document.querySelector('[aria-label=\"Model: gpt-5.2\"]') && document.querySelector('.chat-model')?.disabled === false",
      "server restores choice without browser storage",
    );
    await route("/settings", ".settings-page");
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await wait(
      "!!document.querySelector('[aria-label=\"Model: gpt-5.2\"]')",
      "choice survives navigation",
    );
    await click("Model: gpt-5.2");
    await click("Use profile default");
    await wait(
      "(async()=> (await (await fetch('/api/config')).json()).chat_model_choice?.model === null)()",
      "profile default saved automatically",
    );
    assert.equal(
      await evaluate(
        "(async()=> (await (await fetch('/api/config')).json()).chat_model_choice.model)()",
      ),
      null,
    );
    await send("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Escape",
      code: "Escape",
    });
    await input('textarea[aria-label="Message RushDino"]', "web-smoke-chat");
    await click("Send message");
    await wait(
      "document.body.textContent.includes('Local web smoke reply.')",
      "default model manual turn",
    );
    assert.equal(
      await evaluate(
        "(async()=> (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].model)()",
      ),
      "benchmark",
    );
    await screenshot("chat-server-model-choice");
    pass(
      "Server saves model choice, restores it without localStorage, and profile default routes a concrete manual model",
    );
  } else {
    await send("Page.navigate", { url: base });
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "Main composer",
    );
    await screenshot("chat-empty-light");
    assert.equal(
      await evaluate("document.title"),
      "RushDino · Local workspace",
    );
    assert.equal(
      await evaluate("!!document.querySelector('vite-error-overlay')"),
      false,
    );
    await click("Collapse sidebar");
    await wait(
      `!document.querySelector('aside').checkVisibility({ visibilityProperty: true })`,
      "desktop sidebar collapsed",
    );
    await click("Toggle sidebar");
    await wait(
      `document.querySelector('aside').checkVisibility({ visibilityProperty: true })`,
      "desktop sidebar restored",
    );
    await click("Search workspace");
    await input('input[aria-label="Search pages and projects"]', "Providers");
    await evaluate(`document.querySelector('dialog a').click()`);
    await wait(
      `location.hash.includes('section=providers') && !document.querySelector('dialog')`,
      "search navigates to providers",
    );
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await click("Master switch");
    await wait(
      `document.body.textContent.includes('Autonomous work is off.')`,
      "autonomy paused",
    );
    await send("Page.reload");
    await wait(
      `document.body.textContent.includes('Autonomous work is off.')`,
      "autonomy state persisted",
    );
    await click("Turn on");
    await wait(
      `!document.body.textContent.includes('Autonomous work is off.')`,
      "autonomy resumed",
    );
    await click("Background work");
    await wait(
      `document.querySelector('dialog')?.textContent.includes('No background work yet.')`,
      "background work empty state",
    );
    await click("Close dialog");
    pass(
      "Sidebar, page search and live autonomy controls work across navigation and reload",
    );
    await click("Edit Soul");
    await input(
      'dialog textarea[name="content"]',
      "# Dino\n\nWeb smoke identity.",
    );
    await click("Save file");
    await wait("!document.querySelector('dialog')", "identity editor saved");
    await send("Page.reload");
    await wait(
      "!!document.querySelector('button[aria-label=\"Edit Soul\"]')",
      "inspector reload",
    );
    await click("Edit Soul");
    await wait(
      "document.querySelector('dialog textarea')?.value.includes('Web smoke identity.')",
      "identity persisted",
    );
    await click("Cancel");
    pass("Dino identity file editing persists through reload");
    await click("More ideas");
    assert.equal(
      await evaluate(
        "new Set([...document.querySelectorAll('.chem-c')].map(n => n.textContent)).size",
      ),
      3,
    );

    await click("Model: benchmark");
    await input("#chat-model", "smoke-custom-model");
    await send("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Escape",
      code: "Escape",
    });
    await wait(
      "!document.querySelector('#model-picker')",
      "model picker dismisses with Escape",
    );
    await route("/settings", ".settings-page");
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await wait(
      "!!document.querySelector('[aria-label=\"Model: smoke-custom-model\"]')",
      "chat model survives navigation",
    );
    await send("Page.reload");
    await wait(
      "!!document.querySelector('[aria-label=\"Model: smoke-custom-model\"]')",
      "chat model survives reload",
    );
    await input('textarea[aria-label="Message RushDino"]', "web-smoke-chat");
    await click("Send message");
    await wait(
      "document.body.textContent.includes('is unavailable for this provider')",
      "invalid model error",
    );
    assert.equal(
      await evaluate("document.querySelector('textarea').value"),
      "web-smoke-chat",
    );
    await click("Model: smoke-custom-model");
    await click("Use profile default");
    await send("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Escape",
      code: "Escape",
    });
    await send("Page.reload");
    await wait(
      "!!document.querySelector('[aria-label=\"Model: benchmark\"]') && document.querySelector('textarea')?.value === 'web-smoke-chat'",
      "profile default and draft survive reload",
    );
    pass(
      "Chat model choice survives navigation and reload, including default reset",
    );
    await click("Send message");
    pass(
      "Invalid model retains the draft and profile default recovers admission",
    );

    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "chat result",
    );
    assert.equal(
      await evaluate(
        "(async () => (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].model)()",
      ),
      "benchmark",
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('web-smoke-chat') && !!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "durable transcript after reload",
    );
    pass("Chat admits a real run and reload restores persisted transcript");

    await input(
      'textarea[aria-label="Message RushDino"]',
      "web-smoke-question",
    );
    await click("Send message");
    await wait(`!!document.querySelector('.questions form')`, "agent question");
    await input('.questions form input[name="answer"]', "browser smoke answer");
    await click("Submit");
    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Smoke answer received.')`,
      "question resumed run",
    );
    pass(
      "Agent question is answered through the browser and resumes its real run",
    );

    await input('textarea[aria-label="Message RushDino"]', "web-smoke-cancel");
    await click("Send message");
    await wait(
      `[...document.querySelectorAll('button')].some(node => node.getAttribute('aria-label') === 'Stop run' && !node.disabled)`,
      "run stop button",
    );
    await click("Stop run");
    await wait(
      `document.querySelector('.run-status')?.textContent === 'Ready'`,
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
    await input(
      'dialog input[name="description"]',
      "Browser verification agent",
    );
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
    pass(
      "Agent creation and workspace file editing use real runtime endpoints",
    );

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
    await route("/settings?section=providers", ".section-actions");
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
      `document.querySelector('.sidebar-footer .appearance-button').click(); document.querySelector('.sidebar-footer .appearance-button').click()`,
    );
    await wait(
      `document.documentElement.dataset.theme === 'dark'`,
      "dark appearance",
    );
    await screenshot("settings-dark");
    await send("Page.reload");
    await wait(
      `document.documentElement.dataset.theme === 'dark' && document.body.textContent.includes('Web smoke Ollama')`,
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
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "mobile chat",
    );
    assert.ok(
      await evaluate(
        `document.documentElement.scrollWidth <= window.innerWidth`,
      ),
      "No horizontal mobile overflow",
    );
    await screenshot("mobile-chat");
    await click("Show Dino settings");
    await wait(
      "!!document.querySelector('[aria-label=\"Dino settings\"]').checkVisibility()",
      "mobile inspector visible",
    );
    assert.ok(
      await evaluate(
        "!!document.querySelector('[aria-label=\"Dino settings\"]').getBoundingClientRect().right <= innerWidth",
      ),
      "Inspector fits mobile viewport",
    );
    await screenshot("mobile-inspector");
    await click("Close Dino settings");
    pass("Mobile inspector opens and closes independently of navigation");

    await evaluate(
      `document.querySelector('button[aria-label="Toggle sidebar"]').click()`,
    );
    await wait(
      `document.querySelector('.workspace').classList.contains('sidebar-open')`,
      "mobile sidebar",
    );
    await screenshot("mobile-navigation");
    await evaluate(
      `document.querySelector('aside a[href="#/agents"]').click()`,
    );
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
  }
  assert.deepEqual(consoleIssues, [], "No app console errors or warnings");
  assert.deepEqual(exceptions, [], "No uncaught browser exceptions");
  await writeFile(
    join(output, "results.json"),
    JSON.stringify(
      {
        base,
        results,
        exceptions,
        consoleIssues,
        viewport:
          process.argv.includes("--model-choice") ||
          process.argv.includes("--scroll")
            ? { desktop: [1180, 780] }
            : { desktop: [1180, 780], mobile: [390, 844] },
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
