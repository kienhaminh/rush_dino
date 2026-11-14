import assert from "node:assert/strict";

export async function smokeContext({
  base,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
}) {
  await send("Page.navigate", { url: base + "/chat" });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat ready",
  );
  const submit = async (message) => {
    await input('textarea[aria-label="Message RushDino"]', message);
    await wait(
      `!document.querySelector('[aria-label="Send message"]').disabled`,
      "send enabled",
    );
    await click("Send message");
    await wait(
      `document.querySelector('#cscroll')?.textContent.includes(${JSON.stringify(message)}) && !!document.querySelector('[aria-label="Send message"]')`,
      "reply settled",
    );
  };
  await submit("web-smoke-context-reported");
  await wait(
    `document.querySelector('.context-window')?.textContent.includes('Context used')`,
    "reported context loaded",
  );
  assert.ok(
    await evaluate(
      `(()=>{const m=document.querySelector('.context-meter');return m && Number(m.getAttribute('aria-valuemax'))>0 && m.querySelector('i').getBoundingClientRect().width>0})()`,
    ),
    "Models absent from the catalog still show context progress against the configured budget",
  );
  assert.ok(
    await evaluate(
      `document.querySelector('.context-progress-label')?.textContent.includes('Estimate') && [...document.querySelectorAll('.context-part')].some(n=>n.textContent.includes('Tool definitions')&&n.textContent.includes('≈'))`,
    ),
  );
  assert.ok(
    await evaluate(`!document.querySelector('.context-tools')`),
    "Context omits the tool inventory",
  );
  await screenshot("context-reported");
  pass(
    "Context progress and estimated allocation remain visible without a tool inventory",
  );
  await submit("web-smoke-context-unscaled");
  await wait(
    `document.querySelector('.context-window')?.textContent.includes('Estimated context')`,
    "unreported usage shows unscaled estimates",
  );
  await screenshot("context-unscaled");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 480,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    `!document.querySelector('#chat-runtime-status')`,
    "mobile sheet closed",
  );
  await click("Show runtime status");
  await wait(
    `document.querySelector('#chat-runtime-status[role="dialog"]')?.getBoundingClientRect().right <= innerWidth+1`,
    "mobile sheet visible",
  );
  const point = await evaluate(
    `(()=>{const v=document.querySelector('[aria-label="Runtime status sections"]');const b=v.getBoundingClientRect();return {x:b.left+b.width/2,y:b.top+50}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    x: point.x,
    y: point.y,
    deltaX: 0,
    deltaY: 1200,
  });
  await wait(
    `document.querySelector('[aria-label="Runtime status sections"]').scrollTop>0`,
    "runtime sections remain reachable in the shared ScrollArea",
  );
  assert.ok(
    await evaluate(`document.documentElement.scrollWidth <= innerWidth`),
    "Context has no horizontal page overflow",
  );
  await screenshot("context-mobile");
  await click("Close runtime status");
  await wait(
    `!document.querySelector('#chat-runtime-status')`,
    "mobile context closes",
  );
  pass(
    "Unscaled allocation remains explicitly estimated and scrolls on short mobile screens",
  );
}
