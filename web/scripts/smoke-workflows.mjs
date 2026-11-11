import assert from "node:assert/strict";
import { smokeWorkflowPopup } from "./smoke-workflow-popup.mjs";
import { createSelectHelpers } from "./select-helpers.mjs";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";
import { browserExpression } from "./browser-expression.mjs";

const base = process.argv[2];
const output = resolve(process.argv[3] ?? "../dist/web-smoke/workflows");
if (!base) {
  throw new Error(
    "Usage: bun scripts/smoke-workflows.mjs <gateway-url> <evidence-dir>",
  );
}
await mkdir(output, { recursive: true });
const temporary = await mkdtemp(join(tmpdir(), "rushdino-web-workflows-"));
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
let socket;
const pending = new Map();
const exceptions = [];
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
      if (await evaluate(expression)) return;
      await pause(150);
    }
    throw new Error(`Timed out: ${label}`);
  };
  const click = async (label) => {
    const clicked = await evaluate(
      `(()=>{const root=[...document.querySelectorAll('[role=dialog]')].filter(item=>item.checkVisibility()).at(-1)??document;const nodes=[...root.querySelectorAll('button,a,summary,[role=checkbox],input[type=checkbox]')].filter(item=>item.checkVisibility()&&!item.disabled);const node=nodes.find(item=>item.textContent.trim()===${JSON.stringify(label)}||item.getAttribute('aria-label')===${JSON.stringify(label)})??nodes.find(item=>item.textContent.trim().includes(${JSON.stringify(label)}));node?.click();return !!node})()`,
    );
    assert.ok(clicked, `Visible enabled control: ${label}`);
  };
  const input = async (selector, value) => {
    assert.ok(
      await evaluate(
        `(()=>{const node=document.querySelector(${JSON.stringify(selector)});if(!node)return false;const prototype=node instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:node instanceof HTMLSelectElement?HTMLSelectElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(prototype,'value').set.call(node,${JSON.stringify(value)});node.dispatchEvent(new Event(node instanceof HTMLSelectElement?'change':'input',{bubbles:true}));return true})()`,
      ),
      `Field exists: ${selector}`,
    );
  };
  const select = createSelectHelpers({ send, evaluate, wait });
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
  const installLegacyNoticeFixture = async (workflowId) => {
    const title =
      "Historical workflow notice with a deliberately long title that should be shortened for chat display";
    const legacyContent = `[Workflow: ${title}](rushdino://workflows/${workflowId})\nStatus: failed — node_failed`;
    const createdAt = Date.now();
    const messages = [
      {
        id: "plan-result-smoke-legacy-notice",
        role: "assistant",
        content: legacyContent,
        created_at: new Date(createdAt).toISOString(),
      },
      {
        id: "assistant-message-smoke-prose",
        role: "assistant",
        content:
          "Ordinary agent prose says the earlier Workflow did not complete and remains unchanged.",
        created_at: new Date(createdAt + 1).toISOString(),
      },
      {
        id: "plan-result-smoke-unrelated-prose",
        role: "assistant",
        content:
          "A follow-up note refers to an earlier Workflow in ordinary prose and remains unchanged.",
        created_at: new Date(createdAt + 2).toISOString(),
      },
    ];
    const source = `(()=>{
      const messages=${JSON.stringify(messages)};
      const originalFetch=window.fetch.bind(window);
      window.fetch=async(input,init)=>{
        const response=await originalFetch(input,init);
        const url=new URL(typeof input==='string'?input:input.url,location.href);
        if(!response.ok||url.pathname!=='/api/conversations/desktop')return response;
        const conversation=await response.clone().json();
        conversation.messages=[...(conversation.messages??[]),...messages];
        window.__rushdinoLegacyNoticeFixtureApplied=true;
        const headers=new Headers(response.headers);
        headers.delete('content-length');
        headers.delete('content-encoding');
        return new Response(JSON.stringify(conversation),{status:response.status,statusText:response.statusText,headers});
      };
    })();`;
    await send("Page.addScriptToEvaluateOnNewDocument", { source });
    return { title };
  };
  const pass = (label) => process.stdout.write(`PASS ${label}\n`);

  await send("Page.enable");
  await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.navigate", { url: `${base}/processes` });
  await wait(
    `(location.pathname + location.search)==='/workflows'&&!!document.querySelector('[aria-label="Workflows"]')`,
    "legacy processes route redirects to Workflows",
  );
  const fixture = await evaluate(
    `(async()=>{const criteria=['Analysis is complete.'];const source='const [nodeId, output] = Object.entries(input.inputs.outputs ?? {})[0] ?? []; const passed = typeof output === "string" && output.includes("Analysis is complete."); return {passed, summary: passed ? "Analysis is complete." : "Analysis is incomplete.", criteria: input.criteria.map(criterion => ({criterion, passed, evidence: passed ? [{nodeId, quote: "Analysis is complete."}] : []}))};';const r=await fetch('/api/processes',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({expectedVersion:0,name:'Analysis',purpose:'Analyze the request.',instructions:'Analyze the request.',completionCriteria:criteria,enabled:true,maxNodes:4,mode:'adaptive',validator:{source,criteria}})});if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  await send("Page.reload");
  await wait(
    `!![...document.querySelectorAll('article')].find(node=>node.innerText.includes('Analysis')&&node.innerText.includes('Version 1'))`,
    "seeded Analysis Workflow",
  );
  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `(location.pathname + location.search)==='/workflows'&&!!document.querySelector('[aria-label="Workflows"]')&&[...document.querySelectorAll('section')].some(node=>node.innerText.includes('Recent tasks')&&node.innerText.includes('No tasks yet'))`,
    "Workflows hub with empty recent tasks",
  );
  await send("Page.navigate", { url: `${base}/executions` });
  await wait(
    `(location.pathname + location.search)==='/workflows'&&!!document.querySelector('[aria-label="Workflows"]')`,
    "legacy execution history route redirects to Workflows",
  );
  pass("Workflows hub and legacy redirects are reachable");

  const project = await evaluate(
    `(async()=>{const r=await fetch('/api/projects',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({name:'Hub smoke project',path:${JSON.stringify(temporary)}})});if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  await evaluate(
    `(async()=>{const r=await fetch('/api/processes/${fixture.id}/approve',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({expectedVersion:${fixture.version}})});if(!r.ok)throw new Error(await r.text());return true})()`,
  );
  await send("Page.reload");
  await wait(
    `(()=>{const card=[...document.querySelectorAll('article')].find(node=>node.innerText.includes('Analysis'));return !![...card?.querySelectorAll('a')??[]].find(node=>node.textContent.trim()==='Use in task')})()`,
    "approved Workflow can be used in a Task",
  );
  await click("Use in task");
  await wait(
    `location.pathname==='/inbox'&&new URLSearchParams(location.search).get('workflow')===${JSON.stringify(fixture.id)}&&!!document.querySelector('[aria-label="Task form"]')&&document.body.innerText.includes('Analysis')`,
    "Task form selects the approved Workflow",
  );
  await input('[aria-label="Task request"]', "Review the sample.");
  await input('[aria-label="Criterion 1"]', "The sample is reviewed.");
  await wait(
    `([...document.querySelectorAll('button')].find(node=>node.textContent.trim()==='Save as draft')?.disabled)===false`,
    "valid Task with approved Workflow can be saved",
  );
  await screenshot("hub-approved-task");
  await click("Save as draft");
  await wait(
    `!document.querySelector('[aria-label="Task form"]')`,
    "Task draft is saved",
  );
  const task = await evaluate(
    `(async()=>{const r=await fetch('/api/tasks?projectId=${project.id}');if(!r.ok)throw new Error(await r.text());return (await r.json()).items.find(item=>item.request==='Review the sample.')})()`,
  );
  assert.ok(task, "Task created through Use in task is persisted");
  assert.equal(task.workflowSelection, "pinned");
  assert.equal(task.preferredProcessId, fixture.id);
  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `(()=>{const section=[...document.querySelectorAll('section')].find(node=>node.querySelector('h2')?.textContent.trim()==='Recent tasks');const link=section?.querySelector('a[href="/tasks/${task.id}"]');return !!link&&link.innerText.includes(${JSON.stringify(task.title)})})()`,
    "created Task appears in Recent tasks",
  );
  await evaluate(
    `document.querySelector('a[href="/tasks/${task.id}"]').click()`,
  );
  await wait(
    `location.pathname==='/tasks/${task.id}'&&document.body.innerText.includes('Review the sample.')`,
    "recent Task opens its detail",
  );
  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `(()=>{const summary=[...document.querySelectorAll('summary')].find(node=>node.textContent.trim()==='Previous execution records');return !!summary&&!summary.parentElement.open})()`,
    "previous execution records are closed by default",
  );
  await click("Previous execution records");
  await wait(
    `(()=>{const details=[...document.querySelectorAll('details')].find(node=>node.querySelector('summary')?.textContent.trim()==='Previous execution records');const link=details?.querySelector('a[href="/workflows/work_hub_historical"]');return details?.open&&!!link&&link.innerText.includes('Historical browser smoke execution')})()`,
    "historical execution is visible in the opened disclosure",
  );
  await evaluate(
    `document.querySelector('a[href="/workflows/work_hub_historical"]').click()`,
  );
  await wait(
    `location.pathname==='/workflows/work_hub_historical'&&!!document.querySelector('.workflow-node')`,
    "historical execution opens its detail",
  );
  const historical = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows/work_hub_historical');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.equal(historical.graph.schemaVersion, 3);
  assert.equal(historical.graph.nodes[0].id, "historical_node");
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Historical execution was completed.')`,
    "historical execution criteria are readable",
  );
  await screenshot("hub-historical-execution");
  await click("Node");
  await click("Fit graph");
  await smokeWorkflowPopup({ evaluate, send, click, wait });
  await click("Fit graph");
  const fittedWidth = await evaluate(
    `document.querySelector('.workflow-node').getBoundingClientRect().width`,
  );
  await click("Zoom in");
  await wait(
    `document.querySelector('.workflow-node').getBoundingClientRect().width>${fittedWidth + 1}`,
    "zoom increases the historical graph node size",
  );
  await click("Fit graph");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 600,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `innerWidth===390&&!!document.querySelector('.workflow-node')`,
    "historical execution remains visible on mobile",
  );
  assert.equal(
    await evaluate("document.documentElement.scrollWidth > innerWidth"),
    false,
    "historical execution has no horizontal overflow on mobile",
  );
  await screenshot("hub-historical-execution-mobile");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const historicalId = "work_hub_historical";
  await send("Page.addScriptToEvaluateOnNewDocument", {
    source: `(()=>{
    const original=window.fetch.bind(window);
    window.fetch=async(input,init)=>{
      const response=await original(input,init);
      const url=new URL(typeof input==='string'?input:input.url,location.href);
      const mode=sessionStorage.getItem('workflowSmokeFixture');
      if(!response.ok||url.pathname!=='/api/workflows/work_hub_historical'||!mode)return response;
      const detail=await response.clone().json();
      if(mode==='v2') { detail.graph.schemaVersion=2; delete detail.graph.edges; }
      if(mode==='edge') {
        const first=detail.graph.nodes[0];
        detail.graph.nodes.push({...first,id:'second_node',dependsOn:[first.id],instructions:'Review the second result.'});
        detail.graph.edges=[{from:first.id,to:'second_node',mappings:[]}];
      }
      if(['mixed','malformed','missing'].includes(mode)) {
        const criteria=['Smoke criterion met','Smoke criterion unmet'];
        detail.graph.criteria=criteria;
        const output=mode==='malformed'?'unreadable-smoke-output':mode==='missing'?JSON.stringify({summary:'Incomplete report'}):JSON.stringify({passed:false,summary:'Mixed smoke report',criteria:[{criterion:criteria[0],passed:true,evidence:[{nodeId:'historical_node',quote:'Exact smoke evidence.'}]},{criterion:criteria[1],passed:false,evidence:[]}]});
        detail.attempts.push({attemptId:'smoke-verification',revisionId:detail.revisionId,nodeId:'__verify',ordinal:1,status:'succeeded',output});
      }
      window.__workflowSmokeFixtureMode=mode;
      const headers=new Headers(response.headers);headers.delete('content-length');headers.delete('content-encoding');
      return new Response(JSON.stringify(detail),{status:response.status,headers});
    };
  })();`,
  });
  for (const mode of ["v2", "edge", "mixed", "malformed", "missing"]) {
    await evaluate(
      `sessionStorage.setItem('workflowSmokeFixture',${JSON.stringify(mode)})`,
    );
    await send("Page.reload");
    await wait(
      `window.__workflowSmokeFixtureMode===${JSON.stringify(mode)}&&!!document.querySelector('.workflow-node')&&[...document.querySelectorAll('button')].some(node=>node.textContent.trim().startsWith('Criteria'))`,
      `${mode} historical fixture renders`,
    );
    if (mode === "v2") {
      const detail = await evaluate(
        `(async()=>{const r=await fetch('/api/workflows/work_hub_historical');return r.json()})()`,
      );
      assert.equal(detail.graph.schemaVersion, 2);
      await click("Criteria");
      await wait(
        `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Historical execution was completed.')`,
        "v2 criteria remain readable",
      );
    } else if (mode === "edge") {
      await wait(
        `document.querySelectorAll('.workflow-node').length===2&&document.querySelectorAll('.workflow-edges > path').length===1`,
        "historical v3 edge renders",
      );
    } else {
      await click("Criteria");
      if (mode === "mixed") {
        await wait(
          `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Mixed smoke report')`,
          "mixed report renders",
        );
        const criteria = await evaluate(
          `([...document.querySelectorAll('.workflow-criterion')].map(node=>node.innerText))`,
        );
        assert.ok(
          criteria[0].includes("Met") &&
            !criteria[0].includes("Not met") &&
            criteria[0].includes("Exact smoke evidence."),
        );
        assert.ok(criteria[1].includes("Not met"));
        await click("Open node historical_node");
        await wait(
          `document.querySelector('.workflow-node-panel h3')?.textContent.trim().toLowerCase()==='historical node'`,
          "evidence opens its source node",
        );
      } else {
        await wait(
          `document.querySelector('.workflow-criteria-panel')?.textContent.includes('The completion check could not be read')`,
          `${mode} report is unreadable`,
        );
        const panel = await evaluate(
          `document.querySelector('.workflow-criteria-panel').innerText`,
        );
        assert.equal((panel.match(/Not verified/g) ?? []).length, 2);
        assert.ok(
          !panel.includes("unreadable-smoke-output") &&
            !panel.includes("Incomplete report"),
        );
      }
    }
  }
  await evaluate(`sessionStorage.removeItem('workflowSmokeFixture')`);
  const { title: legacyNoticeTitle } =
    await installLegacyNoticeFixture(historicalId);
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `window.__rushdinoLegacyNoticeFixtureApplied===true`,
    "historical notice fixture loaded",
  );
  await wait(
    `!![...document.querySelectorAll('[aria-label^="RushDino:"]')].find(node=>node.innerText.includes('The Workflow did not complete.'))`,
    "historical notice is readable",
  );
  const notice = await evaluate(
    `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(node=>node.innerText.includes('The Workflow did not complete.'));const link=article.querySelector('a');return {text:article.innerText,label:link?.innerText,href:link?.getAttribute('href')}})()`,
  );
  assert.ok(
    notice.label &&
      Array.from(notice.label).length <= 60 &&
      notice.label !== legacyNoticeTitle &&
      notice.href.includes("/workflows/" + historicalId),
  );
  assert.ok(
    !notice.text.includes("node_failed") && !notice.text.includes("Status:"),
  );
  assert.ok(
    await evaluate(
      `[...document.querySelectorAll('[aria-label^="RushDino:"]')].some(node=>node.textContent.trim()==='Ordinary agent prose says the earlier Workflow did not complete and remains unchanged.'&&!node.querySelector('a'))`,
    ),
  );
  await evaluate(
    `([...document.querySelectorAll('[aria-label^="RushDino:"]')].find(node=>node.innerText.includes('The Workflow did not complete.')).querySelector('a')).click()`,
  );
  await wait(
    `location.pathname==='/workflows/work_hub_historical'&&!!document.querySelector('.workflow-node')`,
    "historical notice opens execution",
  );
  pass("Historical v2, v3 edges, verification reports and notice render");
  await send("Page.navigate", {
    url: `${base}/workflows/missing-workflow-smoke`,
  });
  await wait(
    `document.querySelector('.workflow-detail-error')?.textContent.includes('Unable to load this workflow')`,
    "missing execution displays a recoverable error",
  );
  await click("Try again");
  await wait(
    `!!document.querySelector('.workflow-detail-error')`,
    "missing execution retry",
  );
  await click("Back to Workflows");
  await wait(`location.pathname==='/workflows'`, "return to Workflows hub");
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat composer",
  );
  await input(
    'textarea[aria-label="Message RushDino"]',
    "web-smoke-workflow-link work_hub_historical",
  );
  await click("Send message");
  await wait(
    `!![...document.querySelectorAll('a')].find(node=>node.textContent.includes('Open workflow')&&node.getAttribute('href')?.includes('/workflows/work_hub_historical'))`,
    "historical execution link in chat",
    30000,
  );
  await evaluate(
    `([...document.querySelectorAll('a')].find(node=>node.textContent.includes('Open workflow')&&node.getAttribute('href')?.includes('/workflows/work_hub_historical'))).click()`,
  );
  await wait(
    `location.pathname==='/workflows/work_hub_historical'&&!!document.querySelector('.workflow-node')`,
    "chat link opens historical execution",
  );
  pass("Historical graph zoom, recovery, and chat navigation work");
  await send("Page.navigate", {
    url: `${base}/inbox?workflow=missing-workflow-smoke`,
  });
  await wait(
    `!!document.querySelector('[aria-label="Task form"]')&&document.body.innerText.includes('The requested Workflow is no longer available.')`,
    "unavailable Workflow is reported",
  );
  await input('[aria-label="Task request"]', "Review the sample.");
  await input('[aria-label="Criterion 1"]', "The sample is reviewed.");
  assert.equal(
    await evaluate(
      `([...document.querySelectorAll('button')].find(node=>node.textContent.trim()==='Save as draft')?.disabled)`,
    ),
    true,
    "Unavailable Workflow cannot be saved",
  );
  await click("Close");
  await wait(
    `location.pathname==='/inbox'&&!new URLSearchParams(location.search).has('workflow')&&!document.querySelector('[aria-label="Task form"]')`,
    "closing the Task form clears the Workflow link",
  );
  await screenshot("hub-invalid-workflow-closed");
  await send("Page.navigate", { url: `${base}/automations` });
  await wait(
    `[...document.querySelectorAll('button')].some(node=>node.textContent.trim()==='New automation'&&node.checkVisibility()&&!node.disabled)`,
    "Automations page ready",
  );
  await click("New automation");
  await wait(
    `!!document.querySelector('#automation-name')`,
    "automation editor",
  );
  await input("#automation-name", "Browser Task automation");
  await select.chooseOption("#automation-target", "Task");
  await select.chooseOption("#automation-project", "Hub smoke project");
  await select.chooseOption("#automation-workflow", "Analysis");
  await input("#automation-task-title", "Review scheduled sample");
  await input("#automation-task-request", "Review the scheduled sample.");
  assert.equal(
    await evaluate(
      `([...document.querySelectorAll('button')].find(node=>node.textContent.trim()==='Create automation')?.disabled)`,
    ),
    true,
    "Completion criteria are required",
  );
  await input(
    "#automation-task-criteria",
    "Sample is reviewed.\nReport is saved.",
  );
  await wait(
    `([...document.querySelectorAll('button')].find(node=>node.textContent.trim()==='Create automation')?.disabled)===false`,
    "Task automation is ready to create",
  );
  await click("Create automation");
  await wait(
    `!document.querySelector('#automation-name')&&[...document.querySelectorAll('tr')].some(row=>row.innerText.includes('Browser Task automation')&&row.innerText.includes('Task')&&row.innerText.includes('Review scheduled sample')&&row.innerText.includes('Every day at 09:00'))`,
    "saved Task automation appears in the schedule",
  );
  const automation = await evaluate(
    `(async()=>{const r=await fetch('/api/cron');if(!r.ok)throw new Error(await r.text());return (await r.json()).items.find(item=>item.name==='Browser Task automation')})()`,
  );
  assert.ok(automation, "Task automation was persisted");
  assert.equal(automation.target.kind, "task");
  assert.equal(automation.target.project_id, project.id);
  assert.equal(automation.target.workflow_id, fixture.id);
  assert.equal(automation.target.title, "Review scheduled sample");
  assert.equal(automation.target.request, "Review the scheduled sample.");
  assert.deepEqual(automation.schedule, { kind: "cron", expr: "0 9 * * *" });
  assert.ok(automation.nextRunAt, "Task automation has a next run");
  assert.deepEqual(automation.target.criteria, [
    "Sample is reviewed.",
    "Report is saved.",
  ]);
  await screenshot("automation-task-created");
  pass("Task automation is created and listed with its Task target");
  assert.deepEqual(
    exceptions,
    [],
    "Browser raised no uncaught runtime exceptions",
  );
  await writeFile(
    join(output, "result.json"),
    `${JSON.stringify({ status: "passed", workflowId: fixture.id, taskId: task.id }, null, 2)}\n`,
  );
  pass("Approved and unavailable Workflow Task links behave correctly");
} catch (error) {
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
  browser.kill("SIGTERM");
  await new Promise((done) => browser.once("exit", done));
  await rm(temporary, { recursive: true, force: true });
}
