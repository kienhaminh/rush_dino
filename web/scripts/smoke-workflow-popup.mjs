import assert from "node:assert/strict";

export async function smokeWorkflowPopup({ evaluate, send, click, wait }) {
  await send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-reduced-motion", value: "no-preference" }],
  });
  const anchored = `(()=>{const panel=document.querySelector('.workflow-hub'),stage=document.querySelector('.workflow-canvas-stage');if(!panel||!stage)return false;const p=panel.getBoundingClientRect(),s=stage.getBoundingClientRect(),gap=innerWidth<=900?8:16;return Math.abs(p.left-s.left-gap)<1&&Math.abs(s.bottom-p.bottom-gap)<1&&p.top>=s.top&&p.right<=s.right})()`;
  const centered = `(()=>{const c=document.querySelector('.workflow-canvas').getBoundingClientRect(),w=document.querySelector('.workflow-world').getBoundingClientRect(),p=document.querySelector('.workflow-hub').getBoundingClientRect();return Math.abs(w.left+w.width/2-c.left-c.width/2)<2&&Math.abs(w.top+w.height/2-c.top-c.height/2)<=22&&w.left>=c.left&&w.right<=c.right&&w.top>=c.top&&w.bottom<=c.bottom&&w.bottom<=p.top})()`;
  const settled = `!document.querySelector('.workflow-canvas-stage').getAnimations({subtree:true}).some(a=>a.playState==='running')`;
  await wait(centered, "graph initially centers in the unobscured canvas");
  await wait(
    anchored,
    "inspector is anchored at the bottom-left of the canvas",
  );
  await wait(
    `(()=>{const stage=document.querySelector('.workflow-canvas-stage').getBoundingClientRect(),page=document.querySelector('.workflow-detail-page').getBoundingClientRect();return Math.abs(stage.top-page.top)<1&&Math.abs(stage.height-page.height)<1})()`,
    "canvas fills the page below the workspace breadcrumb",
  );
  for (const [width, height] of [
    [1180, 780],
    [320, 480],
    [1180, 780],
  ]) {
    await send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await wait(
      anchored,
      "inspector follows canvas bounds after viewport changes",
    );
    await wait(settled, "viewport layout settles");
    await wait(centered, "resizing refits and centers the graph");
    await click("Zoom in");
    for (const action of ["Collapse", "Expand"]) {
      const heights = await evaluate(
        `new Promise(resolve=>{const panel=document.querySelector('.workflow-hub'),values=[panel.getBoundingClientRect().height];document.querySelector('[aria-label="${action} workflow details"]').click();const start=performance.now();function frame(now){values.push(panel.getBoundingClientRect().height);if(now-start<350)requestAnimationFrame(frame);else resolve(values)}requestAnimationFrame(frame)})`,
      );
      const first = heights[0],
        last = heights.at(-1);
      assert.ok(
        Math.abs(first - last) > 40,
        `${action} changes inspector height`,
      );
      assert.ok(
        heights.some(
          (h) => h > Math.min(first, last) + 2 && h < Math.max(first, last) - 2,
        ),
        `${action} visibly animates through intermediate heights`,
      );
      await wait(settled, `${action} animation settles`);
      await wait(anchored, `${action} keeps inspector at bottom-left`);
      await wait(
        centered,
        `${action} refits and centers graph clear of inspector`,
      );
    }
  }
  const expandedHeight = await evaluate(
    `document.querySelector('.workflow-hub').getBoundingClientRect().height`,
  );
  await send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-reduced-motion", value: "reduce" }],
  });
  for (const action of ["Collapse", "Expand"]) {
    await click(`${action} workflow details`);
    await evaluate(
      `new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`,
    );
    assert.ok(
      await evaluate(
        `Math.abs(document.querySelector('.workflow-hub').getBoundingClientRect().height-${action === "Collapse" ? 46 : expandedHeight})<1`,
      ),
      "reduced motion switches directly to the target panel height",
    );
    await wait(
      centered,
      "reduced-motion toggle keeps graph centered and visible",
    );
  }
  await send("Emulation.setEmulatedMedia", { features: [] });

  await evaluate(
    `new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`,
  );
}
