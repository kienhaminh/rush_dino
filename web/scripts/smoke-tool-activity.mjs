import assert from "node:assert/strict";
import { createSelectHelpers } from "./select-helpers.mjs";

export async function smokeToolActivity({
  base,
  send,
  evaluate,
  wait,
  click,
  screenshot,
  pass,
}) {
  const select = createSelectHelpers({ send, evaluate, wait });
  const selectView = async (name) => {
    const target = await evaluate(
      `(()=>{const tab=[...document.querySelectorAll('[role="tab"]')].find(t=>t.textContent.trim()===${JSON.stringify(name)});const r=tab.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2};})()`,
    );
    await send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      button: "left",
      clickCount: 1,
      ...target,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      button: "left",
      clickCount: 1,
      ...target,
    });
    await wait(
      `[...document.querySelectorAll('[role="tab"]')].some(t=>t.textContent.trim()===${JSON.stringify(name)}&&t.getAttribute('aria-selected')==='true')`,
      `${name} tab selected`,
    );
  };
  const pressSelectKey = async (
    key,
    code,
    windowsVirtualKeyCode,
    nativeVirtualKeyCode,
    text,
  ) => {
    const event = {
      key,
      code,
      windowsVirtualKeyCode,
      nativeVirtualKeyCode,
      ...(text ? { text, unmodifiedText: text } : {}),
    };
    await send("Input.dispatchKeyEvent", { type: "keyDown", ...event });
    await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
  };
  const focusChartAt = async (label, index = 0) => {
    const selector = `[aria-label=${JSON.stringify(label)}] svg[role="application"]`;
    await evaluate(
      `document.querySelector(${JSON.stringify(selector)})?.focus()`,
    );
    await wait(
      `document.activeElement===document.querySelector(${JSON.stringify(selector)})`,
      `${label} chart receives keyboard focus`,
    );
    for (let i = 0; i < index; i += 1) {
      await send("Input.dispatchKeyEvent", {
        type: "keyDown",
        key: "ArrowRight",
        code: "ArrowRight",
        windowsVirtualKeyCode: 39,
        nativeVirtualKeyCode: 124,
      });
      await send("Input.dispatchKeyEvent", {
        type: "keyUp",
        key: "ArrowRight",
        code: "ArrowRight",
        windowsVirtualKeyCode: 39,
        nativeVirtualKeyCode: 124,
      });
    }
  };
  const chartTooltipText = async (label) => {
    const selector = `[aria-label=${JSON.stringify(label)}] [data-slot="chart-tooltip"]`;
    await wait(
      `document.querySelector(${JSON.stringify(selector)})?.checkVisibility()`,
      `${label} chart tooltip is visible`,
    );
    return evaluate(
      `document.querySelector(${JSON.stringify(selector)}).innerText`,
    );
  };
  const optionList = (label) =>
    `(()=>{const trigger=document.querySelector('[aria-label="${label}"]');const listbox=document.getElementById(trigger?.getAttribute('aria-controls'));return [...(listbox?.querySelectorAll('[role="option"]')??[])]})()`;
  const optionLabels = (label) =>
    select.optionLabels(`[aria-label="${label}"]`);
  const chooseOption = (label, optionLabel) =>
    select.chooseOption(`[aria-label="${label}"]`, optionLabel);
  // Exercise a non-UTC zone, including fractional-hour offsets, independent of the host.
  await send("Page.bringToFront");
  await send("Emulation.setTimezoneOverride", { timezoneId: "Asia/Kolkata" });
  await send("Page.navigate", {
    url: base + "/#/settings?section=metrics&tab=tools",
  });
  await wait(
    `!!document.querySelector('[aria-label="Tool call outcomes over time"] svg[role="application"]')`,
    "tool activity chart loaded",
  );
  const facts = await evaluate(`(async()=>{
    const p=new URLSearchParams({range:'7d',tzOffsetMinutes:String(-new Date().getTimezoneOffset())});
    const response=await(await fetch('/api/metrics?'+p)).json();
    return {data:response.toolActivity,optimization:response.toolOptimization,shown:document.querySelector('[aria-label="Tool execution totals"]').textContent,cells:[...document.querySelectorAll('.tool-heatmap-cell')].filter(e=>e.dataset.count!=='unavailable').map(e=>({date:e.dataset.date,hour:Number(e.dataset.hour),count:Number(e.dataset.count)}))};
  })()`);
  assert.equal(
    facts.data.timeline.reduce(
      (s, b) => s + b.succeeded + b.failed + b.blocked + b.running,
      0,
    ),
    35,
    "all recorded calls included, beyond top20",
  );
  assert.ok(
    facts.shown.includes("35") &&
      facts.shown.includes("Failed") &&
      facts.shown.includes("Blocked"),
    "recorded execution KPIs displayed",
  );
  await wait(
    `!!document.querySelector('[aria-label="Tool execution efficiency"] svg[role="application"]') && !!document.querySelector('[aria-label="Tool quality over time"] svg[role="application"]')`,
    "tool optimization charts loaded",
  );
  const optimization = Object.fromEntries(
    facts.optimization.tools.map((tool) => [tool.name, tool]),
  );
  assert.deepEqual(
    Object.fromEntries(
      Object.entries(optimization).map(([name, tool]) => [
        name,
        {
          calls: tool.calls,
          succeeded: tool.succeeded,
          failed: tool.failed,
          blocked: tool.blocked,
          running: tool.running,
          timedCalls: tool.timedCalls,
          p95DurationMs: tool.p95DurationMs,
          totalDurationMs: tool.totalDurationMs,
        },
      ]),
    ),
    {
      command: {
        calls: 28,
        succeeded: 24,
        failed: 2,
        blocked: 1,
        running: 1,
        timedCalls: 26,
        p95DurationMs: 12_000,
        totalDurationMs: 300_000,
      },
      mcp_docs_search: {
        calls: 7,
        succeeded: 5,
        failed: 2,
        blocked: 0,
        running: 0,
        timedCalls: 0,
        p95DurationMs: null,
        totalDurationMs: null,
      },
    },
    "Optimization keeps zero and missing durations distinct while aggregating outcomes",
  );
  const qualityTotals = Object.values(optimization)
    .flatMap((tool) => tool.quality)
    .reduce(
      (total, bucket) => ({
        calls: total.calls + bucket.calls,
        judged: total.judged + bucket.judged,
        irrelevant: total.irrelevant + bucket.irrelevant,
        argumentMismatch: total.argumentMismatch + bucket.argumentMismatch,
        unhelpful: total.unhelpful + bucket.unhelpful,
      }),
      {
        calls: 0,
        judged: 0,
        irrelevant: 0,
        argumentMismatch: 0,
        unhelpful: 0,
      },
    );
  assert.deepEqual(
    qualityTotals,
    { calls: 35, judged: 18, irrelevant: 2, argumentMismatch: 1, unhelpful: 6 },
    "Quality buckets retain all calls, assessed coverage, and overlapping flags",
  );
  for (const hour of facts.data.hours) {
    const cell = facts.cells.find(
      (c) => c.date === hour.date && c.hour === hour.hour,
    );
    assert.equal(
      cell?.count,
      hour.succeeded + hour.failed + hour.blocked + hour.running,
      "heatmap hour matches persisted local-time counts",
    );
  }

  const groupChoices = await optionLabels("Filter tool optimization");
  const minimumChoices = await optionLabels("Minimum tool calls");
  const optimizationUi = await evaluate(
    `(()=>{const section=document.querySelector('.tool-optimization');const efficiency=section.querySelector('[aria-label="Tool efficiency"]');const quality=section.querySelector('[aria-label="Tool quality trend"]');const point=efficiency.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"]');return {section:section.getAttribute('aria-label'),efficiency:!!efficiency.querySelector('[aria-label="Tool execution efficiency"] svg[role="application"]'),quality:!!quality.querySelector('[aria-label="Tool quality over time"] svg[role="application"]'),coverage:quality.querySelector('.tool-quality-coverage').textContent.trim(),pointCount:efficiency.querySelectorAll('[aria-label="Tool execution efficiency"] circle[role="button"]').length,point:point?.getAttribute('aria-label'),oldTopTools:[...section.querySelectorAll('h2,h3,h4')].some(e=>e.textContent.trim()==='Top tools'),oldApiUsage:[...section.querySelectorAll('h2,h3,h4')].some(e=>e.textContent.trim()==='API usage')||!!section.querySelector('.metrics-api,.metrics-service'),oldMeters:section.querySelectorAll('[role="meter"],meter').length}})()`,
  );
  assert.equal(optimizationUi.section, "Tool optimization");
  assert.equal(
    optimizationUi.efficiency,
    true,
    "Efficiency scatter is accessible",
  );
  assert.equal(
    optimizationUi.quality,
    true,
    "Quality time chart is accessible",
  );
  assert.equal(optimizationUi.coverage, "18/35 assessed · 51.4%");
  assert.deepEqual(groupChoices, [
    "All tools",
    "Error-prone · ≥20% failed",
    "Slow · p95 ≥10s",
    "Rarely used · ≤10 calls",
  ]);
  assert.deepEqual(minimumChoices, [
    "Min. 1 call",
    "Min. 5 calls",
    "Min. 20 calls",
  ]);
  assert.equal(
    optimizationUi.pointCount,
    1,
    "Only measured tools become scatter points",
  );
  assert.ok(
    optimizationUi.point.includes("command") &&
      optimizationUi.point.includes("28 calls") &&
      optimizationUi.point.includes("2 failed") &&
      optimizationUi.point.includes("p95 12 s"),
    "Scatter point label names the tool, calls, failures, and p95",
  );
  assert.equal(optimizationUi.oldTopTools, false);
  assert.equal(optimizationUi.oldApiUsage, false);
  assert.equal(
    optimizationUi.oldMeters,
    0,
    "Quality is shown as a time chart, not meters",
  );

  await evaluate(
    `document.querySelector('.tool-optimization').scrollIntoView({block:'center'})`,
  );
  const scatterTarget = await evaluate(
    `(()=>{const e=document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"]');const r=e.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    x: scatterTarget.x,
    y: scatterTarget.y,
  });
  await wait(
    `document.querySelector('[aria-label="Tool execution efficiency"] [data-slot="chart-tooltip"]')?.checkVisibility()`,
    "hovering a measured scatter point opens its tooltip",
  );
  const scatterTooltip = await evaluate(
    `document.querySelector('[aria-label="Tool execution efficiency"] [data-slot="chart-tooltip"]').innerText`,
  );
  const normalizedScatterTooltip = scatterTooltip.replace(/\s+/g, " ");
  for (const detail of [
    "command",
    "Calls 28",
    "Failed 2 (7.7%)",
    "p95 12 s",
    "Total time 300 s",
    "Timed calls 26/28",
  ]) {
    assert.ok(
      normalizedScatterTooltip.includes(detail),
      `Scatter tooltip includes ${detail}`,
    );
  }

  assert.ok(
    await evaluate(
      `document.querySelector('[aria-label="Tool quality trend"] .metrics-estimate-label')?.textContent==='Estimate'`,
    ),
    "Quality time series retains its estimate label",
  );

  const infoTarget = await evaluate(
    `(()=>{const r=document.querySelector('[aria-label="About execution efficiency"]').getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    x: infoTarget.x,
    y: infoTarget.y,
  });
  await send("Input.dispatchMouseEvent", {
    type: "mousePressed",
    button: "left",
    clickCount: 1,
    x: infoTarget.x,
    y: infoTarget.y,
  });
  await send("Input.dispatchMouseEvent", {
    type: "mouseReleased",
    button: "left",
    clickCount: 1,
    x: infoTarget.x,
    y: infoTarget.y,
  });
  await wait(
    `document.activeElement?.getAttribute('aria-label')==='About execution efficiency'`,
    "efficiency help receives focus before keyboard navigation",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Tab",
    code: "Tab",
    windowsVirtualKeyCode: 9,
    nativeVirtualKeyCode: 48,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Tab",
    code: "Tab",
    windowsVirtualKeyCode: 9,
    nativeVirtualKeyCode: 48,
  });
  await wait(
    `document.activeElement?.matches('[aria-label="Tool execution efficiency"] svg[role="application"]')`,
    "Tab reaches the accessible Recharts surface",
  );
  assert.equal(
    await evaluate(
      `document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="command"]')?.tabIndex`,
    ),
    0,
    "scatter tool point is keyboard focusable",
  );
  await evaluate(
    `document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="command"]')?.focus()`,
  );
  await wait(
    `document.activeElement?.matches('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="command"]')`,
    "tool point accepts keyboard focus",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Enter",
    code: "Enter",
    windowsVirtualKeyCode: 13,
    nativeVirtualKeyCode: 36,
    text: "\r",
    unmodifiedText: "\r",
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Enter",
    code: "Enter",
    windowsVirtualKeyCode: 13,
    nativeVirtualKeyCode: 36,
  });
  await wait(
    `document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="command"]')?.getAttribute('aria-pressed')==='true' && document.querySelector('.tool-efficiency-selection')?.textContent.includes('command')`,
    "keyboard selects a tool and reveals its measured details",
  );
  await screenshot("tool-optimization-efficiency-desktop");
  await evaluate(
    `document.querySelector('[aria-label="Tool quality trend"]').scrollIntoView({block:'center'})`,
  );
  await screenshot("tool-optimization-quality-desktop");

  await select.chooseOptionByKeyboard(
    '[aria-label="Filter tool optimization"]',
    "Error-prone · ≥20% failed",
  );
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('0/7 assessed') && document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='1/2 tools'`,
    "error filter applies to quality coverage",
  );
  assert.ok(
    await evaluate(
      `document.querySelector('[aria-label="Tool efficiency"]').textContent.includes('Execution timing unavailable.') && document.querySelector('[aria-label="Tool quality trend"] .metrics-chart-empty')?.textContent==='No measured activity in this range.' && !document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"]')`,
    ),
    "Missing timing is not plotted as zero while matching quality calls remain counted",
  );

  await chooseOption("Filter tool optimization", "Slow · p95 ≥10s");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('18/28 assessed') && document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"]')?.getAttribute('aria-label').includes('command')`,
    "slow filter selects the measured high-p95 tool for both charts",
  );
  await chooseOption("Minimum tool calls", "Min. 20 calls");
  await wait(
    `document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='1/2 tools'`,
    "minimum-call filter retains the matching high-volume tool",
  );
  await chooseOption("Filter tool optimization", "All tools");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('18/28 assessed') && document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='1/2 tools'`,
    "minimum-call filter applies to quality and efficiency",
  );
  await chooseOption("Minimum tool calls", "Min. 5 calls");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('18/35 assessed') && document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='2/2 tools'`,
    "lower minimum restores matching missing-duration calls to coverage",
  );
  await chooseOption("Filter tool optimization", "Rarely used · ≤10 calls");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('0/7 assessed') && document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='1/2 tools'`,
    "rarely-used filter selects calls at or below ten",
  );
  await selectView("Cache");
  await selectView("Tools");
  await wait(
    `document.querySelector('[aria-label="Filter tool optimization"]')?.textContent.includes('Rarely used') && document.querySelector('[aria-label="Minimum tool calls"]')?.textContent.includes('Min. 5 calls') && document.querySelector('.tool-quality-coverage')?.textContent.startsWith('0/7 assessed')`,
    "optimization filters survive Metrics tab changes",
  );
  await chooseOption("Minimum tool calls", "Min. 1 call");
  await chooseOption("Filter tool optimization", "All tools");
  await click("Last 30d");
  await wait(
    `document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="command"]') && document.querySelector('.tool-optimization-filters [role="status"]')?.textContent==='3/3 tools'`,
    "30-day population includes the high-volume measured tool",
  );
  const populationTicks = await evaluate(
    `(()=>[...document.querySelector('[aria-label="Tool execution efficiency"] svg').querySelectorAll('text')].map(e=>e.textContent.trim()).filter(t=>/^\\d[\\d,.]*$/.test(t)))()`,
  );
  assert.ok(
    populationTicks.includes("20"),
    `Full-population p95 axis reaches the 20-second tick: ${populationTicks.join(", ")}`,
  );
  await chooseOption("Filter tool optimization", "Rarely used · ≤10 calls");
  await wait(
    `document.querySelector('[aria-label="Tool execution efficiency"] circle[role="button"][aria-label*="archived_tool"]')?.getAttribute('aria-label').includes('p95 0 ms') && document.querySelector('.tool-quality-coverage')?.textContent.startsWith('0/8 assessed')`,
    "a measured zero-duration tool remains visible in the 30-day rare group",
  );
  const rareTicks = await evaluate(
    `(()=>[...document.querySelector('[aria-label="Tool execution efficiency"] svg').querySelectorAll('text')].map(e=>e.textContent.trim()).filter(t=>/^\\d[\\d,.]*$/.test(t)))()`,
  );
  assert.deepEqual(
    rareTicks,
    populationTicks,
    "Scatter axes keep the full 30-day population scale after filtering to a zero-duration tool",
  );
  await click("Last 7d");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('0/7 assessed')`,
    "return to the seven-day tool window",
  );
  await chooseOption("Filter tool optimization", "All tools");
  await wait(
    `document.querySelector('.tool-quality-coverage')?.textContent.startsWith('18/35 assessed')`,
    "reset optimization filters before activity checks",
  );

  await evaluate(
    `document.querySelector('.tool-optimization').scrollIntoView({block:'center'})`,
  );
  await screenshot("tool-optimization-filtered-desktop");
  const populatedOutcomeIndex = facts.data.timeline.findIndex(
    (bucket) => bucket.failed + bucket.blocked + bucket.running > 0,
  );
  assert.notEqual(
    populatedOutcomeIndex,
    -1,
    "fixture has a non-success bucket",
  );
  await focusChartAt("Tool call outcomes over time", populatedOutcomeIndex);
  const outcomesTooltip = await chartTooltipText(
    "Tool call outcomes over time",
  );
  const outcomeBucket = facts.data.timeline[populatedOutcomeIndex];
  for (const [label, count] of [
    ["Succeeded", outcomeBucket.succeeded],
    ["Failed", outcomeBucket.failed],
    ["Blocked", outcomeBucket.blocked],
    ["Running", outcomeBucket.running],
  ]) {
    assert.ok(
      new RegExp(`${label}\\s*${count}`).test(outcomesTooltip),
      `Outcome tooltip reports ${label.toLowerCase()}=${count}`,
    );
  }
  const qualityBucket = facts.optimization.tools
    .flatMap((tool) => tool.quality)
    .find((bucket) => bucket.judged > 0);
  assert.ok(qualityBucket, "fixture has an assessed quality bucket");
  const qualityIndex = facts.data.timeline.findIndex(
    (bucket) => bucket.bucket === qualityBucket.bucket,
  );
  assert.ok(qualityIndex > 0, "assessed quality bucket has a preceding gap");
  await focusChartAt("Tool quality over time", qualityIndex);
  const qualityTooltip = await chartTooltipText("Tool quality over time");
  const qualityExpectations = [
    ["Unrelated tool", qualityBucket.irrelevant],
    ["Mismatched arguments", qualityBucket.argumentMismatch],
    ["Unhelpful result", qualityBucket.unhelpful],
  ];
  for (const [label, count] of qualityExpectations) {
    const value = new Intl.NumberFormat(undefined, {
      maximumFractionDigits: 1,
    }).format((count / qualityBucket.judged) * 100);
    assert.ok(
      qualityTooltip.includes(label) && qualityTooltip.includes(`${value}%`),
      `Quality tooltip reports ${label.toLowerCase()} at ${value}% of assessed calls`,
    );
  }
  await pressSelectKey("ArrowLeft", "ArrowLeft", 37, 123);
  await wait(
    `!document.querySelector('[aria-label="Tool quality over time"] [data-slot="chart-tooltip"]')`,
    "moving to an unassessed bucket dismisses the measured quality tooltip",
  );
  const gapTooltip = await evaluate(
    `document.querySelector('[aria-label="Tool quality over time"] [data-slot="chart-tooltip"]')?.innerText ?? ''`,
  );
  assert.ok(
    !gapTooltip.includes("Unrelated tool") &&
      !gapTooltip.includes("Mismatched arguments") &&
      !gapTooltip.includes("Unhelpful result"),
    "Unassessed time buckets remain gaps instead of displaying zero rates",
  );
  await focusChartAt("Tool call outcomes over time", populatedOutcomeIndex);
  const target = await evaluate(
    `(()=>{const c=document.querySelector('.tool-heatmap-cell[data-count="28"]');c.scrollIntoView({block:'center'});const r=c.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    x: target.x,
    y: target.y,
  });
  await wait(
    `[...document.querySelectorAll('.tool-heatmap-popup[data-open]')].some(p=>p.textContent.includes('28 recorded calls')&&p.checkVisibility())`,
    "heatmap hover popup details",
  );
  assert.ok(
    await evaluate(
      `!document.querySelector('.tool-heatmap-detail,.tool-activity-coverage')`,
    ),
    "Heatmap details and explanations do not occupy permanent rows",
  );
  await screenshot("tool-heatmap-hover-popup");
  await send("Input.dispatchMouseEvent", {
    type: "mousePressed",
    button: "left",
    clickCount: 1,
    x: target.x,
    y: target.y,
  });
  await send("Input.dispatchMouseEvent", {
    type: "mouseReleased",
    button: "left",
    clickCount: 1,
    x: target.x,
    y: target.y,
  });
  await wait(
    `[...document.querySelectorAll('.tool-heatmap-popup[data-open]')].some(p=>p.textContent.includes('28 recorded calls')&&p.checkVisibility())`,
    "heatmap focus details",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "ArrowRight",
    code: "ArrowRight",
  });
  assert.ok(
    await evaluate(
      `document.activeElement.matches('.tool-heatmap-cell')&&!document.activeElement.matches('[data-count="28"]')`,
    ),
    "heatmap arrow-key navigation",
  );
  await wait(
    `[...document.querySelectorAll('.tool-heatmap-popup[data-open]')].some(p=>p.checkVisibility()&&p.textContent.includes(document.activeElement.getAttribute('data-date')))`,
    "keyboard focus updates the heatmap popup",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await wait(
    `![...document.querySelectorAll('.tool-heatmap-popup[data-open]')].some(p=>p.checkVisibility())`,
    "Escape dismisses the activity popup",
  );
  await evaluate(
    `document.querySelector('.tool-activity').scrollIntoView({block:'start'})`,
  );
  await screenshot("tool-activity-desktop");
  const activityChoices = await optionLabels("Filter tool activity");
  assert.deepEqual(activityChoices, [
    "All tools",
    "command",
    "mcp_docs_search",
  ]);
  await chooseOption("Filter tool activity", "mcp_docs_search");
  await wait(
    `document.querySelector('[aria-label="Tool execution totals"]')?.textContent.startsWith('7Recorded calls')`,
    "filter updates totals",
  );
  await click("Last 24h");
  await wait(
    `document.querySelector('[aria-label="Tool call activity"]')?.textContent.includes('No recorded tool calls in this range for mcp_docs_search')`,
    "filtered no-data range explicit",
  );
  await chooseOption("Filter tool activity", "All tools");
  await wait(
    `document.querySelector('[aria-label="Tool execution totals"]')?.textContent.startsWith('28Recorded calls')`,
    "24-hour totals update",
  );
  assert.ok(
    await evaluate(
      `!!document.querySelector('.tool-heatmap-cell[data-unavailable]')`,
    ),
    "hours outside window marked unavailable",
  );
  await click("Last 30d");
  await wait(
    `document.querySelector('[aria-label="Tool execution totals"]')?.textContent.startsWith('36Recorded calls')`,
    "30-day totals update",
  );
  assert.equal(
    await evaluate(
      `document.querySelectorAll('.tool-heatmap-row[role="row"]').length`,
    ),
    31,
    "30 local dates plus hour header",
  );
  await screenshot("tool-activity-30d");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 480,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `document.querySelector('.tool-heatmap-grid').getBoundingClientRect().width<390`,
    "mobile layout rendered",
  );
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth<=innerWidth`),
    "no horizontal overflow on mobile",
  );
  await evaluate(
    `document.querySelector('.tool-heatmap-cell[data-count="28"]').click()`,
  );
  await wait(
    `[...document.querySelectorAll('.tool-heatmap-popup[data-open]')].some(p=>p.textContent.includes('28 recorded calls')&&p.checkVisibility())`,
    "heatmap tap details",
  );
  await evaluate(
    `document.querySelector('.tool-activity-heatmap').scrollIntoView({block:'start'})`,
  );
  await evaluate(
    `document.querySelector('.tool-heatmap-cell[data-count="28"]').scrollIntoView({block:'center'})`,
  );
  await screenshot("tool-activity-mobile");
  await evaluate(
    `document.querySelector('.tool-optimization').scrollIntoView({block:'start'})`,
  );
  await wait(
    `document.querySelector('.tool-efficiency-plot').getBoundingClientRect().width<390`,
    "mobile optimization layout rendered",
  );
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth <= innerWidth`),
    "Optimization charts fit mobile without horizontal overflow",
  );
  await click("Filter tool optimization");
  await wait(
    `document.querySelector('[aria-label="Filter tool optimization"]')?.getAttribute('aria-expanded')==='true' && ${optionList("Filter tool optimization")}.length===4`,
    "mobile optimization filter options open",
  );
  const popupGeometry = await evaluate(
    `(()=>{const trigger=document.querySelector('[aria-label="Filter tool optimization"]');const listbox=document.getElementById(trigger?.getAttribute('aria-controls'));const popup=listbox?.closest('[data-slot="select-content"]');const box=popup.getBoundingClientRect();const options=${optionList("Filter tool optimization")}.map(option=>{const r=option.getBoundingClientRect();return{top:r.top,bottom:r.bottom}});return{top:box.top,right:box.right,bottom:box.bottom,left:box.left,viewportWidth:innerWidth,viewportHeight:innerHeight,optionCount:options.length,optionsWithinPopup:options.every(option=>option.top>=box.top-1&&option.bottom<=box.bottom+1)}})()`,
  );
  assert.ok(
    popupGeometry.top >= 0 &&
      popupGeometry.left >= 0 &&
      popupGeometry.right <= popupGeometry.viewportWidth + 1 &&
      popupGeometry.bottom <= popupGeometry.viewportHeight + 1 &&
      popupGeometry.optionCount === 4 &&
      popupGeometry.optionsWithinPopup,
    `Mobile tool filter popup stays in the viewport: ${JSON.stringify(popupGeometry)}`,
  );
  await pressSelectKey("Escape", "Escape", 27, 53);
  await wait(
    `document.querySelector('[aria-label="Filter tool optimization"]')?.getAttribute('aria-expanded')==='false'`,
    "mobile optimization filter closes with Escape",
  );
  await screenshot("tool-optimization-mobile");
  const scroll = await evaluate(
    `(()=>{const v=document.querySelector('[aria-label="Metrics content"]');v.scrollTop=v.scrollHeight;return {bottom:v.scrollTop+v.clientHeight,total:v.scrollHeight}})()`,
  );
  assert.ok(
    scroll.bottom >= scroll.total - 2,
    "metrics bottom remains reachable",
  );
  await screenshot("tool-activity-mobile-bottom");
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth <= innerWidth`),
    "Metrics content fits mobile",
  );
  pass(
    "Persisted tool outcome charts, local-time heatmap, filters, missing coverage and mobile interactions",
  );
}
