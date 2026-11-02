import assert from "node:assert/strict";
import { createSelectHelpers } from "./select-helpers.mjs";

// Exercises the public dashboard against recorded runtime usage, not UI fixtures.
export async function smokeMetrics({
  base,
  send,
  evaluate,
  wait,
  click,
  screenshot,
  pass,
}) {
  const select = createSelectHelpers({ send, evaluate, wait });
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat fixture is ready",
  );
  const run = await evaluate(
    `(async()=>{const r=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({conversationId:'desktop',message:'web-smoke-chat'})});if(!r.ok)throw new Error(await r.text());return r.json()})()`,
  );
  await wait(
    `(async()=>['completed','failed','aborted'].includes((await(await fetch('/api/runs/${run.id}')).json()).snapshot.state))()`,
    "recorded metrics run settles",
  );
  await send("Page.navigate", { url: `${base}/settings?section=metrics` });
  await wait(
    `!!document.querySelector('[aria-label="Metrics content"] h3')`,
    "Metrics overview loaded",
  );
  assert.ok(
    await evaluate(
      `!!document.querySelector('a[aria-current="page"][href="/settings?section=metrics"]')`,
    ),
  );
  const counts = await evaluate(
    `(async()=>{const p=new URLSearchParams({range:'7d',tzOffsetMinutes:String(-new Date().getTimezoneOffset())});const d=await(await fetch('/api/metrics?'+p)).json();return {calls:d.totals.llmCalls,rendered:[...document.querySelectorAll('.metrics-kpis section')].map(e=>e.innerText)}})()`,
  );
  assert.ok(counts.calls > 0, "dashboard has recorded LLM usage");
  assert.ok(
    counts.rendered.some(
      (text) =>
        text.includes("LLM calls") &&
        text.includes(counts.calls.toLocaleString()),
    ),
    "LLM calls match runtime totals",
  );
  const overviewChart = await evaluate(
    `(()=>{const e=document.querySelector('[aria-label="Token usage by time"]');return e?{height:e.getBoundingClientRect().height}:null})()`,
  );
  assert.ok(
    overviewChart && Math.abs(overviewChart.height - 240) < 1,
    "Overview chart matches the mock's 240px height",
  );
  await click("Last 24h");
  await wait(
    `(location.pathname + location.search).includes('range=24h') && document.querySelector('[aria-label="Last 24h"]').getAttribute('aria-pressed')==='true'`,
    "range changes and stays selected",
  );
  await click("Breakdown");
  await wait(
    `document.querySelector('[role="tab"][aria-selected="true"]')?.textContent.trim()==='Breakdown' && document.querySelector('[aria-label="Metrics content"]').textContent.includes('Prompt breakdown')`,
    "breakdown view",
  );
  await click("Model");
  await wait(
    `document.querySelector('[aria-label="Group breakdown by"] button[aria-pressed="true"]')?.textContent==='Model'`,
    "group prompt breakdown by model",
  );
  await wait(
    `!!document.querySelector('[aria-label="Prompt token breakdown by model"] svg[role="application"]')`,
    "model breakdown chart",
  );
  const breakdownChart = await evaluate(
    `(()=>{const e=document.querySelector('[aria-label="Prompt token breakdown by model"]');return {height:e.getBoundingClientRect().height,bordered:[...document.querySelectorAll('[role="tabpanel"] section')].filter(e=>e.getBoundingClientRect().height>0).some(e=>parseFloat(getComputedStyle(e).borderTopWidth)>0)}})()`,
  );
  assert.ok(
    Math.abs(breakdownChart.height - 330) < 1,
    "Breakdown chart matches the mock's 330px height",
  );
  assert.equal(breakdownChart.bordered, false, "Breakdown uses flat sections");
  const breakdownTarget = await evaluate(
    `(()=>{const e=document.querySelector('[aria-label="Prompt token breakdown by model"] svg[role="application"]');const r=e.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    x: breakdownTarget.x,
    y: breakdownTarget.y,
  });
  await wait(
    `document.querySelector('[aria-label="Prompt token breakdown by model"] [data-slot="chart-tooltip"]')?.checkVisibility()`,
    "pointer hover opens the prompt breakdown tooltip",
  );
  const breakdownTooltip = await evaluate(
    `document.querySelector('[aria-label="Prompt token breakdown by model"] [data-slot="chart-tooltip"]').innerText`,
  );
  for (const category of [
    "L1 static",
    "L2 slow",
    "L3 fast",
    "Tool definitions",
    "History",
    "Ephemeral context",
    "Tool results",
    "Unattributed",
  ]) {
    assert.ok(
      breakdownTooltip.includes(category),
      `Breakdown tooltip includes ${category}`,
    );
  }
  const breakdownFixture = await evaluate(`(async()=>{
    const params=new URLSearchParams({range:'24h',tzOffsetMinutes:String(-new Date().getTimezoneOffset())});
    const overview=await(await fetch('/api/metrics?'+params)).json();
    const groupsQuery=new URLSearchParams({from:overview.since,groupBy:'model'});
    const groups=await(await fetch('/api/metrics/compare?'+groupsQuery)).json();
    const first=groups.groups[0];
    return {calls:first.figures.calls,parts:first.figures.meanPromptBreakdown};
  })()`);
  const breakdownSvg =
    '[aria-label="Prompt token breakdown by model"] svg[role="application"]';
  await evaluate(
    `document.querySelector(${JSON.stringify(breakdownSvg)})?.focus()`,
  );
  await wait(
    `document.querySelector('[aria-label="Prompt token breakdown by model"] [data-slot="chart-tooltip"]')?.checkVisibility()`,
    "keyboard navigation opens the first breakdown bucket tooltip",
  );
  const breakdownRows = await evaluate(
    `(()=>{const tooltip=document.querySelector('[aria-label="Prompt token breakdown by model"] [data-slot="chart-tooltip"]');return [...tooltip.querySelector(':scope > div:last-child').children].map(row=>row.innerText)})()`,
  );
  for (const [category, key] of [
    ["L1 static", "l1Static"],
    ["L2 slow", "l2Slow"],
    ["L3 fast", "l3Fast"],
    ["Tool definitions", "toolDefinitions"],
    ["History", "history"],
    ["Ephemeral context", "ephemeralContext"],
    ["Tool results", "toolResults"],
    ["Unattributed", "unattributed"],
  ]) {
    const expectedValue = new Intl.NumberFormat(undefined, {
      maximumFractionDigits: 1,
    }).format((breakdownFixture.parts[key] ?? 0) * breakdownFixture.calls);
    const row = breakdownRows.find((value) => value.includes(category));
    assert.ok(
      row?.includes(expectedValue),
      `Breakdown tooltip formats ${category} as ${expectedValue}`,
    );
  }
  await click("Compare");
  await wait(
    `document.querySelector('[role="tab"][aria-selected="true"]')?.textContent.trim()==='Compare' && document.querySelector('[aria-label="Metrics content"]').textContent.includes('Choose at least one filter')`,
    "empty cohort comparison needs a filter",
  );
  assert.equal(
    await evaluate(
      `document.querySelector('[aria-label="Cohort A Model"]').getBoundingClientRect().height`,
    ),
    28,
    "Cohort controls match the mock's 28px height",
  );
  await wait(
    `!document.querySelector('[aria-label="Cohort A Model"]').disabled`,
    "recorded model option is available",
  );
  const cohortChoices = await select.optionLabels(
    '[aria-label="Cohort A Model"]',
  );
  const selectedModel = cohortChoices.find((choice) => choice !== "Any");
  assert.ok(selectedModel, "Cohort A offers a recorded model");
  await select.chooseOptionByKeyboard(
    '[aria-label="Cohort A Model"]',
    selectedModel,
  );
  await wait(
    `!!document.querySelector('.metrics-table tbody')`,
    "comparison response renders",
  );
  const comparison = await evaluate(
    `(async()=>{const p=new URLSearchParams({range:'24h',tzOffsetMinutes:String(-new Date().getTimezoneOffset())});const overview=await(await fetch('/api/metrics?'+p)).json();const filters=new URLSearchParams({from:overview.since,'a.model':${JSON.stringify(selectedModel)}});const data=await(await fetch('/api/metrics/compare?'+filters)).json();const row=[...document.querySelectorAll('.metrics-table tr')].find(e=>e.querySelector('th')?.textContent==='LLM calls');return {expectedA:data.a.figures.calls,expectedB:data.b.figures.calls,cells:[...row.querySelectorAll('td')].map(e=>e.textContent)}})()`,
  );
  assert.equal(
    comparison.cells[0],
    comparison.expectedA.toLocaleString(),
    "cohort A calls match filtered API",
  );
  assert.equal(
    comparison.cells[1],
    comparison.expectedB.toLocaleString(),
    "cohort B calls match API",
  );
  await click("Bottlenecks");
  await wait(
    `document.querySelector('[role="tab"][aria-selected="true"]')?.textContent.trim()==='Bottlenecks' && document.querySelector('[aria-label="Metrics content"]').textContent.includes('Cache breaks')`,
    "bottleneck rankings loaded",
  );
  assert.equal(
    await evaluate(
      `(()=>{const h=[...document.querySelectorAll('h3')].find(e=>e.textContent==='Prompt parts');return getComputedStyle(h.closest('section')).borderTopWidth})()`,
    ),
    "0px",
    "Bottlenecks uses flat ranked sections",
  );
  await click("Epochs");
  await wait(
    `document.querySelector('[role="tab"][aria-selected="true"]')?.textContent.trim()==='Epochs' && document.querySelector('[aria-label="Metrics content"]').textContent.includes('Epoch history') && document.querySelector('[aria-label="Metrics content"]').textContent.includes('Desktop')`,
    "epoch history loaded",
  );
  const epochControls = await evaluate(
    `['Conversation','Epoch A','Epoch B'].map(label=>document.querySelector('[aria-label="'+label+'"]')).map(e=>({top:e.getBoundingClientRect().top,height:e.getBoundingClientRect().height}))`,
  );
  assert.ok(
    epochControls.every((e) => e.height === 28) &&
      Math.max(...epochControls.map((e) => e.top)) -
        Math.min(...epochControls.map((e) => e.top)) <
        1,
    "Epoch pickers are compact and inline on desktop",
  );
  const conversations = await select.optionLabels(
    '[aria-label="Conversation"]',
  );
  assert.ok(
    conversations.includes("Desktop"),
    "Epoch history includes Desktop",
  );
  await select.chooseOptionByKeyboard('[aria-label="Conversation"]', "Desktop");
  await evaluate(`performance.clearResourceTimings()`);
  await click("Refresh metrics");
  await wait(
    `document.querySelector('[aria-label="Refresh metrics"]').getAttribute('aria-busy')==='false' && performance.getEntriesByType('resource').some(entry=>/^\\/api\\/(metrics|epochs|conversations)/.test(new URL(entry.name).pathname))`,
    "active metrics refresh refetches and settles",
  );
  await evaluate(`window.__metricsReloadPending = true`);
  await send("Page.reload", {});
  await wait(
    `!window.__metricsReloadPending && document.querySelector('[aria-label="Metrics content"]') && document.querySelector('[role="tab"][aria-selected="true"]')?.textContent==='Epochs' && (location.pathname + location.search).includes('range=24h')`,
    "tab and range survive reload",
  );
  const geometry = await evaluate(
    `({width:innerWidth,scrollWidth:document.documentElement.scrollWidth,owners:document.querySelectorAll('[aria-label="Metrics content"]').length})`,
  );
  assert.ok(
    geometry.scrollWidth <= geometry.width + 1,
    "Metrics does not overflow the page",
  );
  assert.equal(geometry.owners, 1, "one Metrics vertical scroll owner");
  const bottom = await evaluate(`(()=>{
    const owner=document.querySelector('[aria-label="Metrics content"]');
    owner.scrollTop=owner.scrollHeight;
    const last=[...owner.querySelectorAll('*')].filter(node=>node.getClientRects().length).at(-1);
    return {
      atEnd:owner.scrollTop+owner.clientHeight>=owner.scrollHeight-1,
      lastBottom:last.getBoundingClientRect().bottom,
      ownerBottom:Math.min(owner.getBoundingClientRect().bottom,innerHeight),
    };
  })()`);
  assert.ok(bottom.atEnd, "Metrics content scrolls to its end");
  assert.ok(
    bottom.lastBottom <= bottom.ownerBottom + 1,
    "the last Metrics content is reachable inside the viewport",
  );
  await screenshot("settings-metrics");
  pass(
    "Metrics navigation, runtime totals, range/group changes, rankings, epochs, refresh and reload",
  );
}
