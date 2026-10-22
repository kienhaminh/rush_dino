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
import { smokeStudios } from "./smoke-studios.mjs";
import { createSelectHelpers } from "./select-helpers.mjs";
import { smokeProjectFiles } from "./smoke-project-files.mjs";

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
let failWorkflowListRequest = false;
let interceptedWorkflowListRequests = 0;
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
      const failedWorkflowCatalog =
        failWorkflowListRequest &&
        request.method === "GET" &&
        requestUrl.pathname === "/api/workflows";
      const failedChatRun =
        forceFailedChatRun &&
        request.method === "GET" &&
        requestUrl.pathname === "/api/runs" &&
        requestUrl.searchParams.get("conversationId") === "desktop" &&
        requestUrl.searchParams.get("kind") === "assistant";
      const method =
        failedWorkflowCatalog || failedChatRun
          ? "Fetch.fulfillRequest"
          : "Fetch.continueRequest";
      const responseBody = failedChatRun
        ? {
            items: [
              {
                id: "smoke-forced-failure",
                state: "failed",
                title: "Smoke failure fixture",
                error: "Smoke failure fixture",
                model: "benchmark",
              },
            ],
          }
        : { error: "Workflow service unavailable" };
      const params =
        method === "Fetch.fulfillRequest"
          ? {
              requestId,
              responseCode: failedChatRun ? 200 : 503,
              responseHeaders: [
                { name: "Content-Type", value: "application/json" },
              ],
              body: Buffer.from(JSON.stringify(responseBody)).toString(
                "base64",
              ),
            }
          : { requestId };
      if (failedWorkflowCatalog) interceptedWorkflowListRequests += 1;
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
      `(async()=>{const data=await (await fetch('/api/conversations/desktop')).json();const meter=document.querySelector('[role="meter"][aria-label="Context window used"]');return {label:document.querySelector('.context-total').getAttribute('aria-label'),used:meter?Number(meter.getAttribute('aria-valuenow')):null,limit:meter?Number(meter.getAttribute('aria-valuemax')):null,reported:data.latestMetrics.contextTokens??data.latestMetrics.promptTokens,reportedLimit:data.latestMetrics.limitTokens}})()`,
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
      `document.querySelector('.context-window').textContent.includes('Estimated allocation') || document.querySelector('.context-window').textContent.includes('Detailed allocation unavailable')`,
      "Trace allocation resolves or reports unavailable honestly",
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
  const clickLibraryFilter = async (label) => {
    const clicked = await evaluate(
      `(()=>{const toolbar=document.querySelector('[aria-label="Filter Library"]');const tab=[...toolbar?.querySelectorAll('[role="tab"]')??[]].find(node=>node.textContent.trim().startsWith(${JSON.stringify(label)})&&node.checkVisibility()&&!node.disabled);tab?.click();return !!tab})()`,
    );
    assert.ok(clicked, `Visible enabled Library filter: ${label}`);
  };
  const clickLibraryFolder = async (label) => {
    const clicked = await evaluate(
      `(()=>{const summary=document.querySelector('.project-library-outline summary[aria-label="${label}"]');if(!summary||!summary.checkVisibility())return false;summary.click();return true})()`,
    );
    assert.ok(clicked, `Visible Library folder disclosure: ${label}`);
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
    await evaluate(`location.hash = ${JSON.stringify(path)}`);
    await wait(`!!document.querySelector(${JSON.stringify(selector)})`, path);
  };
  const waitForInlineReader = async (selector, label) => {
    await wait(`!!document.querySelector(${JSON.stringify(selector)})`, label);
    assert.equal(
      await evaluate(`!!document.querySelector('[role="dialog"]')`),
      false,
      `${label} is shown inline without opening a modal`,
    );
  };
  const backToDocuments = async (label) => {
    await click("Back to documents");
    await wait(
      `!document.querySelector('[aria-label="Spec reader"], .project-upload-reader') && !!document.querySelector('[aria-label="Filter Library"]')`,
      label,
    );
  };
  const assertProjectOverviewLayout = async (projectId) => {
    const detail = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${encodeURIComponent(projectId)}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    const expectedCounts = {
      Executions: detail.workflows.length,
      Running: detail.workflows.filter((workflow) =>
        ["queued", "executing", "waiting_for_input", "cancelling"].includes(
          workflow.state,
        ),
      ).length,
      Completed: detail.workflows.filter(
        (workflow) => workflow.state === "completed",
      ).length,
      Failed: detail.workflows.filter((workflow) => workflow.state === "failed")
        .length,
    };
    const displayedCounts = await evaluate(`(()=>{
      const group=[...document.querySelectorAll('[aria-label="Execution counts"]')]
        .find(node=>node.checkVisibility());
      if(!group)return null;
      return [...group.children].map(node=>{
        const parts=[...node.children].map(child=>child.innerText.trim()).filter(Boolean);
        return {label:parts[0],value:Number(parts.at(-1))};
      });
    })()`);
    assert.ok(displayedCounts, "Visible workflow counts on Project Overview");
    assert.deepEqual(
      Object.fromEntries(
        displayedCounts.map(({ label, value }) => [label, value]),
      ),
      expectedCounts,
      "Project Overview workflow counts match linked workflow data",
    );

    const geometry = await evaluate(`(()=>{
      const visibleHeading=(label)=>[...document.querySelectorAll('h2')]
        .find(node=>node.textContent.trim()===label&&node.checkVisibility());
      const workflow=visibleHeading('Executions')?.closest('section');
      const folders=visibleHeading('Folders')?.closest('section');
      const primary=workflow?.parentElement;
      const rail=folders?.parentElement;
      if(!workflow||!folders||!primary||!rail)return null;
      const rect=(node)=>{const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height}};
      const counts=[...document.querySelectorAll('[aria-label="Execution counts"]')]
        .find(node=>node.checkVisibility());
      if(!counts)return null;
      return {
        primary:rect(primary),rail:rect(rail),folders:rect(folders),
        counts:rect(counts),workflow:rect(workflow),
        viewportWidth:innerWidth,
        specsVisible:[...primary.querySelectorAll('h2')].some(node=>node.textContent.trim().startsWith('Specs')&&node.checkVisibility()),
      };
    })()`);
    assert.ok(
      geometry,
      "Project Overview workflow and rail sections are visible",
    );
    assert.ok(
      geometry.viewportWidth > 1000
        ? geometry.primary.right <= geometry.rail.left + 1 &&
            Math.abs(geometry.primary.top - geometry.rail.top) <= 8
        : geometry.primary.bottom <= geometry.rail.top + 1 &&
            Math.abs(geometry.primary.left - geometry.rail.left) <= 8,
      `Project Overview uses its responsive columns at ${geometry.viewportWidth}px: ${JSON.stringify(geometry)}`,
    );
    assert.ok(
      geometry.folders.left >= geometry.rail.left,
      `Folders are inside the right rail: ${JSON.stringify(geometry)}`,
    );
    assert.ok(
      geometry.counts.left >= geometry.primary.left - 1 &&
        geometry.counts.right <= geometry.primary.right + 1 &&
        geometry.counts.top < geometry.workflow.top,
      `Workflow counts are above the workflow summary in the primary column: ${JSON.stringify(geometry)}`,
    );
    assert.ok(geometry.specsVisible, "Compact Specs summary is visible");
    return geometry;
  };
  const assertProjectWindowToolbar = async () => {
    const geometry = await evaluate(`(()=>{
      const toolbar=[...document.querySelectorAll('header.quiet-header')]
        .find(node=>node.checkVisibility()&&node.textContent.includes('Projects'));
      if(!toolbar)return null;
      const rect=(node)=>{const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height}};
      return {
        header:rect(toolbar),viewport:{width:innerWidth,height:innerHeight},
        controls:[...toolbar.querySelectorAll('button')]
          .filter(node=>node.checkVisibility())
          .map(node=>({label:node.getAttribute('aria-label'),...rect(node)})),
      };
    })()`);
    assert.ok(geometry, "Visible Project window toolbar");
    assert.ok(
      geometry.header.left >= 0 &&
        geometry.header.right <= geometry.viewport.width &&
        geometry.header.top >= 0 &&
        geometry.header.bottom <= geometry.viewport.height,
      `Project toolbar fits inside the viewport: ${JSON.stringify(geometry)}`,
    );
    assert.ok(
      geometry.controls.length >= 2 &&
        geometry.controls.every(
          (control) =>
            control.label &&
            control.width > 0 &&
            control.height > 0 &&
            control.left >= geometry.header.left &&
            control.right <= geometry.header.right &&
            control.top >= geometry.header.top &&
            control.bottom <= geometry.header.bottom,
        ),
      `Project toolbar actions are labeled and fully reachable: ${JSON.stringify(geometry)}`,
    );
    return geometry;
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
  if (process.argv.includes("--tool-activity")) {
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
  } else if (process.argv.includes("--studios")) {
    await smokeStudios({
      base,
      output,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--project-files")) {
    await smokeProjectFiles({
      base,
      temporary,
      send,
      evaluate,
      wait,
      click,
      input,
      screenshot,
      pass,
    });
  } else if (process.argv.includes("--project-documents")) {
    await send("Page.navigate", { url: base });
    await wait(
      `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "Main composer",
    );
    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await click("New project");
    await input('[role="dialog"] input[name="name"]', "Web smoke documents");
    await input(
      '[role="dialog"] textarea[name="description"]',
      "Disposable Project Specs and Library browser fixture.",
    );
    await click("Create project");
    await wait(
      `document.querySelector('h1')?.textContent === 'Web smoke documents'`,
      "Project detail",
    );
    const projectId = await evaluate(
      `decodeURIComponent(location.hash.match(/^#\\/projects\\/([^/?]+)/)?.[1] ?? '')`,
    );
    assert.match(projectId, /^proj_[a-zA-Z0-9_-]+$/, "Project id in route");
    await assertProjectWindowToolbar();
    const mainMarkMask = await evaluate(
      `(()=>{const mark=document.querySelector('.project-main-mark');if(!mark)return null;const style=getComputedStyle(mark);return style.maskImage||style.webkitMaskImage})()`,
    );
    assert.ok(
      mainMarkMask && mainMarkMask !== "none",
      `Main header mark has a loaded branded mask: ${mainMarkMask}`,
    );
    const projectChatHref = await evaluate(
      `(()=>[...document.querySelectorAll('.project-toolbar a')].find(node=>node.textContent.includes('Talk to Dino')&&node.checkVisibility())?.getAttribute('href')??null)()`,
    );
    assert.ok(
      projectChatHref?.endsWith("/chat"),
      `Talk to Dino points to Main chat: ${projectChatHref}`,
    );
    await evaluate(
      `(()=>{const link=[...document.querySelectorAll('.project-toolbar a')].find(node=>node.textContent.includes('Talk to Dino')&&node.checkVisibility());if(!link)throw new Error('Talk to Dino link is not visible');link.click()})()`,
    );
    await wait(
      `location.hash.endsWith('/chat') && !!document.querySelector('textarea[aria-label="Message RushDino"]')`,
      "Talk to Dino opens Main chat",
    );
    await route(`/projects/${projectId}`, ".project-header h1");
    await screenshot("project-header-toolbar");
    pass(
      "Project header Talk to Dino opens Main chat and renders the branded controls",
    );
    const availableWorkflows = await evaluate(
      `(async()=>{const r=await fetch('/api/workflows');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    assert.ok(
      Array.isArray(availableWorkflows.items),
      "Workflow catalog response",
    );
    if (availableWorkflows.items.length === 0) {
      await click("Link execution");
      await wait(
        `document.querySelector('[role="dialog"] h2')?.textContent === 'Link execution' && document.querySelector('[role="dialog"]')?.textContent.includes('No executions available')`,
        "empty Link execution state",
      );
      assert.equal(
        await evaluate(
          `[...document.querySelectorAll('[role="dialog"] button')].find(node=>node.textContent.trim()==='Link execution')?.disabled`,
        ),
        true,
        "Link action is disabled when there are no workflows",
      );
      await click("Cancel");
      await wait(
        "!document.querySelector('[role=\"dialog\"]')",
        "cancel empty workflow link",
      );
      const emptyProjectWorkflows = await evaluate(
        `(async()=>{const r=await fetch('/api/projects/${projectId}/workflows');return r.json()})()`,
      );
      assert.deepEqual(
        emptyProjectWorkflows.items,
        [],
        "Cancel leaves links empty",
      );

      await send("Page.reload");
      await wait(
        `document.querySelector('.project-header h1')?.textContent === 'Web smoke documents'`,
        "Project reload before workflow error state",
      );
      failWorkflowListRequest = true;
      await send("Fetch.enable", {
        patterns: [
          { urlPattern: "*://*/api/workflows", requestStage: "Request" },
        ],
      });
      await click("Link execution");
      await wait(
        `document.querySelector('[role="dialog"]')?.textContent.includes('Unable to load execution choices')`,
        "workflow catalog error state",
        30000,
      );
      assert.ok(
        interceptedWorkflowListRequests > 0,
        "Workflow request failure was injected",
      );
      assert.equal(
        fetchInterceptionError,
        undefined,
        "Workflow failure response delivered",
      );
      await click("Cancel");
      await wait(
        "!document.querySelector('[role=\"dialog\"]')",
        "cancel failed workflow link",
      );
      failWorkflowListRequest = false;
      await send("Fetch.disable");
      const afterErrorProjectWorkflows = await evaluate(
        `(async()=>{const r=await fetch('/api/projects/${projectId}/workflows');return r.json()})()`,
      );
      assert.deepEqual(
        afterErrorProjectWorkflows.items,
        [],
        "Error and cancel leave links empty",
      );
      pass(
        "Link execution empty and error states cancel without changing the Project",
      );
    }
    const projectRun = async (message, label) => {
      const run = await evaluate(
        `(async()=>{const r=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({projectId:${JSON.stringify(projectId)},conversationId:'desktop',message:${JSON.stringify(message)}})});const body=await r.json();if(!r.ok)throw new Error(JSON.stringify(body));return body})()`,
      );
      assert.ok(run.id, `${label} created: ${JSON.stringify(run)}`);
      await wait(
        `(async()=>{const r=await fetch('/api/runs/${run.id}');if(!r.ok)return false;const body=await r.json();return ['completed','failed','aborted'].includes(body.snapshot.state)})()`,
        `${label} completes`,
        30000,
      );
      const result = await evaluate(
        `(async()=>{const r=await fetch('/api/runs/${run.id}');return r.json()})()`,
      );
      assert.equal(
        result.snapshot.state,
        "completed",
        `${label} through real project-scoped tools: ${JSON.stringify(result.snapshot)}`,
      );
      return result;
    };
    await wait(
      `!![...document.querySelectorAll('[role="tab"]')].find(node => node.textContent.trim() === 'Overview')`,
      "Project overview tabs",
    );
    await click("Open in Library");
    await wait(
      `location.hash.includes('tab=library') && !!document.querySelector('[aria-label="Filter Library"]')`,
      "Project documents empty state",
    );
    await wait(
      `document.body.textContent.includes('No documents yet')`,
      "empty Documents state",
    );
    assert.ok(
      await evaluate(
        `(()=>{const layout=document.querySelector('.project-library-reader-layout').getBoundingClientRect();const empty=document.querySelector('.project-library-empty-pane').getBoundingClientRect();return Math.abs(empty.x+empty.width/2-layout.x-layout.width/2)<1})()`,
      ),
      "Empty Library is centered across the full content area",
    );
    await screenshot("project-documents-empty");
    pass("Project overview and Documents distinguish empty Specs and uploads");

    const slug = "browser-access";
    const specTitle = "Browser access review";
    const specMarker = "web-smoke-spec-content-731";
    await evaluate(
      `location.hash = ${JSON.stringify(`/projects/${projectId}?tab=library&spec=${slug}`)}`,
    );
    await waitForInlineReader(
      '[aria-label="Spec reader"]',
      "missing Spec reader",
    );
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Spec could not be loaded')`,
      "missing Spec error state",
    );
    assert.ok(
      await evaluate(
        `[...document.querySelectorAll('[aria-label="Spec reader"] button')].some(node => node.textContent.trim() === 'Try again' && !node.disabled)`,
      ),
      "deep-linked missing Spec exposes retry in the inline reader",
    );
    await projectRun("web-smoke-project-documents-draft", "Project draft run");
    const draftData = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${projectId}/specs/${slug}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    assert.equal(draftData.revisions[0].state, "draft");
    assert.ok(draftData.revisions[0].content.includes(specMarker));
    await click("Try again");
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('${specTitle}') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('${specMarker}'))`,
      "retried draft content and status",
    );
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Draft')`,
      "draft status",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('[aria-label="Spec reader"] *')].filter(node => node.checkVisibility() && node.children.length === 0 && node.textContent.trim() === 'Draft').length`,
      ),
      1,
      "A single-revision Spec shows its Draft state once",
    );
    const renderedHeadings = await evaluate(
      `[...document.querySelectorAll('[aria-label="Spec reader"] h1, [aria-label="Spec reader"] h2, [aria-label="Spec reader"] h3')].map(node => node.textContent.trim())`,
    );
    assert.ok(
      renderedHeadings.includes("Goal") &&
        renderedHeadings.includes("Scope") &&
        renderedHeadings.includes("Acceptance criteria"),
      `Spec Markdown headings render as headings: ${JSON.stringify(renderedHeadings)}`,
    );
    await wait(
      `[...document.querySelectorAll('.project-library-outline button')].some(node => node.getAttribute('aria-label') === 'Open Spec ${specTitle}' && node.checkVisibility())`,
      "newly created Spec appears in the document outline",
    );
    const desktopSpecLayout = await evaluate(`(()=>{
      const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');
      const reader=document.querySelector('[aria-label="Spec reader"]');
      if(!outline||!reader)return null;
      const rect=node=>{const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width}};
      return {outline:rect(outline),reader:rect(reader)};
    })()`);
    assert.ok(
      desktopSpecLayout &&
        desktopSpecLayout.outline.width >= 248 &&
        desktopSpecLayout.outline.width <= 272 &&
        Math.min(
          desktopSpecLayout.outline.bottom,
          desktopSpecLayout.reader.bottom,
        ) >
          Math.max(
            desktopSpecLayout.outline.top,
            desktopSpecLayout.reader.top,
          ) &&
        (desktopSpecLayout.outline.right <= desktopSpecLayout.reader.left + 1 ||
          desktopSpecLayout.reader.right <= desktopSpecLayout.outline.left + 1),
      `Desktop document outline sits beside the Spec reader at 248–272px: ${JSON.stringify(desktopSpecLayout)}`,
    );
    await screenshot("project-documents-spec-draft");
    pass(
      "Deep-linked Spec reader retries a missing Spec and renders its real draft",
    );
    await backToDocuments("return from the draft to documents");
    const librarySearchCount = await evaluate(
      `[...document.querySelectorAll('input[aria-label="Search the Library"]')].filter(node => node.checkVisibility()).length`,
    );
    assert.equal(
      librarySearchCount,
      1,
      "Documents use one shared Library search",
    );
    await clickLibraryFilter("Specs");
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('Specs'));return selected?.getAttribute('aria-selected')==='true'&&[...document.querySelectorAll('button')].some(node=>node.checkVisibility()&&node.textContent.includes('${specTitle}'))})()`,
      "Specs filter shows the persisted draft",
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[role="tab"]') && [...document.querySelectorAll('[role="tab"]')].some(node => node.textContent.trim() === 'Overview')`,
      "persisted Project sections",
    );
    await click("Overview");
    await wait(
      `[...document.querySelectorAll('button')].some(node => node.getAttribute('aria-label') === 'Open Spec ${specTitle}' && node.checkVisibility())`,
      "draft discovered in the Project overview",
    );
    assert.ok(
      await evaluate(
        `document.body.textContent.includes('${specTitle}') && document.body.textContent.includes('Draft')`,
      ),
      "Project overview shows the draft title and state",
    );
    await assertProjectOverviewLayout(projectId);
    await screenshot("project-documents-overview-draft");
    await click("Project settings");
    await wait(
      `!!document.querySelector('[role="dialog"] input[name="name"]')`,
      "Project settings editor",
    );
    assert.equal(
      await evaluate(
        `document.querySelector('[role="dialog"] input[name="name"]')?.value`,
      ),
      "Web smoke documents",
      "Project settings opens the existing project in the editor",
    );
    await click("Cancel");
    await wait(
      "!document.querySelector('[role=\"dialog\"]')",
      "close Project settings",
    );
    pass("Project settings opens the existing project editor");
    await click(`Open Spec ${specTitle}`);
    await waitForInlineReader(
      '[aria-label="Spec reader"]',
      "overview Spec reader",
    );
    await wait(
      `location.hash.includes('tab=library') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('${specMarker}') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Draft')`,
      "overview opens the persisted draft in Documents",
    );
    pass("Overview discovery opens the same persisted Spec in Documents");
    await backToDocuments("close overview Spec reader before mobile Overview");
    await click("Overview");
    await send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await click("Overview");
    await wait(
      `(()=>{const tabs=[...document.querySelectorAll('[role="tab"]')];const overview=tabs.find(node=>node.textContent.trim()==='Overview');const library=tabs.find(node=>node.textContent.trim()==='Library');return location.hash.includes('tab=overview')&&overview?.getAttribute('aria-selected')==='true'&&overview?.hasAttribute('data-active')&&!library?.hasAttribute('data-active')&&library?.getAttribute('aria-selected')==='false'&&document.body.textContent.includes('${specTitle}')&&[...document.querySelectorAll('h2')].some(node=>node.textContent.trim().startsWith('Specs')&&node.checkVisibility())})()`,
      "mobile Overview selection and seeded draft",
    );
    assert.ok(
      await evaluate(
        "document.documentElement.scrollWidth <= window.innerWidth",
      ),
      "Project Overview fits the mobile viewport without horizontal overflow",
    );
    const overviewViewport = await evaluate(`(()=>{
      const panel=[...document.querySelectorAll('[role="tabpanel"]')]
        .find(node=>node.checkVisibility());
      if(!panel)return null;
      return {clientWidth:panel.clientWidth,scrollWidth:panel.scrollWidth};
    })()`);
    assert.ok(
      overviewViewport &&
        overviewViewport.scrollWidth <= overviewViewport.clientWidth + 1,
      `Project Overview content does not scroll horizontally on mobile: ${JSON.stringify(overviewViewport)}`,
    );
    await assertProjectOverviewLayout(projectId);
    await screenshot("project-documents-mobile-overview-draft");
    pass(
      "Mobile Overview shows the persisted draft without horizontal overflow",
    );
    await click(`Open Spec ${specTitle}`);
    await waitForInlineReader(
      '[aria-label="Spec reader"]',
      "mobile Spec reader",
    );
    const mobileSpecLayout = await evaluate(`(()=>{
      const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');
      const reader=document.querySelector('[aria-label="Spec reader"]');
      if(!outline||!reader)return null;
      const rect=node=>{const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width}};
      return {outline:rect(outline),reader:rect(reader),viewportWidth:innerWidth,documentWidth:document.documentElement.scrollWidth};
    })()`);
    assert.ok(
      mobileSpecLayout &&
        mobileSpecLayout.outline.left >= 0 &&
        mobileSpecLayout.reader.left >= 0 &&
        mobileSpecLayout.outline.right <= 390 &&
        mobileSpecLayout.reader.right <= 390 &&
        mobileSpecLayout.documentWidth <= mobileSpecLayout.viewportWidth &&
        Math.min(
          mobileSpecLayout.outline.right,
          mobileSpecLayout.reader.right,
        ) -
          Math.max(
            mobileSpecLayout.outline.left,
            mobileSpecLayout.reader.left,
          ) >=
          Math.min(
            mobileSpecLayout.outline.width,
            mobileSpecLayout.reader.width,
          ) *
            0.8 &&
        (mobileSpecLayout.outline.bottom <= mobileSpecLayout.reader.top ||
          mobileSpecLayout.reader.bottom <= mobileSpecLayout.outline.top),
      `Mobile document outline stacks with the reader without horizontal overflow: ${JSON.stringify(mobileSpecLayout)}`,
    );
    await screenshot("project-documents-mobile-spec-reader");
    await backToDocuments("close mobile Spec reader");
    await click("Overview");
    await click("Project settings");
    await wait(
      `!!document.querySelector('[role="dialog"] input[name="name"]')`,
      "mobile Project settings editor",
    );
    const settingsDialog = await evaluate(`(()=>{
      const dialog=document.querySelector('[role="dialog"][data-slot="dialog-content"]');
      if(!dialog)return null;
      const rect=dialog.getBoundingClientRect();
      return {left:rect.left,right:rect.right,clientWidth:dialog.clientWidth,scrollWidth:dialog.scrollWidth};
    })()`);
    assert.ok(
      settingsDialog &&
        settingsDialog.left >= 0 &&
        settingsDialog.right <= 390 &&
        settingsDialog.scrollWidth <= settingsDialog.clientWidth + 1,
      `Mobile Project settings fits without horizontal scrolling: ${JSON.stringify(settingsDialog)}`,
    );
    await click("Cancel");
    await wait(
      "!document.querySelector('[role=\"dialog\"]')",
      "close mobile Project settings editor",
    );
    await send("Emulation.setDeviceMetricsOverride", {
      width: 768,
      height: 844,
      deviceScaleFactor: 1,
      mobile: false,
    });
    assert.ok(
      await evaluate(
        "document.documentElement.scrollWidth <= window.innerWidth",
      ),
      "Project Overview fits a narrow desktop viewport without horizontal overflow",
    );
    const narrowOverview = await evaluate(`(()=>{
      const panel=[...document.querySelectorAll('[role="tabpanel"]')]
        .find(node=>node.checkVisibility());
      if(!panel)return null;
      return {clientWidth:panel.clientWidth,scrollWidth:panel.scrollWidth};
    })()`);
    assert.ok(
      narrowOverview &&
        narrowOverview.scrollWidth <= narrowOverview.clientWidth + 1,
      `Project Overview content does not scroll horizontally at 768px: ${JSON.stringify(narrowOverview)}`,
    );
    await assertProjectOverviewLayout(projectId);
    await send("Emulation.setDeviceMetricsOverride", {
      width: 1440,
      height: 900,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await click(`Open Spec ${specTitle}`);
    await waitForInlineReader(
      '[aria-label="Spec reader"]',
      "reopen draft reader",
    );
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('${specMarker}') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Draft'))`,
      "reopen the draft after mobile Overview",
    );

    await projectRun(
      "web-smoke-project-documents-submit",
      "Project submit run",
    );
    const submittedData = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${projectId}/specs/${slug}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    const submittedRevision = submittedData.revisions.find(
      (revision) => revision.state === "submitted",
    );
    assert.ok(submittedRevision, "submitted revision from real spec tool");
    await send("Page.reload");
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Awaiting approval') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('${specMarker}'))`,
      "submitted revision content and status after reload",
    );
    await wait(
      `!!document.querySelector('[aria-label="Spec reader"] [aria-label="Operator decision"] textarea')`,
      "operator decision note field",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('[aria-label="Spec reader"] button')].find(node => node.textContent.trim() === 'Request Changes')?.disabled`,
      ),
      true,
      "requesting changes requires a note",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('[aria-label="Spec reader"] button')].find(node => node.textContent.trim() === 'Reject')?.disabled`,
      ),
      true,
      "rejecting requires a note",
    );
    const decisionNote = "Clarify the supported browser boundary.";
    await input(
      '[aria-label="Spec reader"] textarea[id^="spec-note-"]',
      decisionNote,
    );
    await click("Request Changes");
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Last note: ${decisionNote}') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Draft'))`,
      "request-changes note persists and the revision returns to draft",
    );
    pass(
      "Operator change requests require a note and return the submitted revision to draft",
    );

    await projectRun(
      "web-smoke-project-documents-submit",
      "Project resubmit run",
    );
    await send("Page.reload");
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Awaiting approval')`,
      "resubmitted revision after reload",
    );
    const competitor = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${projectId}/specs/${slug}/revisions/${submittedRevision.id}/decision',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({decision:'approve'})});const body=await r.json();return {status:r.status,body}})()`,
    );
    assert.equal(competitor.status, 200, JSON.stringify(competitor.body));
    assert.equal(competitor.body.revision.state, "approved");
    await click("Approve");
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Action could not be completed')`,
      "stale operator decision conflict",
    );
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Current r1') && !document.querySelector('[aria-label="Spec reader"] [aria-label="Operator decision"]')`,
      "conflict refetches the approved revision and removes stale decisions",
    );
    await screenshot("project-documents-spec-conflict-refetched");
    pass(
      "A stale approval reports the conflict and refreshes persisted Spec state",
    );

    await backToDocuments("close conflict reader");
    await projectRun(
      "web-smoke-project-documents-revision-two",
      "Second Spec draft run",
    );
    await projectRun(
      "web-smoke-project-documents-submit",
      "Second Spec submit run",
    );
    const history = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${projectId}/specs/${slug}');if(!r.ok)throw new Error(await r.text());return r.json()})()`,
    );
    assert.ok(
      history.revisions.some(
        (revision) => revision.state === "approved" && revision.number === 1,
      ),
    );
    assert.ok(
      history.revisions.some((revision) => revision.state === "submitted"),
    );
    await clickLibraryFilter("Needs review");
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('Needs review'));return selected?.getAttribute('aria-selected')==='true'&&[...document.querySelectorAll('button')].some(node=>node.checkVisibility()&&node.textContent.includes('${specTitle}')&&node.textContent.includes('Needs review'))})()`,
      "Needs review filter shows the submitted Spec",
    );
    await clickLibraryFilter("Specs");
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('Specs'));return selected?.getAttribute('aria-selected')==='true'&&[...document.querySelectorAll('button')].some(node=>node.checkVisibility()&&node.textContent.includes('${specTitle}'))})()`,
      "Specs filter includes the submitted Spec",
    );
    pass(
      "Library filters distinguish all Specs from submitted Specs needing review",
    );
    await evaluate(
      `location.hash = ${JSON.stringify(`/projects/${projectId}?tab=library&spec=${slug}`)}`,
    );
    await send("Page.reload");
    await waitForInlineReader(
      '[aria-label="Spec reader"]',
      "submitted proposal reader",
    );
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Changes from r1') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('AC-2: A reviewer can compare proposals with the approved revision.'))`,
      "submitted proposal compares with current approved revision",
    );
    assert.ok(
      await evaluate(
        `[...document.querySelectorAll('[aria-label="Spec reader"] [aria-label="Spec revision history"] [role="tab"]')].some(node => node.getAttribute('aria-label') === 'Show Submitted revision') && [...document.querySelectorAll('[aria-label="Spec reader"] [aria-label="Spec revision history"] [role="tab"]')].some(node => node.getAttribute('aria-label') === 'Show r1 revision')`,
      ),
      "revision history exposes submitted and approved revisions",
    );
    await click("Show r1 revision");
    await wait(
      `document.querySelector('[aria-label="Spec reader"] [role="tab"][aria-label="Show r1 revision"]')?.getAttribute('aria-selected') === 'true' && !document.querySelector('[aria-label="Spec reader"] [aria-label="Operator decision"]')`,
      "historical approved revision has no decision controls",
    );
    const historicalContent = await evaluate(
      `(()=>{const tab=document.querySelector('[aria-label="Spec reader"] [role="tab"][aria-label="Show r1 revision"]');const panel=tab?.getAttribute('aria-controls');return panel?document.getElementById(panel)?.innerText??'':''})()`,
    );
    assert.ok(
      historicalContent.includes(specMarker),
      "historical revision shows its original content",
    );
    assert.equal(
      historicalContent.includes(
        "AC-2: A reviewer can compare proposals with the approved revision.",
      ),
      false,
      "historical revision shows its own content",
    );
    await click("Show Submitted revision");
    await wait(
      `!!document.querySelector('[aria-label="Spec reader"] [aria-label="Operator decision"]')`,
      "decision controls follow the submitted revision",
    );
    await click("Approve");
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Current r2') && [...document.querySelectorAll('[aria-label="Spec reader"] button')].some(node => node.textContent.trim() === 'Retire')`,
      "approval refreshes the current revision and enables retirement",
    );
    await click("Retire");
    await wait(
      `!!(document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Retired') && document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Last approved r2') && [...document.querySelectorAll('[aria-label="Spec reader"] button')].some(node => node.textContent.trim() === 'Reinstate'))`,
      "retirement refreshes status and exposes reinstatement",
    );
    await wait(
      `(()=>{const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');const folder=outline?.querySelector('summary[aria-label="Library folder retired/"]');const row=[...outline?.querySelectorAll('button')??[]].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)});return folder?.checkVisibility()&&row?.checkVisibility()})()`,
      "retired Spec appears in the Library tree",
    );
    const retiredTree = await evaluate(`(()=>{
      const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');
      if(!outline)return null;
      const specs=outline.querySelector('summary[aria-label="Library folder specs/"]')?.closest('details');
      const retired=outline.querySelector('summary[aria-label="Library folder retired/"]')?.closest('details');
      const row=[...outline.querySelectorAll('button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)});
      return {noSyntheticRoot:!outline.querySelector('summary[aria-label="Library folder library/"]'),nested:!!specs&&!!retired&&specs.contains(retired),leafNested:!!retired&&!!row&&retired.contains(row),leafVisible:!!row&&row.checkVisibility(),leafText:row?.innerText??''};
    })()`);
    assert.ok(
      retiredTree?.noSyntheticRoot &&
        retiredTree.nested &&
        retiredTree.leafNested &&
        retiredTree.leafVisible &&
        retiredTree.leafText.includes(specTitle) &&
        retiredTree.leafText.includes(`${slug}.md`),
      `Retired Spec is filed under specs/retired/ with its filename and title: ${JSON.stringify(retiredTree)}`,
    );
    await click("Reinstate");
    await wait(
      `document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Current r2') && !document.querySelector('[aria-label="Spec reader"]')?.textContent.includes('Retired') && [...document.querySelectorAll('[aria-label="Spec reader"] button')].some(node => node.textContent.trim() === 'Retire')`,
      "reinstatement refreshes the active approved state",
    );
    pass(
      "Revision history compares proposals, scopes decisions, and refreshes lifecycle actions",
    );
    await backToDocuments("close Spec reader before upload");

    const uploadName = "web-smoke-notes.txt";
    const uploadMarker = "web-smoke-extracted-upload-text-294";
    const source = join(temporary, uploadName);
    await writeFile(source, "Disposable browser upload fixture.");
    const uploadResponse = await evaluate(
      `(async()=>{const r=await fetch('/api/projects/${projectId}/library/uploads',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({path:${JSON.stringify(source)},text:${JSON.stringify(`Upload verification marker: ${uploadMarker}`)}})});const body=await r.json();return {status:r.status,body}})()`,
    );
    assert.equal(
      uploadResponse.status,
      200,
      JSON.stringify(uploadResponse.body),
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[aria-label="Filter Library"]') && document.body.textContent.includes('${uploadName}')`,
      "uploaded Project document appears in Documents",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('input[aria-label="Search the Library"]')].filter(node => node.checkVisibility()).length`,
      ),
      1,
      "one shared search is visible across document types",
    );
    await clickLibraryFilter("All");
    await wait(
      `(()=>{const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');const list=outline?.querySelector('.project-library-tree-list');const labels=[...outline?.querySelectorAll('summary')??[]].map(node=>node.getAttribute('aria-label'));const specs=outline?.querySelector('summary[aria-label="Library folder specs/"]')?.closest('details');const uploads=outline?.querySelector('summary[aria-label="Library folder uploads/"]')?.closest('details');return !labels.includes('Library folder library/')&&specs?.closest('li')?.parentElement===list&&uploads?.closest('li')?.parentElement===list})()`,
      "All filter places populated Specs and uploads at the top level without a library/ wrapper",
    );
    const visibleLibraryFolders = await evaluate(`(()=>{
      const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');
      if(!outline)return [];
      return [...outline.querySelectorAll('summary')]
        .filter(node=>node.checkVisibility())
        .map(node=>node.getAttribute('aria-label'));
    })()`);
    assert.equal(
      visibleLibraryFolders.includes("Library folder library/"),
      false,
      `Library omits the synthetic library/ folder: ${JSON.stringify(visibleLibraryFolders)}`,
    );
    for (const folder of ["specs/", "uploads/"]) {
      assert.ok(
        visibleLibraryFolders.includes(`Library folder ${folder}`),
        `Library presents ${folder} as a visible folder disclosure: ${JSON.stringify(visibleLibraryFolders)}`,
      );
    }
    const treeLeaves = await evaluate(`(()=>{
      const outline=document.querySelector('.project-library-outline[aria-label="Library documents"]');
      if(!outline)return null;
      const spec=[...outline.querySelectorAll('button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)});
      const upload=[...outline.querySelectorAll('button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open upload ${uploadName}`)});
      const specs=outline.querySelector('summary[aria-label="Library folder specs/"]')?.closest('details');
      const uploads=outline.querySelector('summary[aria-label="Library folder uploads/"]')?.closest('details');
      const list=outline.querySelector('.project-library-tree-list');
      return {
        specVisible:!!spec&&spec.checkVisibility(),
        specText:spec?.innerText??'',
        uploadVisible:!!upload&&upload.checkVisibility(),
        uploadText:upload?.innerText??'',
        noSyntheticRoot:!outline.querySelector('summary[aria-label="Library folder library/"]'),
        specsTopLevel:!!list&&!!specs&&specs.closest('li')?.parentElement===list,
        uploadsTopLevel:!!list&&!!uploads&&uploads.closest('li')?.parentElement===list,
        noRetiredBranch:!outline.querySelector('summary[aria-label="Library folder retired/"]'),
        specsOpen:specs?.open??false,
      };
    })()`);
    assert.ok(
      treeLeaves?.noSyntheticRoot &&
        treeLeaves.specsTopLevel &&
        treeLeaves.uploadsTopLevel &&
        treeLeaves.noRetiredBranch,
      `Specs and uploads are top-level without an empty retired/ branch: ${JSON.stringify(treeLeaves)}`,
    );
    assert.ok(
      treeLeaves.specVisible &&
        treeLeaves.specText.includes(specTitle) &&
        treeLeaves.specText.includes(`${slug}.md`),
      `Spec leaf shows its filename and title: ${JSON.stringify(treeLeaves)}`,
    );
    assert.ok(
      treeLeaves.uploadVisible && treeLeaves.uploadText.includes(uploadName),
      `Upload leaf shows its filename: ${JSON.stringify(treeLeaves)}`,
    );
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('All'));const rows=[...document.querySelectorAll('.project-library-outline button')].filter(node=>node.checkVisibility());return selected?.getAttribute('aria-selected')==='true'&&rows.some(node=>node.textContent.includes('${specTitle}'))&&rows.some(node=>node.textContent.includes('${uploadName}'))})()`,
      "All filter shows the Spec and uploaded document leaves",
    );
    await clickLibraryFolder("Library folder specs/");
    await wait(
      `!document.querySelector('.project-library-outline summary[aria-label="Library folder specs/"]')?.closest('details')?.open`,
      "collapse populated Specs folder",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('.project-library-outline button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)})?.checkVisibility()??false`,
      ),
      false,
      "Collapsing Specs hides its document leaves",
    );
    await input('input[aria-label="Search the Library"]', specTitle);
    await wait(
      `(()=>{const folder=document.querySelector('.project-library-outline summary[aria-label="Library folder specs/"]')?.closest('details');const row=[...document.querySelectorAll('.project-library-outline button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)});return folder?.open&&row?.checkVisibility()})()`,
      "search reveals a matching leaf inside the collapsed Specs folder",
    );
    assert.equal(
      await evaluate(
        `[...document.querySelectorAll('.project-library-outline button')].some(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open upload ${uploadName}`)}&&node.checkVisibility())`,
      ),
      false,
      "Searching a Spec hides the nonmatching upload leaf",
    );
    await input('input[aria-label="Search the Library"]', "");
    await wait(
      `!document.querySelector('.project-library-outline summary[aria-label="Library folder specs/"]')?.closest('details')?.open`,
      "clear search restores the Specs folder's collapsed state",
    );
    await clickLibraryFolder("Library folder specs/");
    await wait(
      `(()=>{const spec=[...document.querySelectorAll('.project-library-outline button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open Spec ${specTitle}`)});const upload=[...document.querySelectorAll('.project-library-outline button')].find(node=>node.getAttribute('aria-label')===${JSON.stringify(`Open upload ${uploadName}`)});return spec?.checkVisibility()&&upload?.checkVisibility()})()`,
      "reopen Specs folder and show its leaves",
    );
    await input('input[aria-label="Search the Library"]', specTitle);
    await wait(
      `(()=>{const rows=[...document.querySelectorAll('button')].filter(node=>node.checkVisibility());return rows.some(node=>node.textContent.includes('${specTitle}'))&&!rows.some(node=>node.textContent.includes('${uploadName}'))})()`,
      "shared search finds the Spec across document groups",
    );
    await input('input[aria-label="Search the Library"]', uploadName);
    await wait(
      `(()=>{const rows=[...document.querySelectorAll('button')].filter(node=>node.checkVisibility());return !rows.some(node=>node.textContent.includes('${specTitle}'))&&rows.some(node=>node.textContent.includes('${uploadName}'))})()`,
      "the same search finds the uploaded document",
    );
    await input('input[aria-label="Search the Library"]', "");
    await clickLibraryFilter("Specs");
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('Specs'));const rows=[...document.querySelectorAll('button')].filter(node=>node.checkVisibility());return selected?.getAttribute('aria-selected')==='true'&&rows.some(node=>node.textContent.includes('${specTitle}'))&&!rows.some(node=>node.textContent.includes('${uploadName}'))})()`,
      "Specs filter excludes uploaded documents",
    );
    await input('input[aria-label="Search the Library"]', uploadName);
    await wait(
      `(()=>{const rows=[...document.querySelectorAll('button')].filter(node=>node.checkVisibility());return !rows.some(node=>node.textContent.includes('${specTitle}'))&&!rows.some(node=>node.textContent.includes('${uploadName}'))})()`,
      "shared search filters the Specs list",
    );
    await clickLibraryFilter("Uploads");
    await wait(
      `(()=>{const filters=document.querySelector('[aria-label="Filter Library"]');const selected=[...filters.querySelectorAll('[role="tab"]')].find(node=>node.textContent.trim().startsWith('Uploads'));return selected?.getAttribute('aria-selected')==='true'&&[...document.querySelectorAll('button')].some(node=>node.checkVisibility()&&node.textContent.includes('${uploadName}'))})()`,
      "Uploads filter keeps the shared search and finds the matching upload",
    );
    await input(
      'input[aria-label="Search the Library"]',
      "missing-upload-name",
    );
    await wait(
      `[...document.querySelectorAll('[role="status"]')].some(node=>node.checkVisibility()&&node.textContent.includes('No results for')&&node.textContent.includes('missing-upload-name'))`,
      "upload search empty state",
    );
    await input('input[aria-label="Search the Library"]', uploadName);
    await wait(
      `[...document.querySelectorAll('button')].some(node=>node.checkVisibility()&&node.textContent.includes('${uploadName}'))`,
      "shared search finds the uploaded document",
    );
    await evaluate(
      `(()=>{const button=[...document.querySelectorAll('button')].find(node=>node.checkVisibility()&&node.textContent.includes('${uploadName}'));if(!button)throw new Error('Upload row not found');button.click()})()`,
    );
    await waitForInlineReader(".project-upload-reader", "upload text reader");
    await wait(
      `!!(document.querySelector('.project-upload-reader')?.textContent.includes('Read-only extracted text') && document.querySelector('.project-upload-reader')?.textContent.includes('${uploadMarker}'))`,
      "real extracted upload text opens read-only",
    );
    await screenshot("project-documents-upload-text");
    pass(
      "Shared Library search and filters find persisted Spec and upload content",
    );

    await send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 1,
      mobile: true,
    });
    assert.ok(
      await evaluate(
        "document.documentElement.scrollWidth <= window.innerWidth",
      ),
      "Documents fit the mobile viewport without horizontal overflow",
    );
    const mobileUploadReader = await evaluate(`(()=>{
      const reader=document.querySelector('.project-upload-reader');
      if(!reader)return null;
      const rect=reader.getBoundingClientRect();
      return {left:rect.left,right:rect.right,width:reader.clientWidth,scrollWidth:reader.scrollWidth,viewportWidth:innerWidth,documentWidth:document.documentElement.scrollWidth};
    })()`);
    assert.ok(
      mobileUploadReader &&
        mobileUploadReader.left >= 0 &&
        mobileUploadReader.right <= mobileUploadReader.viewportWidth &&
        mobileUploadReader.scrollWidth <= mobileUploadReader.width + 1 &&
        mobileUploadReader.documentWidth <= mobileUploadReader.viewportWidth,
      `Inline upload reader fits the mobile viewport: ${JSON.stringify(mobileUploadReader)}`,
    );
    await screenshot("project-documents-mobile");
    await backToDocuments("return from upload reader to documents");
    pass("Inline upload reader fits mobile and returns to Documents");

    await writeFile(
      join(output, "project-documents.json"),
      JSON.stringify(
        {
          projectId,
          slug,
          draftRevisionId: draftData.revisions[0].id,
          submittedRevisionId: submittedRevision.id,
          uploadName,
          checks: results,
        },
        null,
        2,
      ),
    );
  } else if (process.argv.includes("--scroll")) {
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
    assert.ok(
      await evaluate(
        `(()=>{const viewport=document.querySelector('#cscroll'),bar=viewport.closest('[data-slot="scroll-area"]').querySelector('[data-slot="scroll-area-scrollbar"]'),panel=document.querySelector('.chat-main');return Math.abs(bar.getBoundingClientRect().right-panel.getBoundingClientRect().right)<2})()`,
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
    await verifyContext();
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
    await click("Toggle sidebar");
    await wait(
      `(()=>{const sidebar=document.querySelector('[data-slot="sidebar"][data-side="left"]');const rect=sidebar?.querySelector('[data-slot="sidebar-container"]')?.getBoundingClientRect();return sidebar?.getAttribute('data-state')==='collapsed'&&!!rect&&rect.right<=0})()`,
      "desktop sidebar collapsed",
    );
    assert.equal(
      await evaluate(
        `getComputedStyle(document.querySelector('[data-slot="sidebar-inset"]')).borderLeftWidth`,
      ),
      "0px",
      "Collapsed panel has no divider beside the outer frame",
    );
    await click("Toggle sidebar");
    await wait(
      `(()=>{const sidebar=document.querySelector('[data-slot="sidebar"][data-side="left"]');const rect=sidebar?.querySelector('[data-slot="sidebar-container"]')?.getBoundingClientRect();return sidebar?.getAttribute('data-state')==='expanded'&&!!rect&&rect.left>=0&&rect.right<=innerWidth})()`,
      "desktop sidebar restored",
    );
    assert.deepEqual(
      await evaluate(
        `(()=>{const s=getComputedStyle(document.querySelector('[data-slot="sidebar-inset"]'));return [s.borderTopWidth,s.borderRightWidth,s.borderBottomWidth,s.borderLeftWidth]})()`,
      ),
      ["0px", "0px", "0px", "1px"],
      "Expanded panel keeps only the left divider",
    );
    await click("Search workspace");
    await input('input[aria-label="Search pages and projects"]', "Providers");
    await evaluate(
      `(()=>{const option=[...document.querySelectorAll('[data-slot="command-item"]')].find(node=>node.textContent.includes('Providers')&&node.textContent.includes('Settings'));if(!option)throw new Error('Providers search option not found');option.click()})()`,
    );
    await wait(
      `location.hash.includes('section=providers') && !document.querySelector('[role="dialog"]')`,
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
    assert.equal(
      await evaluate(
        `!!document.querySelector('[aria-label="Background work"]')`,
      ),
      false,
      "Chat has no duplicate background-work header button",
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
      `(()=>{const r=document.querySelector('.chat-toolbar-actions').getBoundingClientRect(),c=document.querySelector('.chat-composer [data-slot="input-group"]').getBoundingClientRect(),t=document.querySelector('.chat-toolbar').parentElement.getBoundingClientRect();return {right:r.right,top:r.top,width:c.width,left:c.left,transcriptLeft:t.left,transcriptWidth:t.width}})()`,
    );
    await click("Show runtime status");
    await wait(
      `!!document.querySelector('aside[aria-label="Runtime status"]')`,
      "desktop runtime stacks open",
    );
    const openedLayout = await evaluate(
      `(()=>{const r=document.querySelector('.chat-toolbar-actions').getBoundingClientRect(),c=document.querySelector('.chat-composer [data-slot="input-group"]').getBoundingClientRect(),t=document.querySelector('.chat-toolbar').parentElement.getBoundingClientRect();return {right:r.right,top:r.top,width:c.width,left:c.left,transcriptLeft:t.left,transcriptWidth:t.width}})()`,
    );
    assert.ok(
      Math.abs(openedLayout.right - closedLayout.right) < 1 &&
        Math.abs(openedLayout.top - closedLayout.top) < 1,
      "Header actions stay anchored when stacks open",
    );
    assert.ok(
      closedLayout.transcriptWidth >= openedLayout.transcriptWidth + 280 &&
        Math.abs(closedLayout.transcriptLeft - openedLayout.transcriptLeft) < 1,
      "Closing runtime status returns its column width to the conversation",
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
      "Sidebar, page search and live autonomy controls work across navigation and reload",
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
    await send("Page.reload");
    await wait(
      "!!document.querySelector('button[aria-label=\"Edit Soul\"]') && !document.querySelector('button[aria-label=\"Edit Soul\"]').disabled",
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
      `[...document.querySelectorAll('.chat-empty button')].filter(node=>node.textContent.trim()!=='More ideas').map(node=>node.textContent.trim())`,
    );
    await click("More ideas");
    const shuffledPrompts = await evaluate(
      `[...document.querySelectorAll('.chat-empty button')].filter(node=>node.textContent.trim()!=='More ideas').map(node=>node.textContent.trim())`,
    );
    assert.equal(shuffledPrompts.length, 3, "More ideas keeps three prompts");
    assert.ok(
      shuffledPrompts.every((prompt) => !starterPrompts.includes(prompt)),
      "More ideas replaces the current prompt suggestions",
    );

    const invalidModelChoice = await evaluate(
      `(async()=>{const config=await (await fetch('/api/config')).json();const profiles=await (await fetch('/api/profiles')).json();const profileId=config.chat_model_choice?.profile_id??profiles[0]?.id;if(!profileId)throw new Error('No provider profile available for invalid-model fixture');const r=await fetch('/api/config',{method:'PATCH',headers:{'Content-Type':'application/json'},body:JSON.stringify({chat_model_choice:{profile_id:profileId,model:'smoke-custom-model'}})});return {status:r.status,body:await r.json()}})()`,
    );
    assert.equal(
      invalidModelChoice.status,
      200,
      JSON.stringify(invalidModelChoice.body),
    );
    assert.equal(
      invalidModelChoice.body.chat_model_choice.model,
      "smoke-custom-model",
    );
    await send("Page.reload");
    await wait(
      "!!document.querySelector('[aria-label=\"Model: smoke-custom-model\"]')",
      "server restores an invalid model preference",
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
      `!document.querySelector('button[aria-label="Stop run"]') && !!document.querySelector('button[aria-label="Copy to composer"]')`,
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
      `!document.querySelector('button[aria-label="Stop run"]') && !!document.querySelector('button[aria-label="Copy to composer"]')`,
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
      `[...document.querySelectorAll('button')].some(node => node.getAttribute('aria-label') === 'Stop run' && !node.disabled)`,
      "run stop button",
    );
    await click("Stop run");
    await wait(
      `document.querySelector('.chat-toolbar [role="status"]')?.textContent.trim() === 'Ready'`,
      "run cancellation",
    );
    const aborted = await evaluate(
      `(async () => (await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0].state)()`,
    );
    assert.equal(aborted, "aborted");
    pass("Stop run aborts the persisted runtime run");
    await screenshot("chat-transcript");

    await route("/chat", 'textarea[aria-label="Message RushDino"]');
    await click("New project");
    await input('[role="dialog"] input[name="name"]', "Web smoke project");
    await input(
      '[role="dialog"] textarea[name="description"]',
      "Created from React",
    );
    await click("Create project");
    await wait(
      `document.querySelector('h1')?.textContent === 'Web smoke project' && !!document.querySelector('[aria-label="Execution counts"]') && [...document.querySelectorAll('h2')].some(node => node.textContent.trim() === 'Folders' && node.checkVisibility())`,
      "new project Overview",
    );
    await click("Project settings");
    await input('[role="dialog"] input[name="name"]', "Web smoke updated");
    await click("Save changes");
    await wait(
      `!document.querySelector('[role="dialog"]') && document.querySelector('h1')?.textContent === 'Web smoke updated'`,
      "project edited",
    );
    await send("Page.reload");
    await wait(
      `document.querySelector('h1')?.textContent === 'Web smoke updated' && document.body.textContent.includes('Created from React')`,
      "project persisted",
    );
    await screenshot("project-detail");
    pass("Project create/edit persists through browser reload");
    await click("Project settings");
    await wait(
      `!![...document.querySelectorAll('[role="dialog"] button')].find(node => node.textContent.trim() === 'Delete project…' && node.checkVisibility())`,
      "delete action in Project settings",
    );
    await click("Delete project…");
    await click("Delete project");
    await wait(
      `location.hash.endsWith('/chat') && !!document.querySelector('textarea[aria-label="Message RushDino"]') && !document.querySelector('[role="dialog"]')`,
      "project deleted",
    );
    assert.equal(
      await evaluate(`document.body.textContent.includes('Web smoke updated')`),
      false,
    );
    pass(
      "Project delete confirmation removes the project from content and sidebar",
    );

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
    await select.chooseOption("#agent-model-tier", "Deep");
    await click("Create agent");
    await wait(
      `document.body.textContent.includes('Browser verification agent') && [...document.querySelectorAll('button')].some(node => node.textContent.includes('SOUL.md'))`,
      "agent runtime",
    );
    const createdAgent = await evaluate(
      `(async()=>{const response=await fetch('/api/agents');if(!response.ok)throw new Error(await response.text());return (await response.json()).items.find(agent=>agent.id==='web-smoke-agent')})()`,
    );
    assert.equal(
      createdAgent?.modelTier,
      "deep",
      "Selected Agent model tier is submitted and persisted",
    );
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
    await wait(
      `!!document.querySelector('#settings-model-selection')`,
      "model selection control",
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
    const modelSelectionOptions = await select.optionDetails(
      "#settings-model-selection",
    );
    assert.deepEqual(
      modelSelectionOptions,
      [
        { label: "Manual", disabled: false },
        { label: "Auto (Jev)", disabled: true },
      ],
      "Auto stays disabled when no TypeSafe key is configured",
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
      "/settings?section=agents",
      '[aria-label="Coding agent detection"]',
    );
    await wait(
      `!!(document.querySelector('a[aria-current="page"][href="#/settings?section=agents"]') && document.querySelector('[aria-label="Refresh coding agents"][aria-busy="false"]'))`,
      "coding agent detection settles",
    );
    const codingAgents = await evaluate(
      `(async()=>({agents:await(await fetch('/api/coding-agents')).json(),text:document.querySelector('[aria-label="Coding agent detection"]').innerText}))()`,
    );
    assert.ok(codingAgents.agents.length > 0);
    for (const agent of codingAgents.agents) {
      assert.ok(codingAgents.text.includes(agent.name));
      assert.ok(
        codingAgents.text.includes(
          {
            connected: "Connected",
            signed_out: "Signed out",
            not_installed: "Not installed",
          }[agent.status],
        ),
      );
      if (agent.path) assert.ok(codingAgents.text.includes(agent.path));
      if (agent.version) assert.ok(codingAgents.text.includes(agent.version));
    }
    await evaluate(`performance.clearResourceTimings()`);
    await click("Refresh coding agents");
    await wait(
      `!!document.querySelector('[aria-label="Refresh coding agents"][aria-busy="false"]') && performance.getEntriesByType('resource').some(entry=>new URL(entry.name).pathname==='/api/coding-agents')`,
      "coding agent refresh refetches and settles",
    );
    await send("Page.reload");
    await wait(
      `!!(document.querySelector('a[aria-current="page"][href="#/settings?section=agents"]') && document.querySelector('[aria-label="Refresh coding agents"][aria-busy="false"]'))`,
      "coding agents section survives reload",
    );
    await screenshot("settings-coding-agents");
    pass(
      "Coding Agents displays detected CLI status, version and path, refreshes and survives reload",
    );
    await route(
      "/settings?section=providers",
      '[role="region"][aria-label="Provider settings"]',
    );
    await wait(
      `location.hash.includes('section=providers') && [...document.querySelectorAll('h1')].some(node => node.textContent.trim() === 'Providers') && !!document.querySelector('a[aria-current="page"][href="#/settings?section=providers"]')`,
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
    await evaluate(`document.querySelector('a[href="#/settings"]').click()`);
    await wait(
      `!!document.querySelector('input[name="failureLimit"]')`,
      "general appearance section",
    );
    await evaluate(
      `document.querySelector('a[href="#/settings?section=providers"]').click()`,
    );
    await wait(
      `!![...document.querySelectorAll('.settings-provider')].find(node=>node.querySelector('strong')?.textContent==='Web smoke API' && node.querySelector('.settings-provider-status[role="status"]')?.textContent.trim()==='Connected')`,
      "connection badge survives section navigation",
    );
    await evaluate(`document.querySelector('a[href="#/settings"]').click()`);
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
      `document.querySelector('a[href="#/settings?section=providers"]').click()`,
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
      `document.querySelector('a[href="#/settings?section=providers"]')?.click()`,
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
      `document.querySelector('[aria-label="New free models · Web smoke OpenRouter"]')?.textContent.includes('Smoke Free')`,
      "live OpenRouter discovery metadata",
    );
    assert.ok(
      await evaluate(
        `(()=>{const text=document.querySelector('[aria-label="New free models · Web smoke OpenRouter"]').textContent;return text.includes('Stealth')&&!text.includes('Smoke Paid')})()`,
      ),
      "Only recent free models are promoted, with runtime metadata labels",
    );
    await evaluate(
      `document.querySelector('[aria-label="New free models · Web smoke OpenRouter"] button').click()`,
    );
    await wait(
      `document.querySelector('[aria-label="New free models · Web smoke OpenRouter"] button')?.textContent === 'Selected'`,
      "free model selected for chat",
    );
    await send("Page.reload");
    await wait(
      `!!document.querySelector('[aria-label="Free models for Web smoke OpenRouter"]') && !document.querySelector('[role="dialog"]')`,
      "OpenRouter catalog dialog is closed after reload",
    );
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[aria-label="New free models · Web smoke OpenRouter"] button')?.textContent === 'Selected'`,
      "OpenRouter chat selection survives reload",
    );
    await click("Close dialog");
    const routerAction = (label) => menuAction("Web smoke OpenRouter", label);
    await routerAction("View models");
    await click("Use default");
    await wait(
      `![...document.querySelectorAll('[role="dialog"] button')].some(button=>button.textContent.trim()==='Use default')`,
      "profile default choice saved",
    );
    await click("Close dialog");
    await routerAction("Edit…");
    await input(
      '[role="dialog"] input[name="default_model"]',
      "vendor/smoke-paid",
    );
    await click("Save provider");
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('Chat: vendor/smoke-paid')`,
      "Use default follows later profile default changes",
    );
    await click("Close dialog");
    await routerAction("Sync catalog");
    await click("Free models for Web smoke OpenRouter");
    await wait(
      `document.querySelector('[role="dialog"]')?.textContent.includes('2 models')`,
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
      "OpenRouter discovery, profile creation, free-model selection, catalog sync and sign-in preparation use real runtime endpoints",
    );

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
    await evaluate(`document.querySelector('a[href="#/agents"]').click()`);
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
        viewport: process.argv.includes("--runtime-layout")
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
    if (browser.exitCode !== null || browser.signalCode !== null) resolveExit();
    else browser.once("exit", resolveExit);
  });
  await rm(temporary, { recursive: true, force: true });
}
