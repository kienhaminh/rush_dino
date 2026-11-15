import assert from "node:assert/strict";

export async function smokeRuntimeLayout({
  base,
  send,
  evaluate,
  wait,
  click,
  screenshot,
  pass,
}) {
  const viewport = async (width, height = 954) => {
    await send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: width < 1024,
    });
  };
  const overflow = async () =>
    assert.ok(
      await evaluate(`document.documentElement.scrollWidth <= innerWidth`),
      "No horizontal page overflow",
    );
  await viewport(1259);
  await send("Page.navigate", { url: base + "/chat" });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "chat loaded",
  );
  await wait(
    `!!document.querySelector('aside#chat-runtime-status')`,
    "1259px desktop inspector is visible",
  );
  assert.equal(
    await evaluate(
      `!!document.querySelector('#chat-runtime-status[role="dialog"]')`,
    ),
    false,
  );
  assert.ok(
    await evaluate(
      `(location.pathname + location.search)==='/chat' && document.title.includes('RushDino') && !document.querySelector('vite-error-overlay')`,
    ),
    "Expected chat page without a framework error overlay",
  );
  await evaluate(
    `document.querySelector('textarea[aria-label="Message RushDino"]').focus()`,
  );
  assert.ok(
    await evaluate(
      `document.activeElement?.getAttribute('aria-label')==='Message RushDino'`,
    ),
    "Desktop inspector does not trap conversation focus",
  );
  const opened = await evaluate(`(()=>{
    const main=document.querySelector('.chat-workspace > div').getBoundingClientRect();
    const panel=document.querySelector('#chat-runtime-status').getBoundingClientRect();
    const composer=document.querySelector('.chat-composer').getBoundingClientRect();
    const welcome=document.querySelector('[aria-label="Conversation start"] [data-slot="empty"]').getBoundingClientRect();
    return {mainLeft:main.left,panelLeft:panel.left,panelRight:panel.right,
      composerLeft:composer.left,composerRight:composer.right,composerWidth:composer.width,
      welcomeLeft:welcome.left,welcomeRight:welcome.right,welcomeWidth:welcome.width};
  })()`);
  assert.ok(
    opened.composerRight <= opened.panelLeft + 1 &&
      opened.welcomeRight <= opened.panelLeft + 1 &&
      opened.panelRight <= 1259,
    "Inspector does not cover the composer or welcome content",
  );
  assert.ok(
    Math.abs(
      opened.composerLeft +
        opened.composerWidth / 2 -
        (opened.mainLeft + opened.panelLeft) / 2,
    ) <= 1 &&
      Math.abs(
        opened.welcomeLeft +
          opened.welcomeWidth / 2 -
          (opened.mainLeft + opened.panelLeft) / 2,
      ) <= 1,
    "Composer and welcome content stay centered beside the inspector",
  );
  await overflow();
  await screenshot("runtime-desktop-1259");
  await click("Hide runtime status");
  await wait(
    `!document.querySelector('#chat-runtime-status')`,
    "inspector closed",
  );
  assert.ok(
    (await evaluate(
      `document.querySelector('[aria-label="Conversation start"] [data-slot="empty"]').getBoundingClientRect().width`,
    )) >
      opened.welcomeWidth + 280,
    "Closing the inspector returns its reserved width to chat",
  );
  await click("Show runtime status");
  await viewport(1024);
  await wait(
    `!!document.querySelector('aside#chat-runtime-status')`,
    "1024px desktop inspector is visible",
  );
  assert.ok(
    await evaluate(`(()=>{
      const panel=document.querySelector('#chat-runtime-status').getBoundingClientRect();
      return panel.right<=innerWidth && ['.chat-composer','[aria-label="Conversation start"] [data-slot="empty"]']
        .every(selector=>document.querySelector(selector).getBoundingClientRect().right<=panel.left+1);
    })()`),
    "Inspector leaves the composer and welcome content unobscured at 1024px",
  );
  await overflow();
  await screenshot("runtime-desktop-1024");
  pass(
    "Runtime status reserves chat space at 1259px and 1024px; toggling reclaims conversation width",
  );
  await send("Page.navigate", { url: base + "/agents" });
  await wait(
    `(location.pathname + location.search)==='/agents' && !!document.querySelector('[aria-label="Agents"]') && !document.querySelector('.chat-workspace')`,
    "agents loaded",
  );
  assert.equal(
    await evaluate(
      `!!document.querySelector('[aria-controls="chat-runtime-status"]')`,
    ),
    false,
    "Toggle exists only on /chat",
  );
  assert.equal(
    await evaluate(`!!document.querySelector('#chat-runtime-status')`),
    false,
  );
  await send("Page.navigate", { url: base + "/chat" });
  await wait(
    `!!document.querySelector('aside#chat-runtime-status')`,
    "chat toggle and panel restored",
  );
  await viewport(390, 480);
  await wait(
    `!document.querySelector('#chat-runtime-status')`,
    "mobile status starts closed",
  );
  await click("Show runtime status");
  await wait(
    `!!document.querySelector('#chat-runtime-status[role="dialog"]')`,
    "mobile sheet open",
  );
  await wait(
    `(()=>{const p=document.querySelector('#chat-runtime-status');const b=p.getBoundingClientRect();return b.left>=0&&b.right<=innerWidth+1&&getComputedStyle(p).opacity==='1'})()`,
    "mobile sheet animation completed",
  );
  await click("Activity Monitor");
  await wait(
    `!!document.querySelector('section[aria-label="Activity Monitor"]')`,
    "activity expanded",
  );
  await wait(
    `(()=>{const v=document.querySelector('[aria-label="Runtime status sections"]');return v.scrollHeight>v.clientHeight})()`,
    "mobile sections overflow within their ScrollArea",
  );
  const target = await evaluate(
    `(()=>{const v=document.querySelector('[aria-label="Runtime status sections"]');const b=v.getBoundingClientRect();return {x:b.left+b.width/2,y:b.top+40}})()`,
  );
  await send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    x: target.x,
    y: target.y,
    deltaX: 0,
    deltaY: 600,
  });
  await wait(
    `document.querySelector('[aria-label="Runtime status sections"]').scrollTop>0`,
    "wheel scrolls runtime sections",
  );
  await evaluate(
    `document.querySelector('[aria-label="Runtime status sections"]').focus()`,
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
    `(()=>{const v=document.querySelector('[aria-label="Runtime status sections"]');return v.scrollTop+v.clientHeight>=v.scrollHeight-2})()`,
    "keyboard reaches bottom sections",
  );
  const mobile = await evaluate(`(()=>{
    const p=document.querySelector('#chat-runtime-status').getBoundingClientRect();
    const c=document.querySelector('[aria-label="Close runtime status"]').getBoundingClientRect();
    return {left:p.left,right:p.right,closeTop:c.top,closeBottom:c.bottom};
  })()`);
  assert.ok(
    mobile.left >= 0 &&
      mobile.right <= 391 &&
      mobile.closeTop >= 0 &&
      mobile.closeBottom <= 480,
    "Mobile sheet and fixed close control fit a short viewport",
  );
  await overflow();
  await screenshot("runtime-mobile-390");
  await click("Close runtime status");
  await wait(
    `!document.querySelector('#chat-runtime-status')`,
    "mobile sheet closed",
  );
  pass("Runtime toggle is chat-only; mobile sheet remains usable at 390x480");
}
