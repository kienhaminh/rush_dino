import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";

const base = process.argv[2];
const output = resolve(process.argv[3] ?? "../dist/web-smoke/workflows");
if (!base) {
  throw new Error(
    "Usage: bun scripts/smoke-tasks.mjs <gateway-url> <evidence-dir>",
  );
}
await mkdir(output, { recursive: true });
const temporary = await mkdtemp(join(tmpdir(), "rushdino-web-tasks-"));
const listener = createServer();
await new Promise((done) => listener.listen(0, "127.0.0.1", done));
const port = listener.address().port;
await new Promise((done) => listener.close(done));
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
browser.stderr.on("data", (data) => process.stderr.write(data));
let socket;
const pending = new Map();
const exceptions = [];
const detailRequests = [];
let sequence = 0;
let send;
let evaluate;
const pause = (milliseconds) =>
  new Promise((done) => setTimeout(done, milliseconds));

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
  socket.addEventListener("message", (event) => {
    const frame = JSON.parse(event.data);
    if (
      frame.method === "Network.requestWillBeSent" &&
      /\/api\/workflows\/work_[^/?]+$/.test(frame.params.request.url) &&
      frame.params.request.method === "GET"
    )
      detailRequests.push(frame.params.request.url);
    if (frame.method === "Runtime.exceptionThrown") {
      exceptions.push(frame.params.exceptionDetails.text);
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
  send = (method, params = {}) =>
    new Promise((resolveSend, reject) => {
      const id = ++sequence;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`${method} timed out`));
      }, 30000);
      pending.set(id, { resolve: resolveSend, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  evaluate = async (expression) => {
    const result = await send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (result.exceptionDetails) {
      throw new Error(
        result.exceptionDetails.exception?.description ??
          result.exceptionDetails.text,
      );
    }
    return result.result.value;
  };
  const wait = async (expression, label, timeout = 20000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(`Promise.resolve(${expression}).then(Boolean)`))
        return;
      await pause(150);
    }
    throw new Error(`Timed out: ${label}`);
  };
  const click = async (label) => {
    const clicked = await evaluate(
      `(()=>{const node=[...document.querySelectorAll('button,a,summary')].find(item=>(item.textContent.trim()===${JSON.stringify(label)}||item.textContent.trim().includes(${JSON.stringify(label)})||item.getAttribute('aria-label')===${JSON.stringify(label)})&&item.checkVisibility()&&!item.disabled);node?.click();return !!node})()`,
    );
    assert.ok(clicked, `Visible enabled control: ${label}`);
  };
  const input = async (selector, value) => {
    await wait(
      `!!document.querySelector(${JSON.stringify(selector)})`,
      `Field ready: ${selector}`,
    );
    assert.ok(
      await evaluate(
        `(()=>{const node=document.querySelector(${JSON.stringify(selector)});if(!node)return false;const prototype=node instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:node instanceof HTMLSelectElement?HTMLSelectElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(prototype,'value').set.call(node,${JSON.stringify(value)});node.dispatchEvent(new Event(node instanceof HTMLSelectElement?'change':'input',{bubbles:true}));return true})()`,
      ),
      `Field exists: ${selector}`,
    );
  };
  const screenshot = async (name) => {
    const result = await send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
    });
    await writeFile(
      join(output, `${name}.png`),
      Buffer.from(result.data, "base64"),
    );
  };
  const api = (path, body) =>
    evaluate(
      `(async()=>{const r=await fetch(${JSON.stringify(path)},${body ? JSON.stringify({ method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) : "{}"});const v=await r.json();if(!r.ok)throw new Error(JSON.stringify(v));return v})()`,
    );
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Network.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.navigate", { url: `${base}/#/tasks` });
  await wait(
    `document.body.innerText.includes('No tasks match')`,
    "empty Tasks",
  );
  const project = await api("/api/projects", {
    name: "Tasks browser smoke",
    path: temporary,
  });
  const agents = (await api("/api/agents")).items;
  assert.ok(agents.length >= 2);
  await send("Page.reload");
  await wait(
    `!!document.querySelector('[aria-label="Filter Project"] option[value="${project.id}"]')`,
    "existing Project loaded",
  );
  const fill = async (title, instructions) => {
    await input('[aria-label="Title / objective"]', title);
    await input('[aria-label="Task Project"]', project.id);
    await input('[aria-label="Task Agent"]', agents[0].id);
    await input('[aria-label="Instructions"]', instructions);
    await input(
      '[aria-label="Acceptance criteria"]',
      "The output is available",
    );
  };
  await click("New task");
  await fill("Browser task draft", "web-smoke-task-success");
  await click("Save draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task draft')`,
    "saved draft",
  );
  const created = (await api("/api/workflows")).items.find(
    (t) => t.objective === "Browser task draft",
  );
  assert.equal(created.projectId, project.id);
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Browser task draft')`,
    "draft survives reload",
  );
  await click("Edit draft");
  await input('[aria-label="Title / objective"]', "Browser task edited");
  await input('[aria-label="Task Agent"]', agents[1].id);
  assert.equal(
    await evaluate(
      `document.querySelector('[aria-label="Task Project"]').disabled`,
    ),
    true,
  );
  await click("Save draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task edited')`,
    "revision saved",
  );
  const edited = await api("/api/workflows/" + created.workflowId);
  assert.equal(edited.graph.nodes[0].agentId, agents[1].id);
  assert.notEqual(edited.revisionId, created.revisionId);
  await click("Start");
  await wait(
    `(async()=>{const r=await fetch('/api/workflows/${created.workflowId}');return (await r.json()).state==='completed'})()`,
    "real isolated session completes",
    90000,
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('section[aria-label="Done"] [data-task-id="${created.workflowId}"]')`,
    "persisted Done",
  );
  const collapsedRequests = detailRequests.length;
  await pause(3400);
  assert.equal(
    detailRequests.length,
    collapsedRequests,
    "Collapsed result cards do not poll Workflow details",
  );
  await click("Result / error");
  await wait(
    `document.querySelector('[data-task-id="${created.workflowId}"] details').innerText.includes('web-smoke-task-persisted-output')`,
    "Agent result is rendered",
  );
  const visibleResult = await evaluate(
    `document.querySelector('[data-task-id="${created.workflowId}"] details').innerText`,
  );
  assert.ok(
    !visibleResult.includes('\"passed\"') &&
      !visibleResult.includes('\"criteria\"'),
    "Card shows Agent output, not verifier JSON",
  );
  const completed = await api("/api/workflows/" + created.workflowId);
  assert.ok(
    completed.attempts.some(
      (a) =>
        a.nodeId === "task" &&
        a.status === "succeeded" &&
        a.output.includes("web-smoke-task-persisted-output"),
    ),
  );
  await screenshot("tasks-desktop-success");
  await click("New task");
  await fill("Browser task failure", "web-smoke-task-failure");
  await click("Save draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task failure')`,
    "failure draft",
  );
  const failure = (await api("/api/workflows")).items.find(
    (t) => t.objective === "Browser task failure",
  );
  await click("Start");
  await wait(
    `(async()=>{const r=await fetch('/api/workflows/${failure.workflowId}');return (await r.json()).state==='failed'})()`,
    "persisted failure",
    90000,
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('section[aria-label="Needs attention"] [data-task-id="${failure.workflowId}"]')`,
    "failed not Done",
  );
  await evaluate(
    `document.querySelector('[data-task-id="${failure.workflowId}"] summary').click()`,
  );
  const failed = await api("/api/workflows/" + failure.workflowId);
  assert.ok(failed.attempts.some((a) => a.error));
  await screenshot("tasks-desktop-failure");
  // Filter requests go to the real server, not a sliced client list.
  await input('[aria-label="Filter Agent"]', agents[1].id);
  await wait(
    `!document.querySelector('[data-task-id="${failure.workflowId}"]')`,
    "Agent filter",
  );
  await input('[aria-label="Filter Agent"]', "");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 500,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `!!document.querySelector('[data-task-id="${failure.workflowId}"]')`,
    "mobile board",
  );
  const overflow = () =>
    evaluate("document.documentElement.scrollWidth > innerWidth");
  assert.equal(await overflow(), false, "No horizontal page overflow");
  const board = '[aria-label="Task board"]';
  const bounds = await evaluate(
    `(()=>{const e=document.querySelector('${board}');e.scrollTop=0;const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    ...bounds,
    deltaX: 0,
    deltaY: 400,
  });
  await pause(400);
  assert.ok(
    await evaluate(`document.querySelector('${board}').scrollTop>0`),
    "Wheel scrolls board",
  );
  await evaluate(
    `document.querySelector('${board}').focus();document.querySelector('${board}').scrollTop=0`,
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "End",
    code: "End",
    windowsVirtualKeyCode: 35,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "End",
    code: "End",
    windowsVirtualKeyCode: 35,
  });
  await pause(400);
  assert.ok(
    await evaluate(`document.querySelector('${board}').scrollTop>0`),
    "Keyboard scrolls board",
  );
  await screenshot("tasks-mobile-board");
  await click("New task");
  const form = '[aria-label="Task form"]';
  const formBounds = await evaluate(
    `(()=>{const e=document.querySelector('${form}');const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    ...formBounds,
    deltaX: 0,
    deltaY: 500,
  });
  await pause(400);
  assert.ok(
    await evaluate(`document.querySelector('${form}').scrollTop>0`),
    "Wheel scrolls modal form",
  );
  await evaluate(
    `document.querySelector('${form}').focus();document.querySelector('${form}').scrollTop=0`,
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "End",
    code: "End",
    windowsVirtualKeyCode: 35,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "End",
    code: "End",
    windowsVirtualKeyCode: 35,
  });
  await pause(400);
  assert.ok(
    await evaluate(`document.querySelector('${form}').scrollTop>0`),
    "Keyboard scrolls modal form",
  );
  assert.ok(
    await evaluate(
      `(()=>{const r=document.querySelector('[role="dialog"] footer').getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight})()`,
    ),
    "Footer reachable at 390x500",
  );
  assert.equal(await overflow(), false);
  await screenshot("tasks-mobile-form");
  await click("Cancel");
  assert.deepEqual(exceptions, []);
  await writeFile(
    join(output, "tasks-result.json"),
    JSON.stringify(
      {
        status: "passed",
        created,
        edited,
        completed,
        failed,
        scroll: "wheel and keyboard board/form",
        viewport: { width: 390, height: 500 },
      },
      null,
      2,
    ),
  );
} catch (error) {
  console.error(error);
  try {
    if (socket?.readyState === WebSocket.OPEN) {
      const result = await send("Page.captureScreenshot", { format: "png" });
      await writeFile(
        join(output, "failure.png"),
        Buffer.from(result.data, "base64"),
      );
      const body = await evaluate("document.body.innerText");
      await writeFile(join(output, "failure-dom.txt"), body);
      const links = await evaluate(
        `([...document.querySelectorAll('a,[role="link"]')].map(node=>({tag:node.tagName,role:node.getAttribute('role'),text:node.innerText,href:node.getAttribute('href')})))`,
      );
      await writeFile(
        join(output, "failure-links.json"),
        `${JSON.stringify(links, null, 2)}\n`,
      );
    }
  } catch {
    // Preserve the original browser failure if evidence capture also fails.
  }
  throw error;
} finally {
  socket?.close();
  if (browser.exitCode === null && browser.signalCode === null) {
    const exited = new Promise((done) => browser.once("exit", done));
    browser.kill("SIGTERM");
    await exited;
  }
  await rm(temporary, { recursive: true, force: true });
}
