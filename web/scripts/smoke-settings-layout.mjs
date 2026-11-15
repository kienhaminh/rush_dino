import assert from "node:assert/strict";

export async function smokeSettingsLayout({
  base,
  send,
  evaluate,
  wait,
  click,
  screenshot,
  pass,
}) {
  await send("Page.navigate", { url: base + "/settings" });
  await wait(
    `!!document.querySelector('input[name="failureLimit"]')`,
    "general settings loaded",
  );
  const geometry = await evaluate(
    `(()=>{const c=document.querySelector('.settings-column'),n=document.querySelector('[data-slot="sidebar-container"]'),g=document.querySelector('.settings-group [data-slot="card"]');return {width:c.getBoundingClientRect().width,nav:n.getBoundingClientRect().right,content:c.getBoundingClientRect().left,border:getComputedStyle(g).borderTopWidth,radius:getComputedStyle(g).borderRadius,overflow:document.documentElement.scrollWidth>innerWidth}})()`,
  );
  assert.ok(
    geometry.width <= 729 &&
      geometry.nav < geometry.content &&
      parseFloat(geometry.border) > 0 &&
      parseFloat(geometry.radius) > 0 &&
      !geometry.overflow,
    JSON.stringify(geometry),
  );
  assert.ok(
    await evaluate(`!document.querySelector('.workspace-sidebar-toggle')`),
    "Settings has no desktop collapse control",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "b",
    code: "KeyB",
    modifiers: 4,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "b",
    code: "KeyB",
    modifiers: 4,
  });
  await evaluate(
    `new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`,
  );
  assert.ok(
    await evaluate(
      `!!document.querySelector('[data-slot="sidebar"][data-state="expanded"]')`,
    ),
    "Settings sidebar stays expanded after the keyboard shortcut",
  );
  await screenshot("settings-general-desktop");
  await evaluate(
    `document.querySelector('a[href="/settings?section=providers"]').click()`,
  );
  await wait(
    `!!document.querySelector('[aria-label="Provider settings"]')`,
    "providers loaded",
  );
  await wait(
    `!!document.querySelector('[role="group"][aria-label="TypeSafe"]')`,
    "TypeSafe decision provider loaded",
  );
  assert.ok(
    await evaluate(
      `document.querySelector('[aria-label="Test connection for TypeSafe"]')?.disabled`,
    ),
    "A missing TypeSafe key cannot be tested",
  );
  await evaluate(
    `document.querySelector('[role="group"][aria-label="TypeSafe"] button').click()`,
  );
  await wait(
    `document.querySelector('[role="dialog"]')?.textContent.includes('Connect TypeSafe') && !!document.querySelector('[role="dialog"] input[type="password"]')`,
    "TypeSafe credential entry lives in its provider dialog",
  );
  await screenshot("settings-typesafe-dialog-desktop");
  await click("Cancel");
  await wait(
    `!document.querySelector('[role="dialog"]')`,
    "TypeSafe editor closes without saving",
  );
  pass("TypeSafe key entry is available under Providers without a remote test");
  await screenshot("settings-providers-desktop");
  await evaluate(`document.querySelector('a[href="/settings"]').click()`);
  await wait(
    `!!document.querySelector('input[name="failureLimit"]')`,
    "general restored",
  );
  pass(
    "Original Settings navigation, grouped content, routing work on desktop",
  );
  await evaluate(
    `(() => { history.pushState(null, "", '/settings?section=metrics'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `!!document.querySelector('.metrics-bar [role="tab"]')`,
    "Metrics toolbar loaded",
  );
  assert.ok(
    await evaluate(
      `(()=>{const h=document.querySelector('.quiet-header').getBoundingClientRect(),t=document.querySelector('.metrics-bar [role="tab"]').getBoundingClientRect();return t.top-h.bottom>=16})()`,
    ),
    "Metrics tabs have breathing room below the header",
  );
  await wait(
    `!!document.querySelector('.metrics-kpis')`,
    "overview summary loaded",
  );
  assert.ok(
    await evaluate(
      `[...document.querySelectorAll('.tool-activity,.tool-optimization,.metrics-prompt-cache')].every(n=>!n.checkVisibility())`,
    ),
    "Overview excludes detailed tool and cache sections",
  );
  await screenshot("metrics-overview-focused");
  await click("Tools");
  await wait(
    `!!document.querySelector('.tool-optimization') && document.querySelector('.tool-optimization').checkVisibility()`,
    "tool optimization charts loaded",
  );
  const emptyOptimization = await evaluate(
    `(()=>{const q=document.querySelector('[aria-label="Tool quality trend"]');const efficiency=document.querySelector('[aria-label="Tool efficiency"]');return {coverage:q.querySelector('.tool-quality-coverage')?.textContent.trim(),empty:q.querySelector('.metrics-chart-empty')?.textContent.trim(),qualityChart:!!q.querySelector('svg[aria-label="Tool quality over time"]'),efficiencyChart:!!efficiency.querySelector('svg[aria-label="Tool execution efficiency"]'),meters:q.querySelectorAll('[role="meter"],meter').length}})()`,
  );
  assert.equal(emptyOptimization.coverage, "0/0 assessed");
  assert.equal(
    emptyOptimization.empty,
    "No measured activity in this range.",
    "Empty quality history is presented as unavailable",
  );
  assert.equal(emptyOptimization.qualityChart, false);
  assert.equal(emptyOptimization.efficiencyChart, false);
  assert.equal(
    emptyOptimization.meters,
    0,
    "Empty history does not imply zero quality rates",
  );
  await screenshot("settings-metrics-padding-desktop");
  await click("Cache");
  await wait(
    `document.querySelector('.metrics-prompt-cache')?.checkVisibility()`,
    "cache has its own tab",
  );
  await evaluate(
    `(() => { history.pushState(null, "", '/settings?section=metrics&tab=quota'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `location.search==='?section=providers' && !!document.querySelector('[aria-label="Provider settings"]')`,
    "old quota URL redirects to Providers",
  );
  pass("The retired Metrics Quota tab redirects to Providers");

  await evaluate(
    `(() => { history.pushState(null, "", '/settings'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `!!document.querySelector('input[name="failureLimit"]')`,
    "General restored before mobile checks",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 480,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `document.querySelector('[data-slot="sidebar-trigger"]')?.checkVisibility() && !document.querySelector('[data-slot="sidebar-gap"]')`,
    "mobile navigation toggle visible",
  );
  await evaluate(
    `document.querySelector('[data-slot="sidebar-trigger"]').click()`,
  );
  await wait(
    `!!document.querySelector('[data-mobile="true"] a[href="/settings?section=providers"]')`,
    "mobile navigation open",
  );
  await evaluate(
    `document.querySelector('[data-mobile="true"] a[href="/settings?section=providers"]').click()`,
  );
  await wait(
    `!!document.querySelector('[role="region"][aria-label="Provider settings"]') && !document.querySelector('[role="dialog"]')`,
    "mobile navigation switches and closes",
  );
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth<=innerWidth`),
    "mobile no horizontal overflow",
  );
  await screenshot("settings-providers-mobile");
  await send("Page.navigate", { url: base + "/settings" });
  await wait(
    `!!document.querySelector('input[name="failureLimit"]')`,
    "mobile general loaded",
  );
  const p = await evaluate(
    `(()=>{const v=document.querySelector('.settings-page'),r=v.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+80}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    x: p.x,
    y: p.y,
    deltaX: 0,
    deltaY: 2000,
  });
  await wait(
    `(()=>{const v=document.querySelector('.settings-page'),b=[...v.querySelectorAll('button')].find(n=>n.textContent==='Save settings'),r=b?.getBoundingClientRect();return v.scrollTop>0&&r.top>=0&&r.bottom<=innerHeight})()`,
    "save reachable through shared scroll area",
  );
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth<=innerWidth`),
    "mobile general no horizontal overflow",
  );
  await screenshot("settings-general-mobile");
  await evaluate(
    `(() => { history.pushState(null, "", '/settings?section=metrics'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `!!document.querySelector('.metrics-bar [role="tab"]')`,
    "Mobile Metrics toolbar loaded",
  );
  assert.ok(
    await evaluate(
      `(()=>{const b=document.querySelector('.metrics-bar').getBoundingClientRect(),t=document.querySelector('.metrics-bar [role="tab"]').getBoundingClientRect();return t.top-b.top>=12&&document.documentElement.scrollWidth<=innerWidth})()`,
    ),
    "Mobile Metrics tabs retain padding without horizontal overflow",
  );
  await screenshot("settings-metrics-padding-mobile");
  pass("Short mobile navigation, scrolling and save controls remain reachable");
}
