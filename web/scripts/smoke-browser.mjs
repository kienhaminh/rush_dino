import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";
import { smokeToolActivity } from "./smoke-tool-activity.mjs";
import { smokeSettingsLayout } from "./smoke-settings-layout.mjs";
import { smokeContext } from "./smoke-context.mjs";
import { smokeRuntimeLayout } from "./smoke-runtime-layout.mjs";
import { smokeQuestions } from "./smoke-questions.mjs";
import { smokeMetrics } from "./smoke-metrics.mjs";
import { smokeSkills } from "./smoke-skills.mjs";
import { smokeSteering } from "./smoke-steering.mjs";
import { smokeUpdates } from "./smoke-updates.mjs";
import { createSelectHelpers } from "./select-helpers.mjs";
import { browserExpression } from "./browser-expression.mjs";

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
    // The launch link starts the gateway's browser session before the first navigation.
    process.env.RUSHDINO_WEB_LAUNCH_URL ?? "about:blank",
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
let fetchInterceptionError;
let forceFailedChatRun = false;
let interceptedChatRunRequests = 0;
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
    if (frame.method === "Fetch.requestPaused") {
      const { requestId, request } = frame.params;
      const requestUrl = new URL(request.url);
      const failedChatRun =
        forceFailedChatRun &&
        request.method === "GET" &&
        requestUrl.pathname === "/api/runs" &&
        requestUrl.searchParams.get("conversationId") === "desktop" &&
        requestUrl.searchParams.get("kind") === "assistant";
      const method = failedChatRun
        ? "Fetch.fulfillRequest"
        : "Fetch.continueRequest";
      const responseBody = {
        items: [
          {
            id: "smoke-forced-failure",
            state: "failed",
            title: "Smoke failure fixture",
            error: "Smoke failure fixture",
            model: "benchmark",
          },
        ],
      };
      const params =
        method === "Fetch.fulfillRequest"
          ? {
              requestId,
              responseCode: 200,
              responseHeaders: [
                { name: "Content-Type", value: "application/json" },
              ],
              body: Buffer.from(JSON.stringify(responseBody)).toString(
                "base64",
              ),
            }
          : { requestId };
      if (failedChatRun) interceptedChatRunRequests += 1;
      void send(method, params).catch((error) => {
        fetchInterceptionError = error.message;
      });
      return;
    }
    if (!frame.id) return;
    const entry = pending.get(frame.id);
    if (!entry) return;
    pending.delete(frame.id);
    clearTimeout(entry.timer);
    frame.error
      ? entry.reject(new Error(frame.error.message))
      : entry.resolve(frame.result);
  });
  const send = (method, params = {}, sessionId) =>
    new Promise((resolveSend, reject) => {
      const id = ++sequence;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`${method} timed out`));
      }, 30000);
      pending.set(id, { resolve: resolveSend, reject, timer });
      socket.send(JSON.stringify({ id, method, params, sessionId }));
    });
  const evaluate = async (expression) => {
    const result = await send("Runtime.evaluate", {
      expression: browserExpression(expression),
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
      `(() => { const button = [...document.querySelectorAll('button, a[href]')].find(node => (node.textContent.trim() === ${JSON.stringify(label)} || node.getAttribute('aria-label') === ${JSON.stringify(label)}) && node.checkVisibility() && !node.disabled); button?.click(); return !!button; })()`,
    );
    assert.ok(clicked, `Visible enabled control: ${label}`);
  };
  const verifyContext = async () => {
    if (
      await evaluate(
        `!!document.querySelector('button[aria-label="Show runtime status"]')`,
      )
    )
      await click("Show runtime status");
    await wait(
      `!!document.querySelector('.context-total')`,
      "Measured context usage is visible",
    );
    const facts = await evaluate(
      `(async()=>{const data=await (await fetch('/api/conversations/desktop')).json();const meter=document.querySelector('.context-meter[role="meter"]');return {label:document.querySelector('.context-total').getAttribute('aria-label'),used:meter?Number(meter.getAttribute('aria-valuenow')):null,limit:meter?Number(meter.getAttribute('aria-valuemax')):null,reported:data.latestMetrics.contextTokens??data.latestMetrics.promptTokens,reportedLimit:data.latestMetrics.limitTokens}})()`,
    );
    assert.equal(
      facts.label,
      "Context usage: " +
        facts.reported +
        " tokens" +
        (facts.reportedLimit ? " of " + facts.reportedLimit : ""),
      "Exact context total comes from the provider response",
    );
    assert.equal(
      facts.limit,
      facts.reportedLimit ?? null,
      "Unknown model windows stay unknown",
    );
    if (facts.reportedLimit)
      assert.equal(
        facts.used,
        Math.min(facts.reported, facts.reportedLimit),
        "Meter respects reported usage and model window",
      );
    await wait(
      `!!document.querySelector('.context-part')`,
      "Context allocation is displayed",
    );
    await screenshot("chat-runtime-measured");
    await send("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Escape",
      code: "Escape",
    });
    await wait(
      `!document.querySelector('aside[aria-label="Runtime status"]')`,
      "Escape closes stacks",
    );
    pass(
      "Context preserves exact usage and unknown limits; Escape restores chat width",
    );
  };
  const input = async (selector, value) => {
    assert.ok(
      await evaluate(
        `(() => { const node = document.querySelector(${JSON.stringify(selector)}); if (!node) return false; const prototype = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : node instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype, 'value').set.call(node, ${JSON.stringify(value)}); node.dispatchEvent(new Event(node instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true })); return true; })()`,
      ),
      `Field exists: ${selector}`,
    );
  };
  const select = createSelectHelpers({ send, evaluate, wait });
  const route = async (path, selector) => {
    await evaluate(
      `history.pushState(null, "", ${JSON.stringify(path)}); window.dispatchEvent(new PopStateEvent("popstate"))`,
    );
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
    width: 1440,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  if (process.env.RUSHDINO_WEB_LAUNCH_URL) {
    await wait(
      `location.origin === ${JSON.stringify(new URL(base).origin)} && !!localStorage.getItem('rushdino.browser-session') && !location.hash.includes('rushdino-session=')`,
      "launch session captured before navigation",
    );
  }
  if (process.argv.includes("--updates")) {
    await smokeUpdates({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--steering")) {
    await smokeSteering({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
      output,
    });
  } else if (process.argv.includes("--tool-activity")) {
    await smokeToolActivity({
      base,
      send,
      evaluate,
      wait,
      click,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--settings-layout")) {
    await smokeSettingsLayout({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--context")) {
    await smokeContext({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--runtime-layout")) {
    await smokeRuntimeLayout({
      base,
      send,
      evaluate,
      wait,
      click,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--questions")) {
    await smokeQuestions({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--metrics")) {
    await smokeMetrics({ base, send, evaluate, wait, click, screenshot, pass });
  } else if (process.argv.includes("--skills")) {
    await smokeSkills({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--scroll")) {
    await send("Page.navigate", { url: base + "/chat" });
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "chat ready",
    );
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
    assert.ok(
      await evaluate(
        `(()=>{const viewport=document.querySelector('#cscroll'),bar=viewport.closest('[data-slot="scroll-area"]').querySelector('[data-slot="scroll-area-scrollbar"]'),panel=document.querySelector('.chat-workspace > div');return Math.abs(bar.getBoundingClientRect().right-panel.getBoundingClientRect().right)<2})()`,
      ),
      "Conversation scrollbar reaches the right edge of its chat column",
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
      `(()=>{window.scrollSamples=[];window.scrollSampling=true;const sample=()=>{const e=document.querySelector('#cscroll');if(e)window.scrollSamples.push({top:e.scrollTop,height:e.scrollHeight,viewport:e.clientHeight,time:performance.now()});if(window.scrollSampling)requestAnimationFrame(sample)};sample()})()`,
    );
    await click("Send message");
    await wait(
      "document.querySelector('#cscroll')?.textContent.includes('web-smoke-scroll-new-message') && !!document.querySelector('[aria-label=\"Send message\"]')",
      "new exchange visible",
    );
    await pause(3500);
    const samples = await evaluate(
      "(()=>{window.scrollSampling=false;return window.scrollSamples})()",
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
    await click("Scroll to end");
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
      "document.querySelector('#cscroll').textContent.includes('web-smoke-scroll-send-from-history') && !!document.querySelector('[aria-label=\"Send message\"]')",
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
    await send("Page.navigate", { url: base + "/chat" });
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "chat ready",
    );
    assert.equal(
      await evaluate(
        `!!document.querySelector('button[aria-label^="Model: "]')`,
      ),
      false,
      "chat does not require a model choice",
    );
    await input('textarea[aria-label="Message RushDino"]', "web-smoke-chat");
    await wait(
      `document.querySelector('[aria-label="Send message"]')?.disabled === false`,
      "chat ready to send",
    );
    await click("Send message");
    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "automatic model reply",
    );
    assert.equal(
      await evaluate(
        "(async()=> (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].model)()",
      ),
      "gpt-6.1-terra",
      "Main uses its default model with the OpenAI profile",
    );
    await send("Page.reload");
    await wait(
      `performance.getEntriesByType('navigation')[0]?.type === 'reload' && document.readyState === 'complete' && !!document.querySelector('textarea[aria-label="Message RushDino"]') && !!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('web-smoke-chat') && !!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "automatic model transcript survives reload",
    );
    assert.equal(
      await evaluate(
        `document.querySelector('button[aria-label="Choose model"]')?.textContent.trim()`,
      ),
      "Auto",
      "model picker keeps Auto after reload",
    );
    await screenshot("chat-automatic-model");
    await verifyContext();
    pass("Chat sends with Main's default model and restores its transcript");
  } else {
    await send("Page.navigate", { url: base });
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "Main composer",
    );
    await screenshot("chat-empty-light");
    assert.equal(
      await evaluate(
        `document.querySelector('button[aria-label="Hide runtime status"]')?.getAttribute('aria-expanded')`,
      ),
      "true",
      "Desktop runtime status is open by default",
    );
    assert.equal(
      await evaluate("document.title"),
      "RushDino · Local workspace",
    );
    assert.equal(
      await evaluate("!!document.querySelector('vite-error-overlay')"),
      false,
    );
    await route("/chat", 'button[aria-label="Hide sidebar"]');
    const expandedSidebarWidth = await evaluate(
      `document.querySelector('[data-slot="sidebar-gap"]').getBoundingClientRect().width`,
    );
    assert.ok(expandedSidebarWidth > 0, "Chat sidebar occupies space");
    await click("Hide sidebar");
    await wait(
      `document.querySelector('button[aria-label="Show sidebar"]')?.getAttribute('aria-expanded') === 'false' && document.querySelector('[data-slot="sidebar-gap"]')?.getBoundingClientRect().width < 1`,
      "chat sidebar collapsed",
    );
    await click("Show sidebar");
    await wait(
      `document.querySelector('button[aria-label="Hide sidebar"]')?.getAttribute('aria-expanded') === 'true' && document.querySelector('[data-slot="sidebar-gap"]')?.getBoundingClientRect().width >= ${expandedSidebarWidth - 1}`,
      "chat sidebar restored",
    );
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await click("Search workspace");
    await input('input[aria-label="Search pages"]', "Providers");
    await evaluate(
      `(()=>{const option=[...document.querySelectorAll('[data-slot="command-item"]')].find(node=>node.textContent.includes('Providers')&&node.textContent.includes('Settings'));if(!option)throw new Error('Providers search option not found');option.click()})()`,
    );
    await wait(
      `(location.pathname + location.search).includes('section=providers') && !document.querySelector('[role="dialog"]')`,
      "search navigates to providers",
    );
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    const beforeReload = await evaluate("performance.timeOrigin");
    await send("Page.reload");
    await wait(
      `performance.timeOrigin!==${beforeReload} && !!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "chat restored after reload",
    );
    assert.ok(
      await evaluate(
        `!document.querySelector('[aria-label="Master switch"]') && !document.body.textContent.includes('Autonomous work is off.')`,
      ),
      "Retired master switch and autonomy banner stay absent after reload",
    );
    assert.equal(
      await evaluate(
        `!!document.querySelector('[aria-label="Background work"]')`,
      ),
      false,
      "Chat has no duplicate background-work header button",
    );
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "composer restored after reload",
    );
    await input(
      'textarea[aria-label="Message RushDino"]',
      "runtime-stack draft",
    );
    await click("Hide runtime status");
    await wait(
      `!document.querySelector('aside[aria-label="Runtime status"]')`,
      "desktop runtime stacks close",
    );
    const closedLayout = await evaluate(
      `(()=>{const r=document.querySelector('button[aria-controls="chat-runtime-status"]').getBoundingClientRect(),c=document.querySelector('.chat-composer [data-slot="input-group"]').getBoundingClientRect(),t=document.querySelector('.chat-workspace > div').getBoundingClientRect();return {right:r.right,top:r.top,width:c.width,left:c.left,transcriptLeft:t.left,transcriptWidth:t.width}})()`,
    );
    await click("Show runtime status");
    await wait(
      `!!document.querySelector('aside[aria-label="Runtime status"]')`,
      "desktop runtime stacks open",
    );
    const openedLayout = await evaluate(
      `(()=>{const r=document.querySelector('button[aria-controls="chat-runtime-status"]').getBoundingClientRect(),c=document.querySelector('.chat-composer [data-slot="input-group"]').getBoundingClientRect(),t=document.querySelector('.chat-workspace > div').getBoundingClientRect(),p=document.querySelector('aside[aria-label="Runtime status"]').getBoundingClientRect();return {right:r.right,top:r.top,width:c.width,left:c.left,transcriptLeft:t.left,transcriptWidth:t.width,panelLeft:p.left}})()`,
    );
    assert.ok(
      Math.abs(openedLayout.right - closedLayout.right) < 1 &&
        Math.abs(openedLayout.top - closedLayout.top) < 1,
      "Header actions stay anchored when stacks open",
    );
    assert.ok(
      Math.abs(
        openedLayout.left +
          openedLayout.width / 2 -
          (openedLayout.transcriptLeft + openedLayout.panelLeft) / 2,
      ) <= 1 &&
        openedLayout.left + openedLayout.width <= openedLayout.panelLeft,
      "Composer stays centered in the space beside runtime status",
    );
    assert.ok(
      closedLayout.width > 0 &&
        closedLayout.width <= closedLayout.transcriptWidth &&
        closedLayout.left >= closedLayout.transcriptLeft - 1 &&
        Math.abs(
          closedLayout.left +
            closedLayout.width / 2 -
            (closedLayout.transcriptLeft + closedLayout.transcriptWidth / 2),
        ) <= 1,
      `Composer remains centered inside the conversation column: ${JSON.stringify(closedLayout)}`,
    );
    assert.equal(
      await evaluate(
        `document.querySelector('textarea[aria-label="Message RushDino"]').value`,
      ),
      "runtime-stack draft",
      "Toggling status preserves draft",
    );
    await click("Connectors");
    await wait(
      `document.querySelector('aside[aria-label="Runtime status"]').textContent.includes('No MCP connectors configured.')`,
      "Real MCP empty state",
    );
    await click("Activity Monitor");
    await wait(
      `!!document.querySelector('[aria-label="CPU usage"]')`,
      "Live host metrics sampled",
    );
    await screenshot("chat-runtime-light");
    await click("Hide runtime status");
    await click("Show runtime status");
    await wait(
      `!!document.querySelector('[aria-label="CPU usage"]')`,
      "Expanded stacks survive close and reopen",
    );
    await click("Running tasks");
    await wait(
      `document.body.textContent.includes('No active tasks or sessions.')`,
      "Real background runs empty state",
    );
    await click("View all tasks and sessions");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('No background work yet')`,
      "background work empty state",
    );
    await click("Close background work");

    const backgroundId = await evaluate(
      `(async()=>{const response=await fetch('/api/background-runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({title:'Runtime stack smoke',message:'web-smoke-cancel',kind:'machine_review'})});if(!response.ok)throw new Error('Background fixture failed '+response.status+' '+await response.text());return (await response.json()).id})()`,
    );
    await wait(
      `document.querySelector('aside[aria-label="Runtime status"]').textContent.includes('Runtime stack smoke')`,
      "Running stack loads a real background task",
    );
    await click("View all tasks and sessions");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('Runtime stack smoke')`,
      "Task details open from runtime stack",
    );
    await click("Close background work");
    await evaluate(
      `fetch('/api/runs/'+${JSON.stringify(backgroundId)}+'/abort',{method:'POST'})`,
    );
    await wait(
      `document.querySelector('aside[aria-label="Runtime status"]').textContent.includes('No active tasks or sessions.')`,
      "Settled task leaves active stack",
    );
    pass(
      "Runtime stack tracks real background admission, details and settlement",
    );
    pass(
      "Sidebar and page search work across navigation and reload without retired autonomy controls",
    );
    await route("/settings", ".settings-page");
    await wait(
      `!!document.querySelector('button[aria-label="Edit Soul"]') && !document.querySelector('button[aria-label="Edit Soul"]').disabled`,
      "Identity files finish loading",
    );
    await click("Edit Soul");
    await input(
      '[role="dialog"] textarea[name="content"]',
      "# Dino\n\nWeb smoke identity.",
    );
    await click("Save file");
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "identity editor saved",
    );
    await evaluate("window.__smokeBeforeReload = true");
    await send("Page.reload");
    await wait(
      "!window.__smokeBeforeReload && !!document.querySelector('button[aria-label=\"Edit Soul\"]') && !document.querySelector('button[aria-label=\"Edit Soul\"]').disabled",
      "inspector reload",
    );
    await click("Edit Soul");
    await wait(
      `document.querySelector('[role="dialog"] textarea')?.value.includes('Web smoke identity.')`,
      "identity persisted",
    );
    await click("Cancel");
    pass(
      "Identity editing lives in General Settings and persists through reload",
    );
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await input('textarea[aria-label="Message RushDino"]', "");
    const starterPrompts = await evaluate(
      `[...document.querySelectorAll('[aria-label="Conversation start"] button')].filter(node=>node.textContent.trim()!=='More ideas').map(node=>node.textContent.trim())`,
    );
    await click("More ideas");
    const shuffledPrompts = await evaluate(
      `[...document.querySelectorAll('[aria-label="Conversation start"] button')].filter(node=>node.textContent.trim()!=='More ideas').map(node=>node.textContent.trim())`,
    );
    assert.equal(shuffledPrompts.length, 3, "More ideas keeps three prompts");
    assert.ok(
      shuffledPrompts.every((prompt) => !starterPrompts.includes(prompt)),
      "More ideas replaces the current prompt suggestions",
    );

    assert.equal(
      await evaluate(
        `document.querySelector('button[aria-label="Choose model"]')?.textContent.trim()`,
      ),
      "Auto",
      "chat starts with Auto selected",
    );
    await input('textarea[aria-label="Message RushDino"]', "web-smoke-chat");
    await click("Send message");

    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "chat result",
    );
    assert.equal(
      await evaluate(
        "(async () => (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].model)()",
      ),
      "gpt-6.1-terra",
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('web-smoke-chat') && !!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Local web smoke reply.')`,
      "durable transcript after reload",
    );
    pass("Chat admits a real run and reload restores persisted transcript");
    await verifyContext();

    const priorChat = await evaluate(
      `(async()=>{const r=await fetch('/api/conversations/desktop');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    const priorUsers = priorChat.messages.filter(
      (message) => message.role === "user",
    );
    const lastUser = priorUsers.at(-1);
    assert.equal(lastUser?.content, "web-smoke-chat");
    const priorMessageIds = priorChat.messages.map((message) => message.id);
    const priorMatchingUsers = priorUsers.filter(
      (message) => message.content === lastUser.content,
    ).length;
    const priorLatestRun = await evaluate(
      `(async()=>{const r=await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    const priorLatestRunId = priorLatestRun.items[0]?.id;
    assert.ok(priorLatestRunId, "Prior completed run exists");
    await send("Fetch.enable", {
      patterns: [
        {
          urlPattern: "*://*/api/runs*",
          requestStage: "Request",
        },
      ],
    });
    forceFailedChatRun = true;
    await send("Page.reload");
    await wait(
      `!![...document.querySelectorAll('[role="alert"]')].find(node => node.textContent.includes('Smoke failure fixture') && !!node.querySelector('button[aria-label="Send again"]'))`,
      "failed turn exposes its Send again action",
    );
    assert.ok(interceptedChatRunRequests > 0, "Failed-run view was injected");
    forceFailedChatRun = false;
    assert.equal(
      await evaluate(
        `(()=>{const alert=[...document.querySelectorAll('[role="alert"]')].find(node=>node.textContent.includes('Smoke failure fixture'));const button=alert?.querySelector('button[aria-label="Send again"]');button?.click();return !!button})()`,
      ),
      true,
      "Send again is available from the failed turn",
    );
    await send("Fetch.disable");
    await wait(
      `(async()=>{const [runsResponse,conversationResponse]=await Promise.all([fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1'),fetch('/api/conversations/desktop')]);if(!runsResponse.ok||!conversationResponse.ok)return false;const runs=await runsResponse.json();const conversation=await conversationResponse.json();return runs.items[0]?.id!==${JSON.stringify(priorLatestRunId)}&&runs.items[0]?.id!=='smoke-forced-failure'&&runs.items[0]?.state==='completed'&&conversation.messages.filter(message=>message.role==='user'&&message.content===${JSON.stringify(lastUser.content)}).length===${priorMatchingUsers + 1}})()`,
      "Send again completes and appends a real run",
      30000,
    );
    const sendAgainRun = await evaluate(
      `(async()=>{const r=await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1');return r.json()})()`,
    );
    const afterSendAgain = await evaluate(
      `(async()=>{const r=await fetch('/api/conversations/desktop');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    const sentAgainUsers = afterSendAgain.messages.filter(
      (message) => message.role === "user",
    );
    assert.ok(
      priorMessageIds.every((id) =>
        afterSendAgain.messages.some((message) => message.id === id),
      ),
      "Send again retains all prior transcript messages",
    );
    assert.equal(
      sentAgainUsers.filter((message) => message.content === lastUser.content)
        .length,
      priorMatchingUsers + 1,
      "Send again appends the original user text as a new turn",
    );
    pass("Send again keeps the failed turn and appends a new turn");

    await wait(
      `!!document.querySelector('button[aria-label="Send message"]') && !!document.querySelector('button[aria-label="Copy to composer"]')`,
      "completed turn exposes its composer action",
    );
    const lastUserPoint = await evaluate(`(()=>{
      const articles=[...document.querySelectorAll('[role="article"][aria-label^="You: "]')];
      const article=articles.at(-1);
      if(!article)return null;
      article.scrollIntoView({block:'center'});
      const rect=article.getBoundingClientRect();
      return {x:rect.left+rect.width/2,y:rect.top+rect.height/2};
    })()`);
    assert.ok(lastUserPoint, "Last user turn is present for hover");
    await send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      ...lastUserPoint,
    });
    await wait(
      `(()=>{const button=document.querySelector('button[aria-label="Copy to composer"]');const footer=button?.closest('[data-slot="message-footer"]');return !!button&&!!footer&&getComputedStyle(footer).opacity==='1'})()`,
      "hover reveals the user turn action",
    );
    const copyButtonPoint = await evaluate(`(()=>{
      const button=document.querySelector('button[aria-label="Copy to composer"]');
      if(!button)return null;
      const rect=button.getBoundingClientRect();
      return {x:rect.left+rect.width/2,y:rect.top+rect.height/2};
    })()`);
    assert.ok(
      copyButtonPoint,
      "Visible Copy to composer button has a hit target",
    );
    await send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      ...copyButtonPoint,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      ...copyButtonPoint,
      button: "left",
      clickCount: 1,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      ...copyButtonPoint,
      button: "left",
      clickCount: 1,
    });
    assert.equal(
      await evaluate(
        `document.querySelector('textarea[aria-label="Message RushDino"]')?.value`,
      ),
      lastUser.content,
      "Copy to composer fills the composer with the selected user turn",
    );
    await click("Send message");
    await wait(
      `(async()=>{const [runsResponse,conversationResponse]=await Promise.all([fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1'),fetch('/api/conversations/desktop')]);if(!runsResponse.ok||!conversationResponse.ok)return false;const runs=await runsResponse.json();const conversation=await conversationResponse.json();return runs.items[0]?.id!==${JSON.stringify(sendAgainRun.items[0]?.id)}&&runs.items[0]?.state==='completed'&&conversation.messages.filter(message=>message.role==='user'&&message.content===${JSON.stringify(lastUser.content)}).length===${priorMatchingUsers + 2}})()`,
      "copied text sends as a new completed turn",
      30000,
    );
    const afterCopySend = await evaluate(
      `(async()=>{const r=await fetch('/api/conversations/desktop');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    assert.ok(
      priorMessageIds.every((id) =>
        afterCopySend.messages.some((message) => message.id === id),
      ),
      "Copy to composer leaves the existing transcript in place",
    );
    assert.equal(
      afterCopySend.messages.filter(
        (message) =>
          message.role === "user" && message.content === lastUser.content,
      ).length,
      priorMatchingUsers + 2,
      "Sending copied text appends another user turn instead of editing history",
    );
    pass("Copy to composer followed by Send appends without replacing history");
    await wait(
      `!!document.querySelector('button[aria-label="Send message"]') && !!document.querySelector('button[aria-label="Copy to composer"]')`,
      "copied turn settles in the interface before the next scenario",
    );

    await smokeQuestions({
      base,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });

    await input('textarea[aria-label="Message RushDino"]', "web-smoke-cancel");
    await click("Send message");
    await wait(
      `!!document.querySelector('[aria-label="Steer Main"]')`,
      "active Main steering control",
    );
    assert.equal(
      await evaluate(`!!document.querySelector('[aria-label="Stop run"]')`),
      false,
      "Main chat has no Stop control",
    );
    await evaluate(
      `(async()=>{const d=await (await fetch('/api/conversations/desktop')).json();await fetch('/api/runs/'+d.activeRun.id+'/abort',{method:'POST'})})()`,
    );
    await wait(
      `!!document.querySelector('[aria-label="Send message"]')`,
      "run cancellation",
    );
    const aborted = await evaluate(
      `(async () => (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].state)()`,
    );
    assert.equal(aborted, "aborted");
    pass(
      "Main chat has no Stop control; runtime cancellation remains available through API",
    );
    await screenshot("chat-transcript");

    await route("/agents", "#agent-search");
    await click("New agent");
    await input('[role="dialog"] input[name="name"]', "../../QA bad ID");
    await input(
      '[role="dialog"] input[name="description"]',
      "Invalid agent ID must not be normalized into a new agent.",
    );
    await input(
      '[role="dialog"] textarea[name="systemPrompt"]',
      "This invalid agent must not be saved.",
    );
    await click("Create agent");
    await wait(
      `!!document.querySelector('[role="dialog"] input[name="name"][aria-invalid="true"]') && !![...document.querySelectorAll('[role="dialog"] [role="alert"]')].find(node=>node.textContent.includes('Use lowercase letters'))`,
      "invalid Agent ID is explained before submission",
    );
    assert.equal(
      await evaluate(
        `(async()=>{const r=await fetch('/api/agents');if(!r.ok)throw new Error(await r.text());const body=await r.json();return body.items.some(agent=>agent.id==='qa-bad-id')})()`,
      ),
      false,
      "Invalid Agent ID is not normalized and persisted by the server",
    );
    await input('[role="dialog"] input[name="name"]', "web-smoke-agent");
    await wait(
      `!document.querySelector('[role="dialog"] input[name="name"][aria-invalid="true"]') && !document.querySelector('[role="dialog"] [role="alert"]')`,
      "corrected Agent ID clears validation",
    );
    await input(
      '[role="dialog"] input[name="description"]',
      "Browser verification agent",
    );
    await input(
      '[role="dialog"] textarea[name="systemPrompt"]',
      "Answer local test requests briefly.",
    );
    assert.equal(
      await evaluate(
        `document.querySelector('[role="dialog"]')?.textContent.includes('Model tier')`,
      ),
      false,
      "Agent creation does not require a manual model tier",
    );
    await click("Create agent");
    await wait(
      `document.body.textContent.includes('Browser verification agent') && [...document.querySelectorAll('button')].some(node => node.textContent.includes('SOUL.md'))`,
      "agent runtime",
    );
    const createdAgent = await evaluate(
      `(async()=>{const response=await fetch('/api/agents');if(!response.ok)throw new Error(await response.text());return (await response.json()).items.find(agent=>agent.id==='web-smoke-agent')})()`,
    );
    assert.ok(createdAgent, "Agent is created without choosing a model tier");
    await evaluate(
      `(()=>{const button=[...document.querySelectorAll('button')].find(node=>node.textContent.includes('SOUL.md'));if(!button)throw new Error('SOUL.md accordion not found');button.click()})()`,
    );
    await click("Edit file");
    await input(
      '[role="dialog"] textarea[name="content"]',
      "# web-smoke-agent\n\nBrowser-edited instructions.",
    );
    await click("Save file");
    await wait(
      `!document.querySelector('[role="dialog"]') && [...document.querySelectorAll('.page pre')].some(node => node.textContent.includes('Browser-edited instructions.'))`,
      "agent file saved",
    );
    await screenshot("agent-runtime");
    pass(
      "Agent creation and workspace file editing use real runtime endpoints",
    );

    await route("/settings", ".settings-page");
    await wait(
      `!!document.querySelector('input[name="failureLimit"]')`,
      "general settings form",
    );
    const initialConfig = await evaluate(
      `(async()=>{const response=await fetch('/api/config');if(!response.ok)throw new Error(await response.text());return response.json()})()`,
    );
    const logLevelLabels = {
      error: "Error",
      warn: "Warning",
      info: "Info",
      debug: "Debug",
      trace: "Trace",
    };
    assert.ok(
      Object.hasOwn(logLevelLabels, initialConfig.log_level),
      `Smoke config has a supported log level: ${initialConfig.log_level}`,
    );
    assert.equal(
      initialConfig.agent?.typesafe_key_set,
      false,
      "Isolated smoke settings start without a TypeSafe key",
    );
    assert.ok(
      await evaluate(`!!document.querySelector('#settings-typesafe-key')`),
      "Missing TypeSafe key keeps the credential field available",
    );
    assert.equal(
      await evaluate(`!!document.querySelector('#settings-model-selection')`),
      false,
      "Settings does not offer manual model selection",
    );

    await input('input[name="failureLimit"]', "4");
    const changedLogLevel =
      initialConfig.log_level === "debug" ? "info" : "debug";
    await select.chooseOption(
      "#settings-log-level",
      logLevelLabels[changedLogLevel],
    );
    await click("Save settings");
    await wait(
      `(async()=>{const response=await fetch('/api/config');const config=await response.json();return document.body.textContent.includes('Settings saved.')&&config.log_level===${JSON.stringify(changedLogLevel)}})()`,
      "selected log level is saved through the runtime settings form",
    );
    await select.chooseOption(
      "#settings-log-level",
      logLevelLabels[initialConfig.log_level],
    );
    await wait(
      `!document.querySelector('[role="status"]')?.textContent.includes('Settings saved.')`,
      "editing a saved log level clears the saved indicator",
    );
    await click("Save settings");
    await wait(
      `(async()=>{const response=await fetch('/api/config');const config=await response.json();return document.body.textContent.includes('Settings saved.')&&config.log_level===${JSON.stringify(initialConfig.log_level)}})()`,
      "original log level is restored through the runtime settings form",
    );
    await input('input[name="failureLimit"]', "5");
    await wait(
      `document.querySelector('input[name="failureLimit"]')?.value === '5' && ![...document.querySelectorAll('[role="status"]')].some(node=>node.textContent.includes('Settings saved.'))`,
      "editing a saved value clears the saved indicator",
    );
    await input('input[name="failureLimit"]', "4");
    await send("Page.reload");
    await wait(
      `document.querySelector('input[name="failureLimit"]')?.value === '4'`,
      "settings persisted",
    );
    await route(
      "/settings?section=providers",
      '[role="region"][aria-label="Provider settings"]',
    );
    await wait(
      `(location.pathname + location.search).includes('section=providers') && [...document.querySelectorAll('h1')].some(node => node.textContent.trim() === 'Providers') && !!document.querySelector('a[aria-current="page"][href="/settings?section=providers"]')`,
      "providers settings section",
    );
    const fixtureBaseUrl = await evaluate(
      `(async()=>{const profiles=await (await fetch('/api/profiles')).json();return profiles.find(profile=>profile.id==='benchmark').base_url})()`,
    );
    assert.ok(fixtureBaseUrl.startsWith("http://127.0.0.1:"));
    const fixtureApiUrl =
      fixtureBaseUrl.replace(/\/v1\/?$/, "").replace(/\/$/, "") + "/v1";
    await click("Add provider");
    await input('[role="dialog"] input[name="name"]', "Web smoke API");
    await select.chooseOption("#provider-kind", "Vercel AI Gateway");
    await wait(
      `document.querySelector('[role="dialog"] input[name="default_model"]')?.value === 'anthropic/claude-sonnet-5.5' && document.querySelector('[role="dialog"] input[name="default_model"]')?.placeholder === 'vendor/model'`,
      "changing the provider kind applies its model defaults",
    );
    await select.chooseOption("#provider-kind", "OpenAI");
    await wait(
      `!!document.querySelector('[role="dialog"] input[name="api_key"]') && document.querySelector('[role="dialog"] input[name="default_model"]')?.value === '' && document.querySelector('[role="dialog"] input[name="default_model"]')?.placeholder === 'Model ID'`,
      "changing to OpenAI resets kind-specific defaults and shows its key field",
    );
    await input('[role="dialog"] input[name="api_key"]', "sk-web-smoke");
    await input('[role="dialog"] input[name="default_model"]', "smoke-model");
    await input('[role="dialog"] input[name="base_url"]', fixtureApiUrl);
    await click("Save provider");
    await wait(
      `!document.querySelector('[role="dialog"]') && document.body.textContent.includes('Web smoke API')`,
      "provider created",
    );
    const menuAction = async (row, label) => {
      await click(`More actions for ${row}`);
      await wait(
        `[...document.querySelectorAll('[role="menuitem"]')].some(node=>node.textContent.trim()===${JSON.stringify(label)})`,
        `${row} menu offers ${label}`,
      );
      await evaluate(
        `[...document.querySelectorAll('[role="menuitem"]')].find(node=>node.textContent.trim()===${JSON.stringify(label)}).click()`,
      );
    };
    const providerAction = async (label) => {
      if (label !== "Test") return menuAction("Web smoke API", label);
      assert.ok(
        await evaluate(`(()=>{
        const row=[...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API');
        const button=[...row.querySelectorAll('button')].find(node=>node.textContent.trim()===${JSON.stringify(label)});
        if(!button||button.disabled)return false;button.click();return true;
      })()`),
      );
    };
    await providerAction("Edit…");
    await wait(
      `!!document.querySelector('[role="dialog"] #provider-kind')`,
      "existing provider editor",
    );
    assert.equal(
      await evaluate(`document.querySelector('#provider-kind')?.disabled`),
      true,
      "An existing profile keeps its provider kind disabled",
    );
    await click("Cancel");
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "existing provider editor closes",
    );
    await providerAction("View models");
    await wait(
      `!!document.querySelector('[role="dialog"] ul[aria-label="Models"] li')`,
      "provider catalog displays model rows",
    );
    await input('input[aria-label="Search models"]', "no-such-model-4391");
    await wait(
      `document.querySelector('[role="dialog"]').textContent.includes('No models match your search.') && !document.querySelector('[role="dialog"] li')`,
      "model search filters the catalog",
    );
    await click("Close");
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "models dialog closes",
    );
    await providerAction("Test");
    await wait(
      `!![...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API' && node.querySelector('.settings-provider-status[role="status"]')?.textContent.trim()==='Connected')`,
      "verified provider has a Connected badge",
      40000,
    );
    const connectionStatus = await evaluate(`(()=>{
      const row=[...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API');
      return {
        model:row.querySelector('.settings-provider-detail').textContent,
        visibleAlerts:[...row.querySelectorAll('[data-slot="alert"]')].filter(node=>node.checkVisibility()).length,
        feedbackHeight:row.querySelector('.settings-provider-feedback').getBoundingClientRect().height,
        logo:row.querySelector('img.settings-provider-logo')?.getAttribute('src'),
        buttons:[...row.querySelectorAll('button')].filter(node=>node.checkVisibility()).map(node=>node.getAttribute('aria-label')||node.textContent.trim()),
      };
    })()`);
    assert.ok(connectionStatus.model.includes("smoke-model"));
    assert.deepEqual(
      connectionStatus.buttons,
      ["Test", "More actions for Web smoke API"],
      "A configured provider row keeps one action and an overflow menu",
    );
    assert.equal(connectionStatus.logo, "/providers/openai.svg");
    assert.equal(
      connectionStatus.visibleAlerts,
      0,
      "A successful test uses only the connection badge",
    );
    assert.equal(
      connectionStatus.feedbackHeight,
      0,
      "Successful feedback leaves no empty box",
    );
    const savedConnection = `Object.keys(localStorage).filter(key=>key.startsWith('rushdino.provider-connection.v1.')).map(key=>JSON.parse(localStorage.getItem(key)).connected)`;
    assert.deepEqual(await evaluate(savedConnection), [true]);
    await evaluate(`(()=>{
      const realFetch=window.fetch;
      window.fetch=(input,init)=>{
        if(String(input).endsWith('/test-connection')){
          window.fetch=realFetch;
          return Promise.reject(new TypeError('Failed to fetch'));
        }
        return realFetch(input,init);
      };
    })()`);
    await providerAction("Test");
    await wait(
      `[...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API')?.querySelector('.settings-provider-feedback')?.textContent.includes("Couldn't reach RushDino")`,
      "a transport error is shown on the provider",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API').querySelector('.settings-provider-status[role="status"]').textContent.trim()`,
      ),
      "Connected",
      "A transport error does not mark the provider as failed",
    );
    assert.deepEqual(
      await evaluate(savedConnection),
      [true],
      "A transport error is not saved as a failed check",
    );
    await screenshot("provider-models-and-connection");
    pass(
      "Provider model browsing and real connection tests are separate actions",
    );
    await evaluate(`document.querySelector('a[href="/settings"]').click()`);
    await wait(
      `!!document.querySelector('input[name="failureLimit"]')`,
      "general appearance section",
    );
    await evaluate(
      `document.querySelector('a[href="/settings?section=providers"]').click()`,
    );
    await wait(
      `!![...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API' && node.querySelector('.settings-provider-status[role="status"]')?.textContent.trim()==='Connected')`,
      "connection badge survives section navigation",
    );
    await evaluate(`document.querySelector('a[href="/settings"]').click()`);
    await wait(
      `!!document.querySelector('input[name="failureLimit"]')`,
      "return to General",
    );
    await screenshot("settings-light");
    await click("Dark");
    await wait(
      `document.documentElement.dataset.theme === 'dark'`,
      "dark appearance",
    );
    await screenshot("settings-dark");
    await send("Page.reload");
    await wait(
      `document.documentElement.dataset.theme === 'dark' && document.querySelector('input[name="failureLimit"]')?.value === '4'`,
      "appearance retained",
    );
    await evaluate(
      `document.querySelector('a[href="/settings?section=providers"]').click()`,
    );
    await wait(
      `document.body.textContent.includes('Web smoke API')`,
      "provider retained after reload",
    );
    await wait(
      `!![...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API' && node.querySelector('.settings-provider-status[role="status"]')?.textContent.trim()==='Connected')`,
      "Connected is restored after reload without another test",
    );
    assert.equal(
      await evaluate(
        `performance.getEntriesByType('resource').filter(entry=>new URL(entry.name).pathname.endsWith('/test-connection')).length`,
      ),
      0,
      "Restoring Connected never makes an inference request",
    );
    await evaluate(`(()=>{
      const key=Object.keys(localStorage).find(key=>key.startsWith('rushdino.provider-connection.v1.'));
      localStorage.setItem(key,JSON.stringify({...JSON.parse(localStorage.getItem(key)),connected:false}));
    })()`);
    await send("Page.reload");
    await evaluate(
      `document.querySelector('a[href="/settings?section=providers"]')?.click()`,
    );
    await wait(
      `(()=>{
        const row=[...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API');
        const feedback=row?.querySelector('.settings-provider-feedback');
        return row?.querySelector('.settings-provider-status[role="status"]')?.textContent.trim()==='Connection failed'
          && !feedback.hidden && feedback.textContent.includes('The last connection test failed');
      })()`,
      "a restored failed check explains itself",
    );
    await evaluate(`(()=>{
      const key=Object.keys(localStorage).find(key=>key.startsWith('rushdino.provider-connection.v1.'));
      localStorage.setItem(key,JSON.stringify({...JSON.parse(localStorage.getItem(key)),connected:true}));
    })()`);
    pass(
      "Settings, provider creation, connection badges and appearance persist after reload",
    );

    assert.ok(
      await evaluate(
        `!!document.querySelector('section[aria-label="OpenRouter"]')`,
      ),
      "OpenRouter is discoverable before it is configured",
    );
    await menuAction("OpenRouter", "Add profile");
    await wait(
      `document.querySelector('[role="dialog"] input[name="default_model"]')?.value === 'openrouter/auto'`,
      "OpenRouter form defaults",
    );
    await input('[role="dialog"] input[name="name"]', "Web smoke OpenRouter");
    await input(
      '[role="dialog"] input[name="api_key"]',
      "sk-web-smoke-openrouter",
    );
    await input('[role="dialog"] input[name="base_url"]', fixtureApiUrl);
    await click("Save provider");
    await wait(
      `!!document.querySelector('[aria-label="Free models for Web smoke OpenRouter"]') && !document.querySelector('[role="dialog"]')`,
      "OpenRouter catalog is closed initially",
    );
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[aria-label="Free models · Web smoke OpenRouter"]')?.textContent.includes('Smoke Free')`,
      "live OpenRouter discovery metadata",
    );
    assert.ok(
      await evaluate(
        `(()=>{const text=document.querySelector('[aria-label="Free models · Web smoke OpenRouter"]').textContent;return text.includes('Stealth')&&!text.includes('Smoke Paid')})()`,
      ),
      "Free models include runtime metadata and exclude paid models",
    );
    assert.equal(
      await evaluate(
        `!!document.querySelector('[aria-label="Free models · Web smoke OpenRouter"] button')`,
      ),
      false,
      "Free models are browsable without choosing a chat model",
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[aria-label="Free models for Web smoke OpenRouter"]') && !document.querySelector('[role="dialog"]')`,
      "OpenRouter catalog dialog is closed after reload",
    );
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[aria-label="Free models · Web smoke OpenRouter"]')?.textContent.includes('Smoke Free')`,
      "OpenRouter catalog survives reload",
    );
    await click("Close dialog");
    const routerAction = (label) => menuAction("Web smoke OpenRouter", label);
    await routerAction("Edit…");
    await input(
      '[role="dialog"] input[name="default_model"]',
      "vendor/smoke-paid",
    );
    await click("Save provider");
    await wait(
      `document.querySelector('[role="group"][aria-label="Web smoke OpenRouter"]')?.textContent.includes('vendor/smoke-paid')`,
      "provider default model update persists",
    );
    await routerAction("Sync catalog");
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[aria-label="Free models · Web smoke OpenRouter"]')?.textContent.includes('Smoke Free')`,
      "OpenRouter catalog sync remains separate from connection testing",
    );
    assert.equal(
      await evaluate(
        `document.querySelector('[role="group"][aria-label="Web smoke OpenRouter"] .settings-provider-status[role="status"]').textContent.trim()`,
      ),
      "Not checked",
      "Catalog synchronization never marks an untested provider Connected",
    );
    await screenshot("settings-openrouter");
    await click("Close dialog");
    await routerAction("Sign in with OpenRouter");
    await click("Prepare sign-in");
    await wait(
      `document.querySelector('[role="dialog"] a')?.textContent === 'Open sign-in page'`,
      "OpenRouter sign-in link prepared",
    );
    assert.equal(
      new URL(
        await evaluate(`document.querySelector('[role="dialog"] a').href`),
      ).origin,
      "https://openrouter.ai",
    );
    await click("Cancel");
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "OpenRouter sign-in cancelled",
    );
    pass(
      "OpenRouter discovery, profile creation, catalog browsing, sync and sign-in preparation use real runtime endpoints",
    );

    await send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await evaluate(
      `history.pushState(null, "", '/chat'); window.dispatchEvent(new PopStateEvent("popstate"))`,
    );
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
    await click("Show runtime status");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('Runtime status')`,
      "mobile inspector visible",
    );
    await wait(
      `(()=>{const dialog=document.querySelector('[role="dialog"]');const box=dialog?.getBoundingClientRect();return !!box&&box.left>=0&&box.right<=innerWidth&&getComputedStyle(dialog).opacity==='1'})()`,
      "Inspector finishes opening inside the mobile viewport",
    );
    await screenshot("mobile-inspector");
    await click("Close runtime status");
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "mobile inspector finishes closing",
    );
    pass("Mobile inspector opens and closes independently of navigation");

    await evaluate(
      `document.querySelector('button[aria-label="Toggle sidebar"]').click()`,
    );
    await wait(
      `!!document.querySelector('[data-slot="sidebar"][data-mobile="true"]')?.checkVisibility()`,
      "mobile sidebar",
    );
    await screenshot("mobile-navigation");
    await evaluate(`document.querySelector('a[href="/agents"]').click()`);
    await wait(
      `!!document.querySelector('#agent-search') && !document.querySelector('[data-slot="sidebar"][data-mobile="true"]')?.checkVisibility()`,
      "mobile route closes sidebar",
    );
    pass(
      "Mobile layout has no overflow and navigation drawer closes on selection",
    );
    await send("Emulation.setDeviceMetricsOverride", {
      width: 1440,
      height: 900,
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
          process.argv.includes("--steering") ||
          process.argv.includes("--updates")
            ? { desktop: [1440, 900], mobile: [390, 640] }
            : process.argv.includes("--runtime-layout")
              ? {
                  desktop: [
                    [1259, 954],
                    [1024, 954],
                  ],
                  mobile: [390, 480],
                }
              : process.argv.includes("--context") ||
                  process.argv.includes("--settings-layout") ||
                  process.argv.includes("--tool-activity")
                ? { desktop: [1440, 900], mobile: [390, 480] }
                : process.argv.includes("--model-choice") ||
                    process.argv.includes("--scroll")
                  ? { desktop: [1440, 900] }
                  : { desktop: [1440, 900], mobile: [390, 844] },
      },
      null,
      2,
    ),
  );
} catch (error) {
  let captureError;
  try {
    await failureEvidence?.();
  } catch (capture) {
    captureError = capture.message;
  }
  await writeFile(
    join(output, "failure.json"),
    JSON.stringify(
      { error: error.message, captureError, results, exceptions },
      null,
      2,
    ),
  );
  throw error;
} finally {
  socket?.close();
  browser.kill("SIGTERM");
  await new Promise((resolveExit) => {
    if (browser.exitCode !== null || browser.signalCode !== null) resolveExit();
    else browser.once("exit", resolveExit);
  });
  await rm(temporary, { recursive: true, force: true });
}
