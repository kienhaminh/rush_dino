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
    "about:blank",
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
      `(()=>{const node=[...document.querySelectorAll('button,a,summary')].find(item=>(item.textContent.trim()===${JSON.stringify(label)}||item.textContent.trim().includes(${JSON.stringify(label)})||item.getAttribute('aria-label')===${JSON.stringify(label)})&&item.checkVisibility()&&!item.disabled);node?.click();return !!node})()`,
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
  await send("Page.navigate", { url: `${base}/#/workflows` });
  await wait(
    `document.querySelector('h1')?.textContent==='Workflows'`,
    "workflow list",
  );
  await wait(
    `document.body.innerText.includes('No workflows yet')`,
    "empty workflow list",
  );
  pass("Workflow list is reachable and explains its empty state");

  await send("Page.navigate", { url: `${base}/#/chat` });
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
    `decodeURIComponent(location.hash.match(/^#\\/projects\\/([^/?]+)/)?.[1]??'')`,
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

  await send("Page.navigate", { url: `${base}/#/chat` });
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
    `location.hash.endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "internal Workflow link opens its detail route",
  );
  pass("rushdino://workflows links navigate to the Workflow detail route");

  await send("Page.navigate", { url: `${base}/#/projects/${projectId}` });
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
    `location.hash.endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
    "Project Workflow row opens its graph",
  );
  pass("Project Workflow row opens the linked detail graph");

  await send("Page.navigate", { url: `${base}/#/projects/${projectId}` });
  await wait(
    `document.querySelector('.project-header h1')?.textContent==='Workflow browser smoke'`,
    "Project before sidebar navigation",
  );
  await click("Workflows");
  await wait(`location.hash==='#/workflows'`, "Workflows sidebar destination");
  await wait(
    `!![...document.querySelectorAll('.workflow-list-item')].find(node=>node.textContent.includes('Browser smoke dependency workflow'))`,
    "created workflow appears in list",
  );
  await click("Browser smoke dependency workflow");
  await wait(
    `location.hash.endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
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
    pass("Available Workflow revision action opens and cancels safely");
  }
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
    `!![...document.querySelectorAll('.workflow-node-panel summary')].find(node=>node.textContent.trim()==='Latest output')`,
    "rendered latest node output",
  );
  await click("Latest output");
  await wait(
    `document.querySelector('.workflow-node-panel')?.textContent.includes('web-smoke-workflow-node-output')`,
    "latest node output is readable",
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
    `location.hash.endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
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
    mixedVerification.buttons.includes("Open node prepare_output") &&
      mixedVerification.buttons.includes("Open node verify_output"),
    `Each evidence item exposes navigation to its source node: ${JSON.stringify(mixedVerification.buttons)}`,
  );
  await click("Open node prepare_output");
  await wait(
    `document.querySelector('.workflow-node-panel h3')?.textContent==='prepare output'`,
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
    `(()=>{const panel=document.querySelector('.workflow-criteria-panel');return {text:panel?.innerText??'',disclosures:[...panel?.querySelectorAll('details')??[]].map(item=>({summary:item.querySelector('summary')?.innerText??'',text:item.textContent??''}))}})()`,
  );
  assert.ok(
    malformedVerification.disclosures.some(
      (item) =>
        /raw|output/i.test(item.summary) && item.text.includes(malformedOutput),
    ),
    `Unreadable verifier output remains available in a disclosure: ${JSON.stringify(malformedVerification)}`,
  );
  assert.ok(
    !malformedVerification.text.includes("Met") &&
      !malformedVerification.text.includes("Not met"),
    `Unreadable output does not infer a criterion result: ${JSON.stringify(malformedVerification.text)}`,
  );
  await click("Raw verification output");
  await wait(
    `document.querySelector('.workflow-criteria-panel details')?.open===true`,
    "raw verification output disclosure opens",
  );
  assert.equal(
    await evaluate(
      `document.querySelector('.workflow-criteria-panel details pre')?.textContent`,
    ),
    malformedOutput,
    "Raw verification output disclosure preserves the malformed bytes as text",
  );
  pass(
    "Malformed verifier output stays Not verified and exposes the raw output",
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
    `document.querySelector('.workflow-criteria-panel')?.textContent.includes('The verification report could not be read.')`,
    "incomplete verifier report is reported as unreadable",
  );
  const missingVerification = await evaluate(
    `(()=>{const panel=document.querySelector('.workflow-criteria-panel');return {text:panel?.innerText??'',criteria:[...panel?.querySelectorAll('.workflow-criterion')??[]].map(item=>item.innerText),disclosures:[...panel?.querySelectorAll('details')??[]].map(item=>({summary:item.querySelector('summary')?.innerText??'',text:item.textContent??''}))}})()`,
  );
  assert.ok(
    missingVerification.criteria.length === 2 &&
      missingVerification.criteria.every((criterion) =>
        criterion.includes("Not verified"),
      ),
    `A report missing required fields leaves every criterion Not verified: ${JSON.stringify(missingVerification.criteria)}`,
  );
  assert.ok(
    missingVerification.disclosures.some(
      (item) =>
        item.summary === "Raw verification output" &&
        item.text.includes(
          "Browser smoke report omitted its verdict and criterion results.",
        ),
    ),
    `Incomplete report remains available in the raw output disclosure: ${JSON.stringify(missingVerification.disclosures)}`,
  );
  pass(
    "Incomplete verifier report leaves criteria Not verified and exposes the raw output",
  );

  await click("Templates");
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
  assert.ok(
    await evaluate(
      `(()=>{const button=[...document.querySelector('[role="dialog"]')?.querySelectorAll('button')??[]].find(node=>node.textContent.trim()==='Done');button?.click();return !!button})()`,
    ),
    "Workflow templates dialog exposes Done",
  );
  await wait(
    `!document.querySelector('[role="dialog"]')`,
    "close templates dialog",
  );
  pass(
    "Dependency graph, criteria, lifecycle, node evidence, and template save work",
  );

  await send("Page.navigate", { url: `${base}/#/chat` });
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
    url: `${base}/#/workflows/${legacyWorkflow.workflowId}`,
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
    url: `${base}/#/workflows/missing-workflow-smoke`,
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
  await click("Back to workflows");
  await wait(
    `location.hash==='#/workflows'&&!!document.querySelector('h1')`,
    "return from missing workflow",
  );
  pass("Missing workflow id exposes retry and navigation back to list");

  await send("Page.navigate", {
    url: `${base}/#/workflows/${workflow.workflowId}`,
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

  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const { title: legacyNoticeTitle } = await installLegacyNoticeFixture(
    workflow.workflowId,
  );
  await send("Page.navigate", { url: `${base}/#/chat` });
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
    `location.hash.endsWith(${JSON.stringify(`/workflows/${workflow.workflowId}`)})&&!!document.querySelector('.workflow-node')`,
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
