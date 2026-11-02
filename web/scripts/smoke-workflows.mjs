import assert from "node:assert/strict";
import { smokeWorkflowPopup } from "./smoke-workflow-popup.mjs";
import { smokeNestedTemplateInputs } from "./smoke-workflow-template-inputs.mjs";
import { createSelectHelpers } from "./select-helpers.mjs";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer } from "node:net";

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
  const installVerificationFixture = async (workflowId) => {
    const key = "rushdinoWorkflowVerificationSmokeMode";
    const source = `(()=>{
      const workflowId=${JSON.stringify(workflowId)};
      const key=${JSON.stringify(key)};
      const originalFetch=window.fetch.bind(window);
      window.fetch=async(input,init)=>{
        const response=await originalFetch(input,init);
        const url=new URL(typeof input==='string'?input:input.url,location.href);
        if(!response.ok||url.pathname!=='/api/workflows/'+workflowId)return response;
        const detail=await response.clone().json();
        const criteria=[
          'Browser smoke verifier marks this criterion met',
          'Browser smoke verifier marks this criterion unmet',
        ];
        const verification=(detail.attempts??[])
          .filter(attempt=>attempt.nodeId==='__verify'&&attempt.revisionId===detail.revisionId)
          .sort((left,right)=>right.ordinal-left.ordinal)[0];
        if(!verification)return response;
        detail.graph.criteria=criteria;
        const mode=sessionStorage.getItem(key)??'mixed';
        const rawOutput=mode==='malformed'
          ? 'browser-smoke-unreadable-verification-output'
          : mode==='missing'
            ? JSON.stringify({summary:'Browser smoke report omitted its verdict and criterion results.'})
            : JSON.stringify({
              passed:false,
              criteria:[
                {criterion:criteria[0],passed:true,evidence:[{nodeId:'prepare_output',quote:'Exact smoke evidence quote for the met criterion.'}]},
                {criterion:criteria[1],passed:false,evidence:[{nodeId:'verify_output',quote:'Exact smoke evidence quote for the unmet criterion.'}]},
              ],
              summary:'Smoke verifier found one met criterion and one unmet criterion.',
            });
        verification.output=rawOutput;
        window.__rushdinoWorkflowVerificationFixtureApplied=true;
        const headers=new Headers(response.headers);
        headers.delete('content-length');
        headers.delete('content-encoding');
        return new Response(JSON.stringify(detail),{status:response.status,statusText:response.statusText,headers});
      };
    })();`;
    await send("Page.addScriptToEvaluateOnNewDocument", { source });
    await evaluate(
      `sessionStorage.setItem(${JSON.stringify(key)},'mixed');true`,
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
    await evaluate(source);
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
    `(location.pathname + location.search)==='/processes'&&document.querySelector('h1')?.textContent==='Phase guides'&&!!document.querySelector('[aria-label="Phase guide catalog"]')`,
    "phase guide catalog route",
  );
  await wait(
    `!![...document.querySelectorAll('article')].find(node=>node.innerText.includes('Analysis')&&node.innerText.includes('Version 1'))`,
    "seeded Analysis phase guide",
  );
  await send("Page.navigate", { url: `${base}/workflows` });
  await wait(
    `(location.pathname + location.search)==='/workflows'&&document.querySelector('.workflow-empty-page h2')?.textContent.trim()==='No workflows yet'&&document.querySelector('.workflow-empty-page a[href="/chat"]')?.textContent.includes('Talk to Dino')`,
    "empty Workflows page",
  );
  await send("Page.navigate", { url: `${base}/executions` });
  await wait(
    `(location.pathname + location.search)==='/workflows'&&!!document.querySelector('.workflow-empty-page')`,
    "legacy execution history route redirects to Workflows",
  );
  pass("Phase guide catalog and empty Workflows page are reachable");

  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat composer",
  );
  await click("New project");
  await input('[role="dialog"] input[name="name"]', "Workflow browser smoke");
  await input(
    '[role="dialog"] textarea[name="description"]',
    "Disposable workflow browser smoke fixture.",
  );
  await click("Create project");
  await wait(
    `document.querySelector('h1')?.textContent==='Workflow browser smoke'`,
    "created Project",
  );
  const projectId = await evaluate(
    `decodeURIComponent((location.pathname + location.search).match(/^\\/projects\\/([^/?]+)/)?.[1]??'')`,
  );
  assert.match(
    projectId,
    /^proj_[a-zA-Z0-9_-]+$/,
    "Project id from created Project route",
  );

  const run = await evaluate(
    `(async()=>{const r=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({conversationId:'desktop',message:'web-smoke-workflow-create ${projectId}'})});const body=await r.json();if(!r.ok)throw new Error(JSON.stringify(body));return body})()`,
  );
  assert.ok(run.id, "Unbound desktop chat run was admitted");
  await wait(
    `(async()=>{const r=await fetch('/api/runs/${run.id}');if(!r.ok)return false;const body=await r.json();return ['completed','failed','aborted'].includes(body.snapshot.state)})()`,
    "workflow creation chat run finishes",
    30000,
  );
  const runResult = await evaluate(
    `(async()=>{const r=await fetch('/api/runs/${run.id}');return r.json()})()`,
  );
  assert.equal(
    runResult.snapshot.state,
    "completed",
    "Chat completed the workflow tool call",
  );
  const catalog = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.ok(
    Array.isArray(catalog.items) && catalog.items.length === 1,
    "Created Workflow is persisted in list API",
  );
  const workflow = catalog.items[0];
  const projectWorkflows = await evaluate(
    `(async()=>{const r=await fetch('/api/projects/${projectId}/workflows');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.ok(
    projectWorkflows.items.some(
      (item) => item.workflowId === workflow.workflowId,
    ),
    "Workflow created by chat is linked to the requested Project",
  );
  pass(
    "Chat creates a real Project-bound Workflow and the list API returns it",
  );

  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat before internal Workflow link",
  );
  await input(
    'textarea[aria-label="Message RushDino"]',
    `web-smoke-workflow-link ${workflow.workflowId}`,
  );
  await click("Send message");
  await wait(
    `document.body.innerText.includes('Open workflow')`,
    "chat response containing the Workflow link label",
    30000,
  );
  const conversation = await evaluate(
    `(async()=>{const r=await fetch('/api/conversations/desktop');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  const rawWorkflowLink = [...conversation.messages]
    .reverse()
    .find(
      (message) =>
        message.role === "assistant" &&
        message.content === "Open workflow" &&
        message.rich_content?.blocks?.some((block) =>
          block.text?.includes(workflow.workflowId),
        ),
    );
  assert.ok(
    rawWorkflowLink,
    `Desktop conversation persisted the Markdown link response: ${JSON.stringify(conversation.messages.slice(-4))}`,
  );
  assert.ok(
    rawWorkflowLink.rich_content.blocks.some(
      (block) =>
        block.type === "formatted_text" &&
        block.format === "markdown" &&
        block.text ===
          `[Open workflow](rushdino://workflows/${workflow.workflowId})`,
    ),
    `Server preserves the rushdino Markdown source in rich_content: ${JSON.stringify(rawWorkflowLink)}`,
  );
  const renderedLink = await evaluate(
    `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(node=>node.textContent.includes('Open workflow'));const link=[...article?.querySelectorAll('a,[role="link"]')??[]].find(node=>node.textContent.includes('Open workflow'));return {tag:link?.tagName??null,role:link?.getAttribute('role')??null,href:link?.getAttribute('href')??null,html:article?.innerHTML??null}})()`,
  );
  assert.ok(
    renderedLink?.href?.includes(`/workflows/${workflow.workflowId}`),
    `Markdown link renders as a navigable Workflow link: ${JSON.stringify({ raw: rawWorkflowLink.content, renderedLink })}`,
  );
  assert.ok(
    await evaluate(
      `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(node=>node.textContent.includes('Open workflow'));const link=[...article?.querySelectorAll('a,[role="link"]')??[]].find(node=>node.textContent.includes('Open workflow'));if(!link)return false;link.click();return true})()`,
    ),
    "Workflow Markdown link is actionable",
  );
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "internal Workflow link opens its detail route",
  );
  pass("rushdino://workflows links navigate to the Workflow detail route");

  await send("Page.navigate", { url: `${base}/projects/${projectId}` });
  await wait(
    `document.querySelector('.project-header h1')?.textContent==='Workflow browser smoke'`,
    "Project with linked Workflow",
  );
  await wait(
    `!![...document.querySelectorAll('a[href*="/workflows/"]')].find(node=>node.textContent.includes('Browser smoke dependency workflow'))`,
    "Project Workflow row refreshes after return from chat",
  );
  assert.ok(
    await evaluate(
      `(()=>{const link=[...document.querySelectorAll('a[href*="/workflows/"]')].find(node=>node.textContent.includes('Browser smoke dependency workflow'));link?.click();return !!link})()`,
    ),
    "Project Workflow row is a navigable link",
  );
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "Project Workflow row opens its graph",
  );
  pass("Project Workflow row opens the linked detail graph");

  const graphAndPanelFit = `(()=>{const stage=document.querySelector('.workflow-canvas-stage'),canvas=document.querySelector('.workflow-canvas'),hub=document.querySelector('.workflow-hub'),toolbar=document.querySelector('.workflow-zoom-controls');if(!stage||!canvas||!hub||!toolbar||!stage.contains(hub))return false;const s=stage.getBoundingClientRect();const c=canvas.getBoundingClientRect(),h=hub.getBoundingClientRect(),t=toolbar.getBoundingClientRect();const apart=c.right<=h.left+1||h.right<=c.left+1||c.bottom<=h.top+1||h.bottom<=c.top+1;const nodes=[...canvas.querySelectorAll('.workflow-node')];return h.left>=s.left&&h.right<=s.right&&h.top>=s.top&&h.bottom<=s.bottom&&apart&&c.width>0&&c.height>0&&h.height>0&&nodes.every(node=>{const r=node.getBoundingClientRect();return r.left>=c.left-1&&r.right<=c.right+1&&r.top>=c.top-1&&r.bottom<=t.top+1})&&document.documentElement.scrollWidth<=innerWidth&&document.documentElement.scrollHeight<=innerHeight+1})()`;
  await click("Fit graph");
  await wait(
    graphAndPanelFit,
    "fitted graph nodes remain visible beside the detail panel",
  );
  await smokeWorkflowPopup({ evaluate, send, click, wait });
  pass(
    "Graph centers clear of the anchored inspector with animated and reduced-motion collapse/expand",
  );
  await click("Fit graph");
  await wait(graphAndPanelFit, "graph fit restored after popup checks");
  const fittedWidth = await evaluate(
    `document.querySelector('.workflow-node').getBoundingClientRect().width`,
  );
  await click("Zoom in");
  await wait(
    `document.querySelector('.workflow-node').getBoundingClientRect().width>${fittedWidth + 1}`,
    "zoom increases graph node size",
  );
  await click("Fit graph");
  await wait(
    graphAndPanelFit,
    "Fit restores the graph without panel or toolbar overlap",
  );

  await send("Page.navigate", { url: `${base}/projects/${projectId}` });
  await wait(
    `document.querySelector('.project-header h1')?.textContent==='Workflow browser smoke'`,
    "Project before sidebar navigation",
  );
  const latestWorkflow = (
    await evaluate(
      `(async()=>{const r=await fetch('/api/workflows');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    )
  ).items.reduce((latest, item) =>
    item.updatedAt > latest.updatedAt ? item : latest,
  );
  await click("Workflows");
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${latestWorkflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "Workflows sidebar opens the latest Workflow graph",
  );
  await click("Executions");
  await wait(
    `!![...document.querySelectorAll('.workflow-list-item')].find(node=>node.textContent.includes('Browser smoke dependency workflow'))`,
    "created execution appears in the Executions tab",
  );
  await click("Browser smoke dependency workflow");
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "workflow detail graph",
  );
  const graph = await evaluate(`(()=>({
    nodes:[...document.querySelectorAll('.workflow-node')].map(node=>node.innerText),
    edges:document.querySelectorAll('.workflow-edges > path').length,
  }))()`);
  assert.equal(graph.nodes.length, 2, "Graph renders both dependency nodes");
  assert.equal(graph.edges, 1, "Graph draws the declared dependency edge");
  assert.ok(graph.nodes.some((node) => node.includes("prepare output")));
  assert.ok(graph.nodes.some((node) => node.includes("verify output")));
  assert.ok(
    await evaluate(
      `(()=>{const node=[...document.querySelectorAll('.workflow-node')].find(item=>item.textContent.includes('verify output'));node?.click();return !!node})()`,
    ),
    "Can select a workflow graph node",
  );
  await wait(
    `document.querySelector('.workflow-node-panel h3')?.textContent==='verify output'`,
    "selected node details",
  );
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Browser smoke workflow output is available')`,
    "workflow criteria are inspectable",
  );
  await click("Node");

  const detail = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows/${workflow.workflowId}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.equal(
    detail.projectId,
    projectId,
    "Main-created Workflow is explicitly bound to the selected Project",
  );
  assert.ok(
    detail.availableActions.includes("start"),
    "Created workflow permits start",
  );
  if (detail.availableActions.includes("revise")) {
    await click("Revise");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('Revise Workflow')`,
      "revise dialog",
    );
    await send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 480,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await wait(
      `(()=>{const d=document.querySelector('[role="dialog"]'),v=d?.querySelector('[data-slot="scroll-area-viewport"]');if(!v)return false;const r=d.getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight+1&&v.clientHeight>0&&v.scrollHeight>v.clientHeight})()`,
      "short mobile revision dialog has a bounded scrolling body",
    );
    assert.ok(
      await evaluate(
        `(()=>{const d=document.querySelector('[role="dialog"]');const owners=[...d.querySelectorAll('*')].filter(e=>e.tagName!=='TEXTAREA'&&/auto|scroll/.test(getComputedStyle(e).overflowY)&&e.scrollHeight>e.clientHeight+1);const actions=['Cancel','Save revision'].map(label=>[...d.querySelectorAll('button')].find(e=>e.textContent.trim()===label)?.getBoundingClientRect());const close=[...d.querySelectorAll('button')].find(e=>e.textContent.trim()==='Close')?.getBoundingClientRect();return owners.length===1&&actions.every(r=>r&&r.top>=0&&r.bottom<=innerHeight)&&close&&close.top>=0&&close.bottom<=innerHeight&&!d.querySelector('textarea[aria-label*="JSON"]')})()`,
      ),
      "Revision dialog has readable fields, one scrolling body, and visible close/footer actions",
    );
    await screenshot("workflow-revise-mobile-scroll");
    assert.ok(
      await evaluate(
        `(()=>{const dialog=document.querySelector('[role="dialog"]');const button=[...dialog?.querySelectorAll('button')??[]].find(node=>node.textContent.trim()==='Cancel');button?.click();return !!button})()`,
      ),
      "Revise dialog exposes Cancel",
    );
    await wait(
      `!document.querySelector('[role="dialog"]')`,
      "cancel revise dialog",
    );
    await send("Emulation.clearDeviceMetricsOverride");
    await click("Revise");
    await wait(
      `!!document.querySelector('#workflow-revision-step-prepare_output')`,
      "v3 revision exposes editable step instructions",
    );
    await input(
      "#workflow-revision-objective",
      "Browser smoke dependency workflow revised",
    );
    await input(
      "#workflow-revision-step-prepare_output",
      "Produce the browser smoke workflow output with the friendly revision form.",
    );
    await click("Save revision");
    await wait(
      `document.querySelector('.quiet-header')?.textContent.includes('Browser smoke dependency workflow revised')&&!!document.querySelector('.workflow-node')`,
      "v3 graph revision is applied",
      30000,
    );
    const revisedV3 = await evaluate(
      `(async()=>{const r=await fetch('/api/workflows/${workflow.workflowId}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    assert.ok(
      revisedV3.workflowVersion > detail.workflowVersion,
      "Friendly v3 revision advances workflow version",
    );
    assert.equal(revisedV3.graph.schemaVersion, 3);
    assert.deepEqual(
      revisedV3.graph.edges,
      detail.graph.edges,
      "Friendly revision preserves v3 data-flow edges",
    );
    assert.deepEqual(
      revisedV3.graph.nodes.map((node) => ({
        inputSchema: node.inputSchema,
        outputSchema: node.outputSchema,
      })),
      detail.graph.nodes.map((node) => ({
        inputSchema: node.inputSchema,
        outputSchema: node.outputSchema,
      })),
      "Friendly revision preserves v3 node schemas",
    );
    assert.equal(
      revisedV3.graph.nodes[0].instructions,
      "Produce the browser smoke workflow output with the friendly revision form.",
      "Friendly revision saves edited v3 node instructions",
    );
    pass("Friendly v3 revision preserves schemas and data-flow edges");
  }
  await wait(
    `![...document.querySelectorAll('[role=dialog]')].some(e=>e.checkVisibility())&&[...document.querySelectorAll('button')].some(e=>e.textContent.trim()==='Start'&&!e.disabled&&e.checkVisibility())`,
    "revision dialog closes and Start is available",
  );
  await click("Start");
  await wait(
    `(async()=>{const r=await fetch('/api/workflows/${workflow.workflowId}');if(!r.ok)return false;const body=await r.json();return body.state==='completed'||body.state==='failed'})()`,
    "workflow reaches a terminal state",
    45000,
  );
  const completed = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows/${workflow.workflowId}');return r.json()})()`,
  );
  assert.equal(
    completed.state,
    "completed",
    `Mocked node output satisfies criteria: ${JSON.stringify(completed)}`,
  );
  await wait(
    `document.querySelector('.workflow-node-panel')?.textContent.includes('Attempts')`,
    "node attempt details",
  );
  const attempts = completed.attempts;
  assert.ok(attempts.length >= 2, "Both nodes have persisted attempts");
  await wait(
    `(()=>{const latest=document.querySelector('.workflow-node-panel .workflow-attempt-card');const result=[...(latest?.querySelectorAll('details')??[])].find(node=>node.querySelector('summary')?.textContent.trim()==='Result');return !!result&&result.open})()`,
    "latest attempt opens its readable result",
  );
  await wait(
    `document.querySelector('.workflow-node-panel')?.textContent.includes('web-smoke-workflow-node-output')`,
    "latest node output appears as readable content",
  );
  assert.ok(
    await evaluate(
      `(()=>{const panel=document.querySelector('.workflow-node-panel');return !!panel&&!panel.querySelector('pre')&&!!panel.querySelector('.workflow-attempt-card summary')&&panel.innerText.includes('Attempts')&&!panel.querySelector('.workflow-attempt-error')&&!panel.innerText.includes('Output digest')&&!panel.innerText.includes('revision-')})()`,
    ),
    "Node input, result, and attempts render without raw JSON or revision identifiers",
  );
  await screenshot("workflow-detail-desktop");
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Met')`,
    "criteria reflect completed workflow",
  );
  await installVerificationFixture(workflow.workflowId);
  await send("Page.reload", { ignoreCache: true });
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "workflow detail after installing verifier report fixture",
  );
  await wait(
    `window.__rushdinoWorkflowVerificationFixtureApplied===true`,
    "mixed verifier report fixture applied to the detail response",
  );
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Smoke verifier found one met criterion and one unmet criterion.')`,
    "mixed verifier report is rendered",
  );
  const mixedVerification = await evaluate(
    `(()=>{const panel=document.querySelector('.workflow-criteria-panel');return {text:panel?.innerText??'',criteria:[...panel?.querySelectorAll('.workflow-criterion')??[]].map(item=>item.innerText),buttons:[...panel?.querySelectorAll('button')??[]].map(button=>button.innerText.trim())}})()`,
  );
  assert.ok(
    mixedVerification.text.includes(
      "Browser smoke verifier marks this criterion met",
    ) &&
      mixedVerification.text.includes(
        "Browser smoke verifier marks this criterion unmet",
      ),
    `Both verifier criteria are visible: ${JSON.stringify(mixedVerification)}`,
  );
  assert.ok(
    mixedVerification.criteria.length === 2 &&
      mixedVerification.criteria.some(
        (criterion) =>
          criterion.includes(
            "Browser smoke verifier marks this criterion met",
          ) &&
          criterion.includes("Met") &&
          !criterion.includes("Not met") &&
          criterion.includes(
            "Exact smoke evidence quote for the met criterion.",
          ),
      ) &&
      mixedVerification.criteria.some(
        (criterion) =>
          criterion.includes(
            "Browser smoke verifier marks this criterion unmet",
          ) &&
          criterion.includes("Not met") &&
          criterion.includes(
            "Exact smoke evidence quote for the unmet criterion.",
          ),
      ),
    `Verifier outcomes and exact quotes belong to their own criteria: ${JSON.stringify(mixedVerification.criteria)}`,
  );
  assert.ok(
    mixedVerification.buttons.includes("Open Prepare output") &&
      mixedVerification.buttons.includes("Open Verify output"),
    `Each evidence item exposes navigation to its source node: ${JSON.stringify(mixedVerification.buttons)}`,
  );
  await click("Open node prepare_output");
  await wait(
    `document.querySelector('.workflow-node-panel h3')?.textContent.trim().toLowerCase()==='prepare output'`,
    "evidence navigation selects its source node and opens the Node panel",
  );
  pass(
    "Verifier report shows mixed per-criterion results, exact quotes, and node navigation",
  );

  const malformedOutput = "browser-smoke-unreadable-verification-output";
  await evaluate(
    `sessionStorage.setItem('rushdinoWorkflowVerificationSmokeMode','malformed');true`,
  );
  await send("Page.reload", { ignoreCache: true });
  await wait(
    `window.__rushdinoWorkflowVerificationFixtureApplied===true`,
    "malformed verifier output fixture applied to the detail response",
  );
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Not verified')`,
    "unreadable verifier output remains unverified",
  );
  const malformedVerification = await evaluate(
    `(()=>{const panel=document.querySelector('.workflow-criteria-panel');return {text:panel?.innerText??'',raw:panel?.innerText.includes(${JSON.stringify(malformedOutput)})??false,pre:!!panel?.querySelector('pre')}})()`,
  );
  assert.ok(
    !malformedVerification.text.includes("Met") &&
      !malformedVerification.text.includes("Not met") &&
      !malformedVerification.raw &&
      !malformedVerification.pre,
    `Unreadable output remains unverified without showing raw payload data: ${JSON.stringify(malformedVerification)}`,
  );
  pass(
    "Malformed verifier output stays Not verified without exposing raw data",
  );

  await evaluate(
    `sessionStorage.setItem('rushdinoWorkflowVerificationSmokeMode','missing');true`,
  );
  await send("Page.reload", { ignoreCache: true });
  await wait(
    `window.__rushdinoWorkflowVerificationFixtureApplied===true`,
    "incomplete verifier report fixture applied to the detail response",
  );
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('The completion check could not be read')`,
    "incomplete verifier report is reported as unreadable",
  );
  const missingVerification = await evaluate(
    `(()=>{const panel=document.querySelector('.workflow-criteria-panel');return {text:panel?.innerText??'',criteria:[...panel?.querySelectorAll('.workflow-criterion')??[]].map(item=>item.innerText),raw:panel?.innerText.includes('Browser smoke report omitted its verdict and criterion results.')??false,pre:!!panel?.querySelector('pre')}})()`,
  );
  assert.ok(
    missingVerification.criteria.length === 2 &&
      missingVerification.criteria.every((criterion) =>
        criterion.includes("Not verified"),
      ),
    `A report missing required fields leaves every criterion Not verified: ${JSON.stringify(missingVerification.criteria)}`,
  );
  assert.ok(
    !missingVerification.raw && !missingVerification.pre,
    `Incomplete report remains summarized without exposing raw payload data: ${JSON.stringify(missingVerification)}`,
  );
  pass(
    "Incomplete verifier report leaves criteria Not verified without exposing raw data",
  );

  await click("Graph templates");
  await wait(
    `document.querySelector('[role="dialog"]')?.textContent.includes('Workflow templates')`,
    "Workflow templates dialog",
  );
  await input('input[aria-label="Template name"]', "Browser smoke template");
  await click("Save template");
  await wait(
    `document.querySelector('.workflow-template-list')?.textContent.includes('Browser smoke template')`,
    "saved template appears in its Project scope",
  );
  const templateInputSchema = {
    type: "object",
    properties: {
      topic: {
        type: "string",
        title: "Research topic",
        description: "A short topic for this run.",
        minLength: 3,
      },
      resultCount: {
        type: "integer",
        title: "Number of results",
        minimum: 1,
        maximum: 5,
        default: 2,
      },
      includeSources: {
        type: "boolean",
        title: "Include sources",
        default: true,
      },
      style: {
        type: "string",
        title: "Writing style",
        enum: ["brief", "detailed"],
        default: "brief",
      },
      context: { type: "string", title: "Additional context" },
      audience: { type: "string", title: "Audience" },
      region: { type: "string", title: "Region" },
      constraints: { type: "string", title: "Constraints" },
    },
    required: ["topic"],
    additionalProperties: true,
  };
  const templateFixture = await evaluate(
    `(async()=>{const graph=structuredClone(${JSON.stringify(detail.graph)});const inputSchema=${JSON.stringify(templateInputSchema)};graph.inputSchema=inputSchema;graph.input={savedContext:'Keep the saved template context'};const response=await fetch('/api/workflow-templates/commands',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({commandId:crypto.randomUUID(),projectId:${JSON.stringify(projectId)},action:'template_save',name:'Browser smoke structured inputs',expectedVersion:0,graph,inputSchema})});const body=await response.json();if(!response.ok)throw new Error(JSON.stringify(body));return body})()`,
  );
  assert.ok(
    templateFixture.templateId,
    "Structured input template fixture saved",
  );
  await click("Done");
  await wait(
    `!document.querySelector('[role="dialog"]')`,
    "close template dialog",
  );
  await click("Graph templates");
  await wait(
    `document.querySelector('.workflow-template-list')?.textContent.includes('Browser smoke structured inputs')`,
    "structured input template appears in the saved template list",
  );
  assert.ok(
    await evaluate(
      `(()=>{const row=[...document.querySelectorAll('.workflow-template-row')].find(node=>node.textContent.includes('Browser smoke structured inputs'));const button=row?.querySelector('button');button?.click();return !!button})()`,
    ),
    "Structured input template exposes Select",
  );
  await wait(
    `!!document.querySelector('#workflow-template-input-topic')&&!!document.querySelector('#workflow-template-input-resultCount')&&!!document.querySelector('#workflow-template-input-includeSources')&&!!document.querySelector('#workflow-template-input-style')`,
    "template schema creates labeled text, number, yes/no, and choice fields",
  );
  assert.ok(
    await evaluate(
      `(()=>{const dialog=document.querySelector('[role="dialog"]');return !dialog.querySelector('textarea')&&!dialog.innerText.includes('Input schema')&&!dialog.innerText.includes('Run input (JSON)')})()`,
    ),
    "Template form contains readable controls instead of schema or input JSON",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 480,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `(()=>{const d=document.querySelector('[role="dialog"]'),v=d?.querySelector('[data-slot="scroll-area-viewport"]');if(!v)return false;const r=d.getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight+1&&v.clientHeight>0&&v.scrollHeight>v.clientHeight})()`,
    "short mobile templates dialog has a bounded scrolling body",
  );
  assert.ok(
    await evaluate(
      `(()=>{const d=document.querySelector('[role="dialog"]');const owners=[...d.querySelectorAll('*')].filter(e=>/auto|scroll/.test(getComputedStyle(e).overflowY)&&e.scrollHeight>e.clientHeight+1);const footer=d.querySelector('.workflow-template-footer');const done=[...footer.querySelectorAll('button')].find(e=>e.textContent.trim()==='Done')?.getBoundingClientRect();const run=[...footer.querySelectorAll('button')].find(e=>e.textContent.trim()==='Run template')?.getBoundingClientRect();const close=[...d.querySelectorAll('button')].find(e=>e.textContent.trim()==='Close')?.getBoundingClientRect();return owners.length===1&&done&&done.top>=0&&done.bottom<=innerHeight&&run&&run.top>=0&&run.bottom<=innerHeight&&close&&close.top>=0&&close.bottom<=innerHeight})()`,
    ),
    "Selected template puts Run and Done in the fixed footer while fields scroll",
  );
  await click("Run template");
  await wait(
    `document.querySelector('.workflow-template-footer [role="alert"]')?.textContent.toLowerCase().includes('research topic')`,
    "template validation error stays in the fixed footer",
  );
  assert.ok(
    await evaluate(
      `(()=>{const footer=document.querySelector('.workflow-template-footer');const error=footer?.querySelector('[role="alert"]')?.getBoundingClientRect();const run=[...footer?.querySelectorAll('button')??[]].find(e=>e.textContent.trim()==='Run template')?.getBoundingClientRect();return !!error&&!!run&&error.top>=0&&error.bottom<=innerHeight&&run.top>=0&&run.bottom<=innerHeight})()`,
    ),
    "Template validation feedback remains visible alongside the fixed Run action",
  );
  await input(
    "#workflow-template-input-topic",
    "Mobile workflow template input smoke",
  );
  await input("#workflow-template-input-resultCount", "4");
  await select.chooseOption("#workflow-template-input-includeSources", "No");
  await select.chooseOption("#workflow-template-input-style", "detailed");
  await wait(
    `!document.querySelector('.workflow-template-footer [role="alert"]')`,
    "template validation feedback clears when the user edits an input",
  );
  await evaluate(
    `(()=>{const viewport=document.querySelector('[role="dialog"] [data-slot="scroll-area-viewport"]');viewport.scrollTo({top:viewport.scrollHeight,behavior:'instant'});return true})()`,
  );
  await wait(
    `(()=>{const d=document.querySelector('[role="dialog"]');const footer=d.querySelector('.workflow-template-footer');const done=[...footer.querySelectorAll('button')].find(e=>e.textContent.trim()==='Done')?.getBoundingClientRect();const run=[...footer.querySelectorAll('button')].find(e=>e.textContent.trim()==='Run template')?.getBoundingClientRect();return done&&done.top>=0&&done.bottom<=innerHeight&&run&&run.top>=0&&run.bottom<=innerHeight})()`,
    "scrolling template fields keeps Run and Done in the fixed footer",
  );
  await screenshot("workflow-templates-mobile-scroll");
  await click("Run template");
  await wait(
    `(location.pathname + location.search).includes('/workflows/work_')&&!(location.pathname + location.search).endsWith(${JSON.stringify("/workflows/" + workflow.workflowId)})&&!document.querySelector('[role=dialog]')&&!!document.querySelector('.workflow-node')`,
    "template run opens the created Workflow",
    30000,
  );
  await send("Emulation.clearDeviceMetricsOverride");
  const templateRunDetail = await evaluate(
    `(async()=>{const id=decodeURIComponent((location.pathname + location.search).split('/').at(-1));const response=await fetch('/api/workflows/'+id);if(!response.ok)throw new Error(await response.text());return response.json()})()`,
  );
  assert.deepEqual(
    templateRunDetail.graph.input,
    {
      savedContext: "Keep the saved template context",
      topic: "Mobile workflow template input smoke",
      resultCount: 4,
      includeSources: false,
      style: "detailed",
    },
    "Template form submits typed values to the immutable selected version",
  );
  await smokeNestedTemplateInputs({
    evaluate,
    input,
    selectOption: select.chooseOption,
    click,
    wait,
    screenshot,
    send,
    projectId,
    graph: templateRunDetail.graph,
    pass,
  });
  const unsupportedTemplateSchema = {
    type: "object",
    properties: {
      filters: { type: ["string", "number"] },
    },
    required: ["filters"],
    additionalProperties: false,
  };
  const unsupportedTemplate = await evaluate(
    `(async()=>{const graph=structuredClone(${JSON.stringify(templateRunDetail.graph)});const inputSchema=${JSON.stringify(unsupportedTemplateSchema)};graph.input={};graph.inputSchema=inputSchema;const response=await fetch('/api/workflow-templates/commands',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({commandId:crypto.randomUUID(),projectId:${JSON.stringify(projectId)},action:'template_save',name:'Browser smoke unsupported structured input',expectedVersion:0,graph,inputSchema})});const body=await response.json();if(!response.ok)throw new Error(JSON.stringify(body));return body})()`,
  );
  assert.ok(unsupportedTemplate.templateId);
  await click("Graph templates");
  await wait(
    `document.querySelector('.workflow-template-list')?.textContent.includes('Browser smoke unsupported structured input')`,
    "unsupported-schema template appears in its Project scope",
  );
  assert.ok(
    await evaluate(
      `(()=>{const row=[...document.querySelectorAll('.workflow-template-row')].find(node=>node.textContent.includes('Browser smoke unsupported structured input'));const button=row?.querySelector('button');button?.click();return !!button})()`,
    ),
  );
  await wait(
    `document.querySelector('.workflow-template-unsupported')?.textContent.includes('cannot collect')`,
    "unsupported structured input has a friendly explanation",
  );
  assert.ok(
    await evaluate(
      `(()=>{const dialog=document.querySelector('[role="dialog"]');const run=[...dialog.querySelectorAll('.workflow-template-footer button')].find(button=>button.textContent.includes('Run template'));return !!run?.disabled&&!dialog.querySelector('textarea')&&!dialog.innerText.includes('"filters"')})()`,
    ),
    "Unsupported structured inputs block the run without exposing schema JSON",
  );
  await click("Done");
  await wait(
    `!document.querySelector('[role="dialog"]')`,
    "close templates dialog",
  );
  pass(
    "Dependency graph, criteria, lifecycle, readable attempts, and typed template inputs work",
  );

  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat before legacy graph fixture",
  );
  const legacyRun = await evaluate(
    `(async()=>{const r=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({conversationId:'desktop',message:'web-smoke-workflow-legacy'})});const body=await r.json();if(!r.ok)throw new Error(JSON.stringify(body));return body})()`,
  );
  await wait(
    `(async()=>{const r=await fetch('/api/runs/${legacyRun.id}');if(!r.ok)return false;const body=await r.json();return ['completed','failed','aborted'].includes(body.snapshot.state)})()`,
    "legacy workflow creation run completes",
    30000,
  );
  const legacyRunResult = await evaluate(
    `(async()=>{const r=await fetch('/api/runs/${legacyRun.id}');return r.json()})()`,
  );
  assert.equal(legacyRunResult.snapshot.state, "completed");
  const legacyCatalog = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  const legacyWorkflow = legacyCatalog.items.find(
    (item) => item.objective === "Browser smoke legacy graph",
  );
  assert.ok(
    legacyWorkflow,
    "Legacy v2 fixture was created through workflow tool",
  );
  const legacyDetail = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows/${legacyWorkflow.workflowId}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.equal(legacyDetail.graph.schemaVersion, 2);
  assert.equal(
    legacyDetail.graph.edges,
    undefined,
    "Legacy graph omits v3 edges",
  );
  assert.equal(
    legacyDetail.graph.nodes[0].covers,
    undefined,
    "Legacy v2 node omits covers",
  );
  const exceptionsBeforeLegacy = exceptions.length;
  await send("Page.navigate", {
    url: `${base}/workflows/${legacyWorkflow.workflowId}`,
  });
  await wait(
    `document.querySelector('.quiet-header')?.textContent.includes('Browser smoke legacy graph')&&!!document.querySelector('.workflow-node')`,
    "legacy v2 graph renders",
  );
  await click("Criteria");
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Legacy graph fixture renders')`,
    "legacy v2 criteria render",
  );
  assert.ok(
    legacyDetail.availableActions.includes("revise"),
    "Queued legacy Workflow allows revision",
  );
  await click("Revise");
  await wait(
    `document.querySelector('[role="dialog"]')?.textContent.includes('Revise Workflow')`,
    "legacy Workflow revision dialog",
  );
  await input(
    "#workflow-revision-objective",
    "Legacy revision retains v2 graph",
  );
  await input(
    "#workflow-revision-step-legacy_step",
    "Legacy graph fixture node with revised instructions.",
  );
  await click("Save revision");
  await wait(
    `document.querySelector('.quiet-header')?.textContent.includes('Legacy revision retains v2 graph')&&!!document.querySelector('.workflow-node')`,
    "revised legacy graph remains visible",
    30000,
  );
  const revisedLegacy = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows/${legacyWorkflow.workflowId}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  assert.ok(
    revisedLegacy.workflowVersion > legacyDetail.workflowVersion,
    "Legacy revision advances workflow version",
  );
  assert.equal(
    revisedLegacy.graph.schemaVersion,
    2,
    "Revised legacy Workflow keeps schema version 2",
  );
  assert.equal(
    revisedLegacy.graph.edges,
    undefined,
    "Revised legacy Workflow still omits v3 edges",
  );
  assert.equal(
    revisedLegacy.graph.nodes[0].covers,
    undefined,
    "Revised legacy node still omits covers",
  );
  assert.equal(
    revisedLegacy.graph.nodes[0].instructions,
    "Legacy graph fixture node with revised instructions.",
    "Friendly revision control saves step instructions",
  );
  await wait(
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('Legacy graph fixture renders')`,
    "revised legacy criteria render",
  );
  assert.deepEqual(
    exceptions.slice(exceptionsBeforeLegacy),
    [],
    "Legacy v2 graph display and revision raise no browser runtime exception",
  );
  await screenshot("workflow-legacy-v2");
  pass("Legacy v2 graph renders and remains v2 after revision");

  await send("Page.navigate", {
    url: `${base}/workflows/missing-workflow-smoke`,
  });
  await wait(
    `document.querySelector('.workflow-detail-error')?.textContent.includes('Unable to load this workflow')`,
    "missing workflow error",
  );
  await click("Try again");
  await wait(
    `!!document.querySelector('.workflow-detail-error')`,
    "missing workflow retry remains recoverable",
  );
  await click("Back to Workflows");
  await wait(
    `/^\\/workflows\\/(?!missing-workflow-smoke)/.test((location.pathname + location.search))&&!!document.querySelector('.workflow-node')`,
    "return to the latest Workflow from a missing workflow",
  );
  pass("Missing workflow id exposes retry and navigation back to Workflows");

  await send("Page.navigate", {
    url: `${base}/workflows/${workflow.workflowId}`,
  });
  await wait(
    `!!document.querySelector('.workflow-node')`,
    "workflow detail at mobile viewport",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait("innerWidth===390", "mobile viewport resize");
  await click("Fit graph");
  await wait(
    graphAndPanelFit,
    "mobile graph and panel occupy separate visible regions",
  );
  const mobile = await evaluate(
    `({viewport:innerWidth,document:document.documentElement.scrollWidth,body:document.body.scrollWidth})`,
  );
  assert.ok(
    mobile.document <= mobile.viewport + 1 &&
      mobile.body <= mobile.viewport + 1,
    `Workflow detail has no page-level horizontal overflow on mobile: ${JSON.stringify(mobile)}`,
  );
  await screenshot("workflow-detail-mobile");
  pass("Workflow detail fits a 390px mobile viewport without page overflow");

  for (const width of [320, 390]) {
    await send("Emulation.setDeviceMetricsOverride", {
      width,
      height: 480,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await click("Fit graph");
    await wait(
      graphAndPanelFit,
      `graph nodes and panel fit ${width}×480 without overlap`,
    );
    assert.ok(
      await evaluate(
        `document.querySelector('.workflow-node').getBoundingClientRect().width>=100`,
      ),
      "A two-step graph remains readable instead of shrinking around empty world margins",
    );
    const graphHeight = await evaluate(
      `document.querySelector('.workflow-canvas').clientHeight`,
    );
    await click("Collapse workflow details");
    await wait(
      `document.querySelector('.workflow-canvas').clientHeight>${graphHeight}`,
      "collapsing details gives the mobile graph more space",
    );
    await click("Expand workflow details");
    await click("Fit graph");
    await wait(
      graphAndPanelFit,
      "expanding details refits graph beside its panel",
    );
  }
  await screenshot("workflow-detail-short-mobile");

  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const { title: legacyNoticeTitle } = await installLegacyNoticeFixture(
    workflow.workflowId,
  );
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat for historical Workflow notice compatibility",
  );
  await wait(
    `window.__rushdinoLegacyNoticeFixtureApplied===true`,
    "legacy notice and ordinary prose fixture loaded",
  );
  await wait(
    `!![...document.querySelectorAll('[aria-label^="RushDino:"]')].find(article=>article.innerText.includes('The Workflow did not complete.'))`,
    "historical failed Workflow notice is readable",
  );
  const legacyNotice = await evaluate(
    `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(item=>item.innerText.includes('The Workflow did not complete.'));const link=article?.querySelector('a');return {text:article?.innerText??'',linkText:link?.innerText?.trim()??'',href:link?.getAttribute('href')??null}})()`,
  );
  assert.ok(
    legacyNotice.linkText.length > 0 &&
      Array.from(legacyNotice.linkText).length <= 60 &&
      legacyNotice.linkText !== legacyNoticeTitle,
    `Historical Workflow link has a short label: ${JSON.stringify(legacyNotice)}`,
  );
  assert.ok(
    legacyNotice.href?.includes(`/workflows/${workflow.workflowId}`),
    `Historical notice links to the original Workflow: ${JSON.stringify(legacyNotice)}`,
  );
  assert.ok(
    legacyNotice.text.includes(
      "The Workflow did not complete. Open it to review the report and what needs attention.",
    ) &&
      !legacyNotice.text.includes("Status:") &&
      !legacyNotice.text.includes("node_failed"),
    `Historical failure is readable without raw status or error codes: ${JSON.stringify(legacyNotice)}`,
  );
  for (const prose of [
    "Ordinary agent prose says the earlier Workflow did not complete and remains unchanged.",
    "A follow-up note refers to an earlier Workflow in ordinary prose and remains unchanged.",
  ]) {
    assert.ok(
      await evaluate(
        `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(item=>item.textContent.includes(${JSON.stringify(prose)}));return !!article&&article.textContent.trim()===${JSON.stringify(prose)}&&!article.querySelector('a')})()`,
      ),
      `Unrelated agent prose remains plain and unchanged: ${prose}`,
    );
  }
  assert.ok(
    await evaluate(
      `(()=>{const article=[...document.querySelectorAll('[aria-label^="RushDino:"]')].find(item=>item.innerText.includes('The Workflow did not complete.'));const link=article?.querySelector('a');link?.click();return !!link})()`,
    ),
    "Historical Workflow link is actionable",
  );
  await wait(
    `(location.pathname + location.search).endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "historical notice opens its original Workflow",
  );
  pass(
    "Legacy failed Workflow notice is readable, short-linked, navigable, and scoped to the receipt",
  );

  assert.deepEqual(
    exceptions,
    [],
    "Browser raised no uncaught runtime exceptions",
  );
  await writeFile(
    join(output, "result.json"),
    `${JSON.stringify({ status: "passed", projectId, workflowId: workflow.workflowId, state: completed.state, attempts: attempts.length }, null, 2)}\n`,
  );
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
