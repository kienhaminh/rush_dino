import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";
import { createSelectHelpers } from "./select-helpers.mjs";
import { browserExpression } from "./browser-expression.mjs";

const base = process.argv[2];
const output = resolve(process.argv[3] ?? "../dist/web-smoke/tasks");
if (!base) {
  throw new Error(
    "Usage: bun scripts/smoke-tasks.mjs <gateway-url> <evidence-dir>",
  );
}
const upstream = process.env.RUSHDINO_WEB_SMOKE_UPSTREAM;
if (!upstream) throw new Error("Missing test provider URL from smoke.py");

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
    // The launch link starts the gateway's browser session before the first navigation.
    process.env.RUSHDINO_WEB_LAUNCH_URL ?? "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
browser.stderr.on("data", (data) => process.stderr.write(data));
let socket;
const pending = new Map();
const exceptions = [];
let sequence = 0;
let send;
let evaluate;
let plannerGateReleased = false;
const pause = (milliseconds) =>
  new Promise((done) => setTimeout(done, milliseconds));

const providerControl = async (path) => {
  const response = await fetch(`${upstream}${path}`);
  if (!response.ok) {
    throw new Error(
      `Provider fixture control ${path} returned ${response.status}`,
    );
  }
  return response.json();
};

const releasePlanner = async () => {
  if (plannerGateReleased) return;
  await providerControl("/__test/release-task-planner");
  plannerGateReleased = true;
};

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
      expression: browserExpression(expression),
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
      await pause(100);
    }
    throw new Error(`Timed out: ${label}`);
  };
  const click = async (label) => {
    const activeRoot = `(()=>{const dialogs=[...document.querySelectorAll('[role="dialog"][data-open]')].filter(item=>item.checkVisibility());return dialogs.at(-1)??document})()`;
    const control = `(()=>{const root=${activeRoot};return [...root.querySelectorAll('button,a,summary')].find(item=>(item.textContent.trim()===${JSON.stringify(label)}||item.textContent.trim().includes(${JSON.stringify(label)})||item.getAttribute('aria-label')===${JSON.stringify(label)})&&item.checkVisibility()&&!item.disabled)})()`;
    await wait(
      `(()=>{const node=${control};if(!node)return false;node.click();return true})()`,
      `successful click on visible enabled control: ${label}`,
      5000,
    );
  };
  const openTask = async (title) => {
    const card = `[...document.querySelectorAll('.aic__card')].find(item=>item.querySelector('.aic__title')?.textContent.trim()===${JSON.stringify(title)})`;
    await wait(
      `(()=>{const node=${card};if(!node)return false;if(!node.hasAttribute('data-open'))node.querySelector('.aic__card-main').click();return true})()`,
      `inbox card opens: ${title}`,
    );
    await wait(
      `(()=>{const node=${card};const link=node?.hasAttribute('data-open')&&[...node.querySelectorAll('.aic__actions a')].find(item=>item.textContent.trim()==='Open');if(!link)return false;link.click();return true})()`,
      `open Task detail: ${title}`,
    );
  };
  const input = async (selector, value) => {
    const activeRoot = `(()=>{const dialogs=[...document.querySelectorAll('[role="dialog"][data-open]')].filter(item=>item.checkVisibility());return dialogs.at(-1)??document})()`;
    await wait(
      `!!${activeRoot}.querySelector(${JSON.stringify(selector)})`,
      `Field ready: ${selector}`,
    );
    assert.ok(
      await evaluate(
        `(()=>{const root=${activeRoot};const node=root.querySelector(${JSON.stringify(selector)});if(!node)return false;const prototype=node instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:node instanceof HTMLSelectElement?HTMLSelectElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(prototype,'value').set.call(node,${JSON.stringify(value)});node.dispatchEvent(new Event(node instanceof HTMLSelectElement?'change':'input',{bubbles:true}));return true})()`,
      ),
      `Field exists: ${selector}`,
    );
  };
  const select = createSelectHelpers({ send, evaluate, wait });
  const chooseWorkflow = async (name) => {
    const clickCenter = async (expression) => {
      const point = await evaluate(
        `(()=>{const node=${expression};if(!node)return null;node.scrollIntoView({block:'nearest'});const r=node.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2}})()`,
      );
      assert.ok(point, `Workflow control exists: ${name}`);
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...point });
      await send("Input.dispatchMouseEvent", {
        type: "mousePressed",
        button: "left",
        clickCount: 1,
        ...point,
      });
      await send("Input.dispatchMouseEvent", {
        type: "mouseReleased",
        button: "left",
        clickCount: 1,
        ...point,
      });
    };
    const trigger = `document.querySelector('[aria-label="Workflow"]')`;
    const option = `(()=>{const list=document.getElementById(${trigger}?.getAttribute('aria-controls'));return [...(list?.querySelectorAll('[role="option"]')??[])].find(node=>node.textContent.trim().startsWith(${JSON.stringify(name)}))})()`;
    await clickCenter(trigger);
    await wait(
      `${trigger}?.getAttribute('aria-expanded')==='true'&&!!${option}`,
      "Workflow option appears",
    );
    await clickCenter(option);
    await wait(
      `document.querySelector('[aria-label="Workflow"]')?.textContent.includes(${JSON.stringify(name)})`,
      "approved Workflow is selected",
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
  const api = (path, { method = "GET", body } = {}) =>
    evaluate(
      `(async()=>{const r=await fetch(${JSON.stringify(path)},${JSON.stringify({ method, ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) })});const raw=await r.text();let v;try{v=raw?JSON.parse(raw):null}catch{v=raw}if(!r.ok)throw new Error(r.status+': '+JSON.stringify(v));return v})()`,
    );
  const taskDetail = (id) => api(`/api/tasks/${encodeURIComponent(id)}`);
  const waitTaskState = async (id, state, timeout = 90000) => {
    const path = JSON.stringify(`/api/tasks/${encodeURIComponent(id)}`);
    await wait(
      `(async()=>{const r=await fetch(${path});if(!r.ok)return false;return (await r.json()).state===${JSON.stringify(state)}})()`,
      `Task reaches ${state}`,
      timeout,
    );
    return taskDetail(id);
  };
  const mobileNoOverflow = async (label) => {
    assert.equal(
      await evaluate("document.documentElement.scrollWidth > innerWidth"),
      false,
      `${label}: no horizontal page overflow`,
    );
  };

  await send("Page.enable");
  await send("Runtime.enable");
  await send("Network.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });

  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `!!document.querySelector('[aria-label="Workflows"]')`,
    "Workflows catalog",
  );
  const criteria = ["Analysis is complete."];
  const analysis = await api("/api/processes", {
    method: "POST",
    body: {
      expectedVersion: 0,
      name: "Analysis",
      purpose: "Analyze the request.",
      instructions: "Analyze the request.",
      completionCriteria: criteria,
      enabled: true,
      maxNodes: 4,
      mode: "adaptive",
      validator: {
        source: `const [nodeId, output] = Object.entries(input.inputs.outputs ?? {})[0] ?? [];
const passed = typeof output === "string" && output.includes("web-smoke-task-generated-node-output");
return {passed, summary: passed ? "Analysis is complete." : "Analysis is incomplete.", criteria: input.criteria.map(criterion => ({criterion, passed, evidence: passed ? [{nodeId, quote: "web-smoke-task-generated-node-output"}] : []}))};`,
        criteria,
      },
    },
  });
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Analysis')&&document.body.innerText.includes('Version 1')`,
    "created Analysis Workflow",
  );
  const project = await api("/api/projects", {
    method: "POST",
    body: { name: "Tasks browser smoke", path: temporary },
  });
  const registeredAgentIds = (await api("/api/agents")).items.map(
    (agent) => agent.id,
  );
  assert.ok(
    registeredAgentIds.length > 0,
    "Runtime has registered Agents to plan with",
  );
  assert.ok(analysis.id, "Analysis Workflow is created");
  assert.equal(analysis.version, 1);
  const editedInstructions = `${analysis.instructions}\nweb-smoke-process-version-two`;
  assert.ok(
    await evaluate(
      `(()=>{const card=[...document.querySelectorAll('article')].find(node=>node.innerText.includes('Analysis')&&node.innerText.includes('Version 1'));const button=[...card?.querySelectorAll('button')??[]].find(node=>node.textContent.trim()==='Edit');button?.click();return !!button})()`,
    ),
    "Analysis Workflow has an edit control",
  );
  await input("#workflow-instructions", editedInstructions);
  await click("Save Workflow");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Version 2')&&document.body.innerText.includes('web-smoke-process-version-two')`,
    "new Workflow revision appears in catalog",
  );
  const revisedProcess = (await api("/api/processes")).items.find(
    (process) => process.id === analysis.id,
  );
  assert.equal(revisedProcess.version, 2);
  assert.equal(revisedProcess.instructions, editedInstructions);
  await api(`/api/processes/${encodeURIComponent(analysis.id)}/approve`, {
    method: "POST",
    body: { expectedVersion: revisedProcess.version },
  });
  await screenshot("tasks-process-catalog-revision");

  await send("Page.navigate", { url: `${base}/inbox` });
  await wait(
    `document.body.innerText.includes('Your inbox is empty')`,
    "Agent inbox route after navigation",
  );
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Your inbox is empty')`,
    "empty Agent inbox",
  );
  await click("New task");
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')`,
    "new Task editor",
  );
  const projectChoices = await select.optionLabels(
    '[aria-label="Task Project"]',
  );
  assert.ok(
    projectChoices.includes(project.name),
    "fixture Project is selectable in the Task editor",
  );
  assert.equal(
    await evaluate(`!!document.querySelector('[aria-label="Task Agent"]')`),
    false,
    "Task editor does not require choosing a fixed Agent",
  );
  await select.chooseOption('[aria-label="Task Project"]', project.name);
  await input(
    '[aria-label="Task request"]',
    "Browser task draft. Create a result that demonstrates dynamic Task planning.",
  );
  await input('[aria-label="Criterion 1"]', "The Task draft is saved.");
  await click("Use a workflow");
  const preferredWorkflowChoices = await select.optionLabels(
    '[aria-label="Workflow"]',
  );
  const analysisChoice = preferredWorkflowChoices.find((choice) =>
    choice.startsWith(analysis.name),
  );
  assert.ok(analysisChoice, "Analysis Workflow is available as a preference");
  await chooseWorkflow(analysis.name);
  await click("Coordinator decides");
  await click("Save as draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task draft')`,
    "created Task draft appears in the Agent inbox",
  );
  let created = (
    await api(`/api/tasks?projectId=${encodeURIComponent(project.id)}`)
  ).items.find((task) => task.title === "Browser task draft");
  assert.ok(created, "Task is created through the UI and saved by the server");
  assert.equal(created.state, "draft");
  assert.equal(
    created.request,
    "Browser task draft. Create a result that demonstrates dynamic Task planning.",
  );
  assert.deepEqual(created.criteria, ["The Task draft is saved."]);
  assert.equal(created.projectId, project.id);
  assert.equal(created.preferredProcessId, null);
  assert.equal(created.workflowSelection, "auto");

  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Browser task draft')`,
    "created draft survives browser reload",
  );
  await openTask("Browser task draft");
  await wait(
    `(location.pathname + location.search).includes(${JSON.stringify(`/tasks/${created.id}`)})&&!document.querySelector('.aic')&&document.body.innerText.includes('Workflow history')&&document.body.innerText.includes('Browser task draft. Create a result that demonstrates dynamic Task planning.')`,
    "Task detail shows the saved request",
  );
  await click("Edit draft");
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')`,
    "draft editor is available from detail",
  );

  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 600,
    deviceScaleFactor: 1,
    mobile: false,
  });
  for (let i = 2; i <= 5; i++) {
    await click("Add criterion");
    await wait(
      `!!document.querySelector('[aria-label="Criterion ${i}"]')`,
      `criterion ${i} appears`,
    );
  }
  const form = '[aria-label="Task form"]';
  await wait(
    `(()=>{const e=document.querySelector('${form}');return !!e&&e.scrollHeight>e.clientHeight})()`,
    "Task editor has scrollable content at 390x600",
  );
  const formBounds = await evaluate(
    `(()=>{const e=document.querySelector('${form}');const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`,
  );
  await send("Input.synthesizeScrollGesture", {
    ...formBounds,
    yDistance: -450,
    speed: 1000,
    gestureSourceType: "mouse",
  });
  await wait(
    `document.querySelector('${form}').scrollTop>0`,
    "wheel scrolls Task editor",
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
  await wait(
    `document.querySelector('${form}').scrollTop>0`,
    "keyboard scrolls Task editor",
  );
  assert.ok(
    await evaluate(
      `(()=>{const dialog=document.querySelector('[role="dialog"]');const footer=dialog?.querySelector('footer');const r=footer?.getBoundingClientRect();const button=footer?.querySelector('button[type="submit"]');return !!r&&r.top>=0&&r.bottom<=innerHeight&&!!button&&button.checkVisibility()})()`,
    ),
    "Save draft footer stays reachable at 390x600",
  );
  await mobileNoOverflow("Task editor at 390x600");
  await screenshot("tasks-mobile-editor");
  for (let i = 5; i >= 2; i--) {
    await click(`Remove criterion ${i}`);
    await wait(
      `!document.querySelector('[aria-label="Criterion ${i}"]')`,
      `criterion ${i} is removed`,
    );
  }

  await input(
    '[aria-label="Task request"]',
    "Browser task dynamic phase. web-smoke-task-success: create and verify the requested result.",
  );
  await input(
    '[aria-label="Criterion 1"]',
    "The completed Task result includes generated evidence.",
  );
  await click("Use a workflow");
  await chooseWorkflow(analysis.name);
  assert.equal(
    await evaluate(`!!document.querySelector('[aria-label="Task Agent"]')`),
    false,
    "Editing a Task still has no fixed Agent assignment",
  );
  await click("Save draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task dynamic phase')`,
    "edited Task draft is saved",
  );
  const edited = await taskDetail(created.id);
  assert.equal(edited.version, 1);
  assert.equal(edited.title, "Browser task dynamic phase");
  assert.equal(
    edited.request,
    "Browser task dynamic phase. web-smoke-task-success: create and verify the requested result.",
  );
  assert.deepEqual(edited.criteria, [
    "The completed Task result includes generated evidence.",
  ]);
  assert.equal(edited.preferredProcessId, analysis.id);
  assert.equal(edited.workflowSelection, "pinned");

  await send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Browser task dynamic phase')&&document.body.innerText.includes('Browser task dynamic phase. web-smoke-task-success: create and verify the requested result.')`,
    "edited request survives reload",
  );
  await click("Start task");
  const completed = await waitTaskState(created.id, "completed");
  assert.equal(completed.phases.length, 1);
  assert.equal(completed.phases[0].process.id, analysis.id);
  assert.equal(completed.phases[0].process.version, 2);
  assert.equal(completed.phases[0].state, "completed");
  assert.ok(
    completed.phases[0].workflowId,
    "Planner created a child execution",
  );
  assert.equal(completed.result, "Analysis is complete.");
  const child = await api(
    `/api/workflows/${encodeURIComponent(completed.phases[0].workflowId)}`,
  );
  assert.equal(child.state, "completed");
  assert.ok(
    child.graph.nodes.some((node) => node.id === "adaptive_result"),
    "Real child execution contains the planner-generated node",
  );
  const generatedNode = child.graph.nodes.find(
    (node) => node.id === "adaptive_result",
  );
  assert.equal(generatedNode.capability, "script");
  assert.ok(
    child.attempts.some(
      (attempt) =>
        attempt.nodeId === "adaptive_result" &&
        attempt.status === "succeeded" &&
        attempt.output.includes("web-smoke-task-generated-node-output"),
    ),
    "Generated node output is persisted by the real runtime",
  );
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Workflow history')&&document.body.innerText.includes('Script batches')&&document.body.innerText.includes('web-smoke-task-generated-node-output')&&document.body.innerText.includes('Analysis is complete.')`,
    "detail renders phase history, generated output and completed result",
    20000,
  );
  assert.ok(
    await evaluate(
      `([...document.querySelectorAll('a')].some(node=>node.href.includes(${JSON.stringify(`/workflows/${completed.phases[0].workflowId}`)})&&node.innerText.includes('Open execution audit')))`,
    ),
    "Task history links to the execution audit",
  );
  await screenshot("tasks-desktop-completed");

  await click("Tasks");
  await wait(
    `(location.pathname + location.search).endsWith('/inbox')&&document.body.innerText.includes('Browser task dynamic phase')`,
    "return to Agent inbox",
  );
  await click("New task");
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')`,
    "cancellation Task editor",
  );
  await select.chooseOption('[aria-label="Task Project"]', project.name);
  await input(
    '[aria-label="Task request"]',
    "Browser task cancellation. Cancel while the provider is holding the planning request.",
  );
  await input(
    '[aria-label="Criterion 1"]',
    "No child execution starts after cancellation.",
  );
  await click("Use a workflow");
  await chooseWorkflow(analysis.name);
  await click("Save as draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser task cancellation')`,
    "cancellation Task draft appears",
  );
  await evaluate(
    `[...document.querySelectorAll('.aic__card')].find(item=>item.querySelector('.aic__title')?.textContent.trim()==='Browser task dynamic phase')?.querySelector('.aic__card-main').click()`,
  );
  await wait(
    `!!document.querySelector('.aic__card[data-status="done"][data-open] .aic__steps li')`,
    "completed inbox card unfolds its phase timeline",
  );
  await pause(500);
  await screenshot("tasks-inbox-board");
  const cancellation = (
    await api(`/api/tasks?projectId=${encodeURIComponent(project.id)}`)
  ).items.find((task) => task.title === "Browser task cancellation");
  assert.ok(cancellation, "Cancellation Task is persisted");
  assert.equal(
    cancellation.preferredProcessId,
    analysis.id,
    "Cancellation regression uses the approved Analysis Workflow",
  );
  assert.equal(cancellation.workflowSelection, "pinned");
  await openTask("Browser task cancellation");
  await wait(
    `(location.pathname + location.search).includes(${JSON.stringify(`/tasks/${cancellation.id}`)})`,
    "cancellation Task detail",
  );
  await click("Start task");
  await wait(
    `document.body.innerText.includes('Planning')`,
    "Task enters the planning state",
  );
  const gateDeadline = Date.now() + 20000;
  while (Date.now() < gateDeadline) {
    const gate = await providerControl("/__test/task-planner-started");
    if (gate.started) break;
    await pause(50);
  }
  assert.equal(
    (await providerControl("/__test/task-planner-started")).started,
    true,
    "Task planner is held at the controlled provider boundary",
  );
  try {
    await click("Cancel task");
    const cancelled = await waitTaskState(cancellation.id, "cancelled", 20000);
    assert.equal(cancelled.phases.length, 1);
    assert.equal(cancelled.phases[0].workflowId, null);
    assert.equal(cancelled.phases[0].state, "cancelled");
    await wait(
      `document.body.innerText.includes('Cancelled')`,
      "cancelled state is visible in Task detail",
    );
    await screenshot("tasks-desktop-cancelled-during-planning");
  } finally {
    await releasePlanner();
  }
  const settledDeadline = Date.now() + 20000;
  while (Date.now() < settledDeadline) {
    if ((await providerControl("/__test/task-planner-settled")).settled) break;
    await pause(50);
  }
  assert.equal(
    (await providerControl("/__test/task-planner-settled")).settled,
    true,
    "Held planner response settles after cancellation",
  );
  const afterPlanner = await taskDetail(cancellation.id);
  assert.equal(afterPlanner.state, "cancelled");
  assert.equal(afterPlanner.phases[0].workflowId, null);

  await click("Tasks");
  await wait(
    `(location.pathname + location.search).endsWith('/inbox')&&document.querySelectorAll('.aic__card').length>=2`,
    "Agent inbox lists every Task",
  );
  const laneColumns = `getComputedStyle(document.querySelector('.aic__lanes')).gridTemplateColumns.split(' ').length`;
  assert.equal(await evaluate(laneColumns), 3, "Board shows three lanes");
  await click("List");
  await wait(
    `document.querySelector('.aic')?.dataset.view==='list'&&${laneColumns}===1`,
    "List stacks the lanes",
  );
  await evaluate(
    `[...document.querySelectorAll('.aic__card')].find(item=>item.dataset.status==='cancelled')?.querySelector('.aic__card-main').click()`,
  );
  await wait(
    `!!document.querySelector('.aic__card[data-status="cancelled"][data-open]')`,
    "cancelled inbox card unfolds",
  );
  await pause(500);
  await screenshot("tasks-inbox-list");
  await click("Board");
  await wait(
    `document.querySelector('.aic')?.dataset.view==='board'`,
    "Board view restores",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 800,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `${laneColumns}===1&&document.querySelector('[aria-label="Layout"]')?.checkVisibility()`,
    "narrow inbox shows a single column and accessible layout switch",
  );
  await mobileNoOverflow("Agent inbox at 390x800");
  await pause(500);
  await screenshot("tasks-mobile-inbox");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });

  assert.deepEqual(exceptions, []);
  await writeFile(
    join(output, "tasks-result.json"),
    JSON.stringify(
      {
        status: "passed",
        project: project.id,
        registeredAgentIds,
        process: {
          id: revisedProcess.id,
          version: revisedProcess.version,
        },
        created,
        edited,
        completed: {
          id: completed.id,
          state: completed.state,
          phase: completed.phases[0],
          result: completed.result,
          childWorkflowId: child.id,
          capability: generatedNode.capability,
        },
        cancellation: {
          id: cancellation.id,
          state: "cancelled",
          childWorkflowId: null,
        },
        viewport: { width: 390, height: 600 },
        mobileEditor:
          "wheel and keyboard scroll; footer visible; no horizontal overflow",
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
  try {
    await releasePlanner();
  } catch {
    // Preserve the original failure while releasing a held mock provider.
  }
  socket?.close();
  if (browser.exitCode === null && browser.signalCode === null) {
    const exited = new Promise((done) => browser.once("exit", done));
    browser.kill("SIGTERM");
    await exited;
  }
  await rm(temporary, { recursive: true, force: true });
}
