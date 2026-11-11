import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";
import { createSelectHelpers } from "./select-helpers.mjs";
import { browserExpression } from "./browser-expression.mjs";

const base = process.argv[2];
const output = resolve(process.argv[3] ?? "../dist/web-smoke/script-workflows");
const upstream = process.env.RUSHDINO_WEB_SMOKE_UPSTREAM;
if (!base) {
  throw new Error(
    "Usage: bun scripts/smoke-script-workflows.mjs <gateway-url> <evidence-dir>",
  );
}
if (!upstream) throw new Error("Missing test provider URL from smoke.py");

await mkdir(output, { recursive: true });
const temporary = await mkdtemp(join(tmpdir(), "rushdino-script-workflows-"));
const workspace = join(temporary, "workspace");
await mkdir(workspace);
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
    `--user-data-dir=${join(temporary, "browser")}`,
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
const consoleErrors = [];
let sequence = 0;
let send;
let evaluate;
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
    if (
      frame.method === "Log.entryAdded" &&
      ["error", "warning"].includes(frame.params.entry.level)
    ) {
      consoleErrors.push({
        text: frame.params.entry.text,
        url: frame.params.entry.url,
        source: frame.params.entry.source,
      });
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
  const activeRoot = `(()=>{const dialogs=[...document.querySelectorAll('[role="dialog"][data-open]')].filter(item=>item.checkVisibility());return dialogs.at(-1)??document})()`;
  const click = async (label) => {
    const expression = `(()=>{const root=${activeRoot};const nodes=[...root.querySelectorAll('button,a,summary')].filter(item=>item.checkVisibility()&&!item.disabled);const node=nodes.find(item=>item.textContent.trim()===${JSON.stringify(label)}||item.getAttribute('aria-label')===${JSON.stringify(label)})??nodes.find(item=>item.textContent.trim().includes(${JSON.stringify(label)}));node?.click();return !!node})()`;
    await wait(
      expression,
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
    await wait(
      `!!${activeRoot}.querySelector(${JSON.stringify(selector)})`,
      `Field ready: ${selector}`,
    );
    await wait(
      `(()=>{const field=${activeRoot}.querySelector(${JSON.stringify(selector)});return !!field&&(!(field instanceof HTMLSelectElement)||[...field.options].some(option=>option.value===${JSON.stringify(value)}))})()`,
      `Field option ready: ${selector}`,
    );
    assert.equal(
      await evaluate(
        `(()=>{const root=${activeRoot};const node=root.querySelector(${JSON.stringify(selector)});if(!node)return false;const prototype=node instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:node instanceof HTMLSelectElement?HTMLSelectElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(prototype,'value').set.call(node,${JSON.stringify(value)});node.dispatchEvent(new Event(node instanceof HTMLSelectElement?'change':'input',{bubbles:true}));return true})()`,
      ),
      true,
      `Field exists: ${selector}`,
    );
    await wait(
      `${activeRoot}.querySelector(${JSON.stringify(selector)})?.value===${JSON.stringify(value)}`,
      `Field updates: ${selector}`,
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
      `(async()=>{const r=await fetch(${JSON.stringify(path)},${JSON.stringify({ method, ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) })});const raw=await r.text();let value;try{value=raw?JSON.parse(raw):null}catch{value=raw}if(!r.ok)throw new Error(r.status+': '+JSON.stringify(value));return value})()`,
    );
  const taskDetail = (id) => api(`/api/tasks/${encodeURIComponent(id)}`);
  const waitTaskState = async (id, state, timeout = 90000) => {
    const path = JSON.stringify(`/api/tasks/${encodeURIComponent(id)}`);
    await wait(
      `(async()=>{const response=await fetch(${path});if(!response.ok)return false;const state=(await response.json()).state;return state===${JSON.stringify(state)}||['needs_attention','cancelled'].includes(state)})()`,
      `Task reaches ${state}`,
      timeout,
    );
    const detail = await taskDetail(id);
    if (detail.state !== state) {
      const executions = [];
      for (const phase of detail.phases ?? []) {
        for (const batch of phase.batches ?? []) {
          const workflow = await api(
            `/api/workflows/${encodeURIComponent(batch.workflowId)}`,
          );
          const audits = [];
          for (const attempt of workflow.attempts ?? []) {
            for (const execution of attempt.scriptExecutions ?? []) {
              if (execution.commandTaskId) {
                audits.push(
                  await api(
                    `/api/commands/v1/tasks/${encodeURIComponent(execution.commandTaskId)}/events`,
                  ),
                );
              }
              if (execution.commandTaskId && execution.executionId) {
                audits.push(
                  await api(
                    `/api/commands/v1/tasks/${encodeURIComponent(execution.commandTaskId)}/executions/${encodeURIComponent(execution.executionId)}`,
                  ),
                );
              }
            }
          }
          executions.push({ workflow, audits });
        }
      }
      await writeFile(
        join(output, "failed-task.json"),
        JSON.stringify({ detail, executions }, null, 2),
      );
    }
    assert.equal(detail.state, state, `Task state: ${JSON.stringify(detail)}`);
    return detail;
  };
  const noHorizontalOverflow = async (label) => {
    assert.equal(
      await evaluate("document.documentElement.scrollWidth > innerWidth"),
      false,
      `${label}: no horizontal page overflow`,
    );
  };

  await send("Page.enable");
  await send("Runtime.enable");
  await send("Log.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 800,
    deviceScaleFactor: 1,
    mobile: false,
  });

  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `!!document.querySelector('[aria-label="Workflows"]')&&[...document.querySelectorAll('button')].some(button=>button.textContent.includes('New Workflow'))`,
    "Workflows and create action",
  );
  const project = await api("/api/projects", {
    method: "POST",
    body: { name: "Script workflow browser smoke", path: workspace },
  });
  // This fixture writes through HTTP, outside React Query's UI mutations.
  // Reload so the sidebar and Task editor do not retain an empty Project cache.
  const beforeProjectReload = await evaluate("performance.timeOrigin");
  await send("Page.reload");
  await wait(
    `performance.timeOrigin!==${beforeProjectReload}&&document.readyState==='complete'&&!!document.querySelector('[aria-label="Workflows"]')`,
    "reload the catalog with the created Project",
  );
  const criteria = "The accepted result equals fixed-script-output.";
  await click("New Workflow");
  await wait(
    `!!document.querySelector('[aria-label="Workflow form"]')`,
    "script Workflow editor",
  );
  await input("#workflow-name", "Browser fixed script workflow");
  await input(
    "#workflow-purpose",
    "Return a deterministic result and verify it.",
  );
  await input(
    "#workflow-instructions",
    "Run the approved script and validate its result.",
  );
  await input("#workflow-criteria", criteria);
  await input("#workflow-max-steps", "1");
  await input("#workflow-step-0-name", "produce_result");
  await input(
    "#workflow-step-0-instructions",
    "Return the expected fixed result.",
  );
  await input("#workflow-step-0-outputs", "result:string");
  await input(
    "#workflow-step-0-source",
    'return { result: "fixed-script-output" };',
  );
  await input(
    "#workflow-step-0-validator-criteria",
    "The script output equals fixed-script-output.",
  );
  const validator = `const [nodeId, output] = Object.entries(input.inputs.outputs ?? {})[0] ?? [];
let candidate;
try { candidate = JSON.parse(output); } catch {}
const passed = candidate?.result === "fixed-script-output";
return {
  passed,
  summary: passed ? "The expected result was produced." : "The result did not match the expected value.",
  criteria: input.criteria.map((criterion) => ({
    criterion,
    passed,
    evidence: passed ? [{ nodeId, quote: output }] : [],
  })),
};`;
  await input("#workflow-step-0-validator-source", validator);
  const workflowValidator = `const [nodeId, output] = Object.entries(input.inputs.outputs ?? {})[0] ?? [];
let candidate;
try { candidate = JSON.parse(output); } catch {}
const passed = candidate?.result === "fixed-script-output";
return {
  passed,
  summary: passed ? "The accepted Workflow result matches the request." : "The accepted Workflow result did not match.",
  criteria: input.criteria.map((criterion) => ({
    criterion,
    passed,
    evidence: passed ? [{ nodeId, quote: output }] : [],
  })),
};`;
  await input("#workflow-validator-source", workflowValidator);
  await click("Save Workflow");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser fixed script workflow')&&document.body.innerText.includes('Approve version')`,
    "new script Workflow appears as a draft",
  );
  const processes = await api("/api/processes");
  const draft = processes.items.find(
    (process) => process.name === "Browser fixed script workflow",
  );
  assert.ok(draft, "Workflow definition is persisted from the form");
  assert.equal(draft.mode, "fixed");
  assert.equal(draft.reviewState, "draft");
  assert.equal(draft.enabled, true);
  assert.equal(draft.graph.schemaVersion, 4);
  assert.equal(draft.graph.nodes[0].capability, "script");
  assert.deepEqual(draft.graph.nodes[0].inputs, []);
  assert.deepEqual(draft.graph.nodes[0].outputs, []);
  assert.deepEqual(Object.keys(draft.graph.nodes[0].outputSchema.properties), [
    "result",
  ]);
  assert.ok(
    draft.graph.nodes[0].script.source.includes("fixed-script-output"),
    "Script source is preserved in the v4 graph",
  );
  assert.deepEqual(draft.graph.validator.criteria, [criteria]);
  assert.deepEqual(draft.graph.nodes[0].validator.criteria, [
    "The script output equals fixed-script-output.",
  ]);
  await screenshot("script-workflow-draft");
  await click("Approve version");
  await wait(
    `document.body.innerText.includes('Approved')&&document.body.innerText.includes('Browser fixed script workflow')`,
    "script Workflow version is approved",
  );
  const approved = (await api("/api/processes")).items.find(
    (process) => process.id === draft.id,
  );
  assert.equal(approved.reviewState, "approved");
  assert.equal(approved.version, draft.version);
  await screenshot("script-workflow-approved");

  // Editing only metadata must keep every graph setting the form cannot show.
  const closed = (properties) => ({
    type: "object",
    properties,
    required: Object.keys(properties),
    additionalProperties: false,
  });
  const preservedValidator = (nodeId, quote) =>
    `return {passed: true, summary: "ok", criteria: input.criteria.map((criterion) => ({criterion, passed: true, evidence: [{nodeId: ${JSON.stringify(nodeId)}, quote: ${JSON.stringify(quote)}}]}))};`;
  const preservedGraph = {
    schemaVersion: 4,
    objective: "Keep tuned graph settings.",
    criteria: [criteria],
    maxConcurrency: 1,
    input: { seed: "tuned-seed" },
    inputSchema: closed({ seed: { type: "string" } }),
    nodes: [
      {
        id: "seed",
        capability: "script",
        instructions: "Return the seed.",
        dependsOn: [],
        inputs: [],
        outputs: [],
        timeoutSeconds: 45,
        maxAttempts: 2,
        script: { source: 'return { token: "tuned-seed" };' },
        validator: {
          source: preservedValidator("seed", "tuned-seed"),
          criteria: ["The seed is returned."],
        },
        inputSchema: closed({}),
        outputSchema: closed({ token: { type: "string" } }),
      },
      {
        id: "consume",
        capability: "script",
        instructions: "Consume the token.",
        dependsOn: ["seed"],
        inputs: [],
        outputs: [],
        timeoutSeconds: 90,
        maxAttempts: 1,
        script: { source: "return { result: input.token };" },
        validator: {
          source: preservedValidator("consume", "tuned-seed"),
          criteria: ["The token is consumed."],
        },
        inputSchema: closed({ token: { type: "string" } }),
        outputSchema: closed({ result: { type: "string" } }),
      },
    ],
    edges: [
      { from: "__input", to: "seed", mappings: [] },
      {
        from: "seed",
        to: "consume",
        mappings: [{ fromPointer: "/token", toPointer: "/token" }],
      },
    ],
    validator: {
      source: preservedValidator("consume", "tuned-seed"),
      criteria: [criteria],
    },
  };
  const tuned = await api("/api/processes", {
    method: "POST",
    body: {
      expectedVersion: 0,
      name: "Browser tuned script workflow",
      purpose: "Keep tuned graph settings.",
      instructions: "Run the tuned graph.",
      completionCriteria: [criteria],
      enabled: true,
      maxNodes: 4,
      mode: "fixed",
      graph: preservedGraph,
      validator: preservedGraph.validator,
    },
  });
  const beforeTunedReload = await evaluate("performance.timeOrigin");
  await send("Page.reload");
  await wait(
    `performance.timeOrigin!==${beforeTunedReload}&&document.readyState==='complete'&&document.body.innerText.includes('Browser tuned script workflow')`,
    "reload the catalog with the tuned Workflow",
  );
  await click("Edit Browser tuned script workflow");
  await wait(
    `!!document.querySelector('[aria-label="Workflow form"]')`,
    "tuned Workflow editor",
  );
  await input("#workflow-name", "Browser tuned workflow renamed");
  await click("Save Workflow");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser tuned workflow renamed')`,
    "renamed tuned Workflow appears",
  );
  const renamed = (await api("/api/processes")).items.find(
    (process) => process.id === tuned.id,
  );
  assert.equal(renamed.name, "Browser tuned workflow renamed");
  assert.equal(renamed.version, tuned.version + 1);
  assert.deepEqual(
    renamed.graph,
    tuned.graph,
    "A metadata-only edit keeps concurrency, limits, input and edges",
  );
  const metadataEdit = {
    processId: tuned.id,
    versions: [tuned.version, renamed.version],
    graphPreserved: true,
  };

  await send("Page.navigate", { url: `${base}/inbox` });
  await wait(
    `!!document.querySelector('[aria-label="Tasks"]')`,
    "Agent inbox page",
  );
  await click("New task");
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')`,
    "pinned Task editor",
  );
  await select.chooseOption('[aria-label="Task Project"]', project.name);
  await input(
    '[aria-label="Task request"]',
    "Browser fixed script task. Produce the fixed-script-output value.",
  );
  await input('[aria-label="Criterion 1"]', criteria);
  await click("Use a workflow");
  const approvedChoices = await select.optionLabels('[aria-label="Workflow"]');
  const approvedChoice = approvedChoices.find((choice) =>
    choice.startsWith(approved.name),
  );
  assert.ok(approvedChoice, "Approved Workflow is available to pin");
  await chooseWorkflow(approved.name);
  await click("Save as draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser fixed script task')`,
    "pinned script Task draft is saved",
  );
  const tasks = await api(
    `/api/tasks?projectId=${encodeURIComponent(project.id)}`,
  );
  const task = tasks.items.find(
    (item) => item.title === "Browser fixed script task",
  );
  assert.ok(task, "Task is saved in the Project");
  assert.equal(task.workflowSelection, "pinned");
  assert.equal(task.preferredProcessId, approved.id);
  await openTask("Browser fixed script task");
  await wait(
    `(location.pathname + location.search).includes(${JSON.stringify(`/tasks/${task.id}`)})&&document.body.innerText.includes('Browser fixed script task. Produce the fixed-script-output value.')`,
    "Task detail opens with the saved request",
  );
  await click("Start task");
  const completed = await waitTaskState(task.id, "completed");
  assert.equal(completed.workflowSelection, "pinned");
  assert.equal(
    completed.result,
    "The accepted Workflow result matches the request.",
    "the public Task result is the persisted final validator summary",
  );
  assert.equal(completed.phases.length, 1);
  assert.equal(completed.phases[0].process.id, approved.id);
  assert.equal(completed.phases[0].process.mode, "fixed");
  assert.equal(completed.phases[0].process.version, approved.version);
  assert.equal(completed.phases[0].state, "completed");
  assert.ok(
    completed.phases[0].workflowId,
    "Fixed script phase has an execution audit",
  );
  const execution = await api(
    `/api/workflows/${encodeURIComponent(completed.phases[0].workflowId)}`,
  );
  assert.equal(execution.state, "completed");
  const scriptNode = execution.graph.nodes.find(
    (node) => node.capability === "script",
  );
  assert.ok(scriptNode, "Execution uses the saved script plan");
  const scriptAttempt = execution.attempts.find(
    (attempt) => attempt.nodeId === scriptNode.id,
  );
  assert.ok(scriptAttempt, "Script attempt is recorded");
  const scriptExecution = scriptAttempt.scriptExecutions?.find(
    (child) => child.commandTaskId && child.executionId,
  );
  assert.ok(
    scriptExecution,
    "Terminal script attempt exposes its child command and execution IDs",
  );
  assert.equal(scriptExecution.state, "succeeded");
  const inspectExecutionPath = `/api/commands/v1/tasks/${encodeURIComponent(scriptExecution.commandTaskId)}/executions/${encodeURIComponent(scriptExecution.executionId)}`;
  const inspectExecutionResponse = await evaluate(
    `(async()=>{const response=await fetch(${JSON.stringify(inspectExecutionPath)});return {ok:response.ok,status:response.status}})()`,
  );
  assert.equal(
    inspectExecutionResponse.status,
    200,
    "The terminal child execution inspector endpoint returns HTTP 200",
  );
  const scriptOutput = (() => {
    try {
      return JSON.parse(scriptAttempt.output);
    } catch {
      return scriptAttempt.output;
    }
  })();
  assert.equal(scriptOutput.result, "fixed-script-output");
  assert.equal(
    scriptAttempt.nodeValidation?.passed,
    true,
    "Node validator accepted the expected output",
  );
  assert.equal(scriptAttempt.nodeValidation?.criteria[0]?.passed, true);
  const workflowValidationAttempt = execution.attempts
    .filter((attempt) => attempt.nodeId === "__verify")
    .sort((left, right) => right.ordinal - left.ordinal)[0];
  const workflowReport =
    workflowValidationAttempt?.nodeValidation ??
    (() => {
      try {
        return JSON.parse(workflowValidationAttempt?.output ?? "");
      } catch {
        return null;
      }
    })();
  assert.ok(workflowReport, "Workflow validator report is available");
  assert.equal(workflowReport.passed, true);
  assert.equal(
    workflowReport.criteria.find((item) => item.criterion === criteria)?.passed,
    true,
  );
  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Workflow history')&&document.body.innerText.includes('Task result')&&document.body.innerText.includes('The accepted Workflow result matches the request.')&&document.body.innerText.includes('Validation report')&&document.body.innerText.includes('fixed-script-output')`,
    "Task detail shows the public final result, script output, and validation report",
  );
  await wait(
    `[...document.querySelectorAll('a')].some(link=>link.textContent.trim()==='Open execution audit'&&link.getAttribute('href')===${JSON.stringify(`/workflows/${encodeURIComponent(completed.phases[0].workflowId)}`)})`,
    "Task detail links to the Workflow execution audit",
  );
  await wait(
    `[...document.querySelectorAll('button')].some(button=>button.textContent.trim()==='Inspect execution')`,
    "Task detail offers the authenticated terminal child execution inspector",
  );
  await click("Inspect execution");
  await wait(
    `document.body.innerText.includes('Hide execution')&&document.body.innerText.includes('fixed-script-output')`,
    "Task detail opens execution details without unauthenticated API navigation",
  );
  assert.equal(
    await evaluate("document.body.innerText.includes('Agent task')"),
    false,
    "Script node is not labeled as an Agent task",
  );
  const hasChildren = execution.attempts.some(
    (attempt) =>
      (attempt.scriptExecutions?.length ?? 0) > 0 || attempt.scriptExecutionId,
  );
  if (hasChildren) {
    await wait(
      `document.body.innerText.includes('Script executions')`,
      "child script executions appear in Task detail",
    );
  }
  await noHorizontalOverflow("Task detail at desktop width");
  await screenshot("script-task-validation");

  await send("Page.navigate", { url: `${base}/inbox` });
  await wait(
    `(location.pathname + location.search)==='/inbox'&&!!document.querySelector('[aria-label="Tasks"]')&&document.body.innerText.includes('Browser fixed script task')`,
    "return to Agent inbox",
  );
  await click("New task");
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')`,
    "adaptive Task editor",
  );
  const adaptiveCriteria = [
    "The accepted output contains adaptive-smoke-evidence-174.",
    "The script output preserves every Task criterion.",
  ];
  const adaptiveResultSummary =
    "Adaptive PM script batch passed every Task criterion.";
  await select.chooseOption('[aria-label="Task Project"]', project.name);
  await input(
    '[aria-label="Task request"]',
    "Browser adaptive PM script task. Create a deterministic result and validate every acceptance criterion.",
  );
  await input('[aria-label="Criterion 1"]', adaptiveCriteria[0]);
  await click("Add criterion");
  await input('[aria-label="Criterion 2"]', adaptiveCriteria[1]);
  assert.equal(
    await evaluate(`!!document.querySelector('[aria-label="Workflow"]')`),
    false,
    "Coordinator choice does not expose a fixed Workflow picker",
  );
  await click("Save as draft");
  await wait(
    `!document.querySelector('[role="dialog"]')&&document.body.innerText.includes('Browser adaptive PM script task')`,
    "adaptive Task draft is saved",
  );
  const adaptiveTasks = await api(
    `/api/tasks?projectId=${encodeURIComponent(project.id)}`,
  );
  const adaptiveTask = adaptiveTasks.items.find(
    (item) => item.title === "Browser adaptive PM script task",
  );
  assert.ok(adaptiveTask, "Adaptive Task is persisted");
  assert.equal(adaptiveTask.workflowSelection, "auto");
  await api(`/api/tasks/${encodeURIComponent(adaptiveTask.id)}`, {
    method: "PUT",
    body: {
      commandId: `smoke-adaptive-${adaptiveTask.id}`,
      expectedVersion: adaptiveTask.version,
      title: adaptiveTask.title,
      request: adaptiveTask.request,
      criteria: adaptiveTask.criteria,
      projectId: adaptiveTask.projectId,
      preferredProcessId: null,
      workflowSelection: "adaptive",
    },
  });
  assert.equal(adaptiveTask.preferredProcessId, null);
  assert.deepEqual(adaptiveTask.criteria, adaptiveCriteria);
  const approvedScriptCatalog = (await api("/api/processes")).items.filter(
    (process) =>
      process.enabled &&
      process.reviewState === "approved" &&
      ["fixed", "adaptive"].includes(process.mode),
  );
  assert.ok(
    approvedScriptCatalog.some((process) => process.mode === "fixed"),
    "The existing approved fixed catalog remains available",
  );
  assert.equal(
    approvedScriptCatalog.some((process) => process.mode === "adaptive"),
    false,
    "No approved adaptive Workflow can be selected for this Task",
  );
  await noHorizontalOverflow("Adaptive Task draft at desktop width");
  await screenshot("script-task-adaptive-draft");

  await openTask("Browser adaptive PM script task");
  const beforeAdaptiveReload = await evaluate("performance.timeOrigin");
  await send("Page.reload");
  await wait(
    `performance.timeOrigin!==${beforeAdaptiveReload}&&(location.pathname + location.search).includes(${JSON.stringify(`/tasks/${adaptiveTask.id}`)})&&document.body.innerText.includes('Browser adaptive PM script task. Create a deterministic result and validate every acceptance criterion.')`,
    "adaptive Task detail opens",
  );
  await click("Start task");
  const adaptiveCompleted = await waitTaskState(adaptiveTask.id, "completed");
  assert.equal(adaptiveCompleted.workflowSelection, "adaptive");
  assert.equal(adaptiveCompleted.preferredProcessId, null);
  assert.deepEqual(adaptiveCompleted.criteria, adaptiveCriteria);
  assert.equal(adaptiveCompleted.result, adaptiveResultSummary);
  assert.equal(adaptiveCompleted.phases.length, 1);
  const adaptivePhase = adaptiveCompleted.phases[0];
  assert.equal(adaptivePhase.state, "completed");
  assert.equal(adaptivePhase.process.mode, "adaptive");
  assert.equal(adaptivePhase.process.reviewState, "task_local");
  assert.ok(
    adaptivePhase.workflowId,
    "Adaptive phase has a batch execution audit",
  );
  assert.equal(adaptivePhase.batches.length, 1);
  assert.equal(adaptivePhase.batches[0].state, "completed");

  const plannerCall = await providerControl(
    "/__test/script-workflow-planner-called",
  );
  assert.equal(
    plannerCall.called,
    true,
    "The Task used the mocked SCRIPT_WORKFLOW_PLANNER model transport",
  );
  assert.equal(plannerCall.workflowSelection, "adaptive");
  assert.equal(plannerCall.preferredProcessId, null);
  assert.deepEqual(
    plannerCall.availableProcessModes,
    [],
    "The PM receives no approved adaptive Workflow when planning this Task",
  );
  const adaptiveExecution = await api(
    `/api/workflows/${encodeURIComponent(adaptivePhase.workflowId)}`,
  );
  assert.equal(adaptiveExecution.state, "completed");
  assert.equal(adaptiveExecution.graph.schemaVersion, 4);
  assert.deepEqual(adaptiveExecution.graph.criteria, adaptiveCriteria);
  assert.deepEqual(
    adaptiveExecution.graph.validator.criteria,
    adaptiveCriteria,
  );
  assert.equal(adaptiveExecution.graph.nodes.length, 1);
  const adaptiveNode = adaptiveExecution.graph.nodes[0];
  assert.equal(adaptiveNode.capability, "script");
  assert.ok(
    adaptiveNode.script.source.includes("rd.context.workflow.task.criteria"),
    "The PM-generated graph runs a script against Task context",
  );
  const adaptiveAttempt = adaptiveExecution.attempts.find(
    (attempt) => attempt.nodeId === adaptiveNode.id,
  );
  assert.ok(adaptiveAttempt, "The PM-generated script batch was executed");
  const adaptiveScriptOutput = (() => {
    try {
      return JSON.parse(adaptiveAttempt.output);
    } catch {
      return adaptiveAttempt.output;
    }
  })();
  assert.ok(
    adaptiveScriptOutput.result.includes("adaptive-smoke-evidence-174"),
  );
  assert.deepEqual(adaptiveScriptOutput.criteria, adaptiveCriteria);
  assert.equal(adaptiveAttempt.nodeValidation?.passed, true);
  assert.deepEqual(
    adaptiveAttempt.nodeValidation?.criteria.map((item) => item.criterion),
    adaptiveCriteria,
  );
  assert.ok(
    adaptiveAttempt.nodeValidation.criteria.every((item) => item.passed),
  );

  const adaptiveWorkflowValidationAttempt = adaptiveExecution.attempts
    .filter((attempt) => attempt.nodeId === "__verify")
    .sort((left, right) => right.ordinal - left.ordinal)[0];
  const adaptiveWorkflowReport =
    adaptiveWorkflowValidationAttempt?.nodeValidation ??
    (() => {
      try {
        return JSON.parse(adaptiveWorkflowValidationAttempt?.output ?? "");
      } catch {
        return null;
      }
    })();
  assert.ok(
    adaptiveWorkflowReport,
    "Final adaptive Workflow report is available",
  );
  assert.equal(adaptiveWorkflowReport.passed, true);
  assert.equal(adaptiveWorkflowReport.summary, adaptiveResultSummary);
  assert.deepEqual(
    adaptiveWorkflowReport.criteria.map((item) => item.criterion),
    adaptiveCriteria,
  );
  assert.ok(adaptiveWorkflowReport.criteria.every((item) => item.passed));

  await send("Page.reload");
  await wait(
    `document.body.innerText.includes('Adaptive scripts')&&document.body.innerText.includes('Script batches')&&document.body.innerText.includes('adaptive-smoke-evidence-174')&&document.body.innerText.includes(${JSON.stringify(adaptiveResultSummary)})`,
    "Task detail shows the adaptive plan, executed batch, and validated result",
  );
  await noHorizontalOverflow("Completed adaptive Task at desktop width");
  await screenshot("script-task-adaptive-completed");

  assert.deepEqual(exceptions, []);
  assert.deepEqual(consoleErrors, []);
  await writeFile(
    join(output, "script-workflows-result.json"),
    JSON.stringify(
      {
        status: "passed",
        projectId: project.id,
        process: {
          id: approved.id,
          version: approved.version,
          mode: approved.mode,
          reviewState: approved.reviewState,
        },
        task: {
          id: completed.id,
          state: completed.state,
          workflowSelection: completed.workflowSelection,
          result: completed.result,
        },
        scriptNode: {
          id: scriptNode.id,
          output: scriptOutput,
          validation: scriptAttempt.nodeValidation,
        },
        workflowValidation: workflowReport,
        childScriptExecution: {
          commandTaskId: scriptExecution.commandTaskId,
          executionId: scriptExecution.executionId,
          state: scriptExecution.state,
          inspectorPath: inspectExecutionPath,
          inspectorStatus: inspectExecutionResponse.status,
        },
        adaptiveTask: {
          id: adaptiveCompleted.id,
          state: adaptiveCompleted.state,
          workflowSelection: adaptiveCompleted.workflowSelection,
          preferredProcessId: adaptiveCompleted.preferredProcessId,
          result: adaptiveCompleted.result,
          phase: {
            id: adaptivePhase.id,
            state: adaptivePhase.state,
            workflowId: adaptivePhase.workflowId,
            mode: adaptivePhase.process.mode,
            batchCount: adaptivePhase.batches.length,
          },
          plannerCalled: plannerCall.called,
          graph: adaptiveExecution.graph,
          scriptOutput: adaptiveScriptOutput,
          workflowValidation: adaptiveWorkflowReport,
        },
        childScriptExecutionsExposed: hasChildren,
        metadataEdit,
        viewport: { width: 1280, height: 800 },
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
      await writeFile(
        join(output, "failure-dom.txt"),
        await evaluate("document.body.innerText"),
      );
      await writeFile(
        join(output, "failure-dialogs.json"),
        await evaluate(
          `JSON.stringify([...document.querySelectorAll('[role="dialog"]')].map(dialog=>({dataOpen:dialog.hasAttribute('data-open'),dataClosed:dialog.hasAttribute('data-closed'),ariaModal:dialog.getAttribute('aria-modal'),title:dialog.querySelector('[data-slot="dialog-title"]')?.innerText,fields:[...dialog.querySelectorAll('input,textarea,select')].map(field=>({label:field.getAttribute('aria-label'),value:field.value,visible:field.checkVisibility(),disabled:field.disabled}))})))`,
        ),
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
