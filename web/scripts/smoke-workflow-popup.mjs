import assert from "node:assert/strict";

export async function smokeWorkflowPopup({ evaluate, send, click, wait }) {
  const box = () =>
    evaluate(
      `(()=>{const r=document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height}})()`,
    );
  const inside = `(()=>{const p=document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect(),c=document.querySelector('.workflow-canvas-stage').getBoundingClientRect();return p.left>=c.left&&p.top>=c.top&&p.right<=c.right+1&&p.bottom<=c.bottom+1})()`;
  const drag = async (label, dx, dy) => {
    const point = await evaluate(
      `(()=>{const r=document.querySelector('[aria-label="${label}"]').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`,
    );
    await send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      ...point,
      button: "left",
      clickCount: 1,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x: point.x + dx,
      y: point.y + dy,
      button: "left",
      buttons: 1,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      x: point.x + dx,
      y: point.y + dy,
      button: "left",
      clickCount: 1,
    });
  };
  const initial = await box();
  await drag("Move workflow details", -180, 40);
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().left<${initial.x - 100}`,
    "popup follows pointer into canvas",
  );
  await wait(inside, "drag stays in canvas");
  const moved = await box();
  await drag("Resize workflow details", -70, -90);
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().height<${moved.height - 40}`,
    "resize changes popup height",
  );
  assert.ok(
    (await box()).width < moved.width - 30,
    "resize changes width independently",
  );
  const beforeExpandResize = await box();
  await drag("Resize workflow details", 2000, 2000);
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().width>${beforeExpandResize.width + 20}`,
    "resize grows popup",
  );
  await wait(inside, "resizing clips at the canvas boundary");
  const afterExpandResize = await box();
  assert.ok(
    Math.abs(afterExpandResize.x - beforeExpandResize.x) < 1 &&
      Math.abs(afterExpandResize.y - beforeExpandResize.y) < 1,
    "resizing keeps its opposite corner fixed",
  );
  await drag("Move workflow details", -2000, -2000);
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().left < document.querySelector('.workflow-canvas-stage').getBoundingClientRect().left+12`,
    "drag reaches left canvas edge",
  );
  await wait(inside, "drag clamps at canvas edges");
  await evaluate(
    `document.querySelector('[aria-label="Move workflow details"]').focus()`,
  );
  const beforeKey = await box();
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "ArrowRight",
    code: "ArrowRight",
    windowsVirtualKeyCode: 39,
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "ArrowRight",
    code: "ArrowRight",
    windowsVirtualKeyCode: 39,
  });
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().left>${beforeKey.x}`,
    "keyboard moves popup",
  );
  await click("Collapse workflow details");
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().height<120`,
    "collapse preserves movable header",
  );
  await drag("Move workflow details", 0, 2000);
  await wait(inside, "collapsed popup can move to canvas bottom");
  await wait(
    `document.querySelector('[aria-label="Workflow details"]').getBoundingClientRect().top>300`,
    "collapsed popup reaches bottom",
  );
  const collapsedAtBottom = await box();
  assert.ok(
    collapsedAtBottom.y > 300,
    "collapsed header reaches the bottom independently of expanded height",
  );
  await click("Expand workflow details");
  await wait(inside, "expanded popup stays in canvas");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 320,
    height: 480,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await wait(inside, "custom popup adapts to smaller viewport");
  await click("Reset workflow details position");
  await wait(inside, "reset restores mobile bounds");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await click("Reset workflow details position");
  await evaluate(
    `new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`,
  );
}
