import assert from "node:assert/strict";

export function createSelectHelpers({ send, evaluate, wait }) {
  const triggerExpression = (selector) =>
    `document.querySelector(${JSON.stringify(selector)})`;
  const optionsExpression = (selector) =>
    `(()=>{const trigger=${triggerExpression(selector)};const listbox=document.getElementById(trigger?.getAttribute('aria-controls'));return [...(listbox?.querySelectorAll('[role="option"]')??[])]})()`;

  const pressKey = async (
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

  const clickAt = async ({ x, y }) => {
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    await send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      button: "left",
      clickCount: 1,
      x,
      y,
    });
    await send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      button: "left",
      clickCount: 1,
      x,
      y,
    });
  };

  const open = async (selector) => {
    const trigger = triggerExpression(selector);
    await wait(`!!${trigger}`, `Select trigger exists: ${selector}`);
    await evaluate(
      `(()=>{const trigger=${trigger};trigger.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'});return true})()`,
    );
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 0, y: 0 });
    await wait(
      `(()=>{const trigger=${trigger};if(!trigger?.checkVisibility()||trigger.disabled)return false;const r=trigger.getBoundingClientRect();const x=r.left+r.width/2,y=r.top+r.height/2;return x>=0&&x<innerWidth&&y>=0&&y<innerHeight&&(()=>{const hit=document.elementFromPoint(x,y);return hit===trigger||trigger.contains(hit)})()})()`,
      `Select trigger is settled, visible, unobstructed, and enabled: ${selector}`,
    );
    const expanded = await evaluate(
      `${trigger}?.getAttribute('aria-expanded')==='true'`,
    );
    if (!expanded) {
      const point = await evaluate(
        `(()=>{const r=${trigger}.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2}})()`,
      );
      await clickAt(point);
    }
    try {
      await wait(
        `${trigger}?.getAttribute('aria-expanded')==='true'&&${optionsExpression(selector)}.length>0`,
        `Select options open: ${selector}`,
      );
    } catch (error) {
      const details = await evaluate(
        `(()=>{const trigger=${trigger};return {expanded:trigger?.getAttribute('aria-expanded'),controls:trigger?.getAttribute('aria-controls'),listboxes:[...document.querySelectorAll('[role="listbox"]')].map(node=>({id:node.id,options:node.querySelectorAll('[role="option"]').length,open:node.closest('[data-slot="select-content"]')?.hasAttribute('data-open')}))}})()`,
      );
      throw new Error(`${error.message}: ${JSON.stringify(details)}`, {
        cause: error,
      });
    }
  };

  const close = async (selector) => {
    const trigger = triggerExpression(selector);
    await pressKey("Escape", "Escape", 27, 53);
    await wait(
      `${trigger}?.getAttribute('aria-expanded')==='false'`,
      `Select options close: ${selector}`,
    );
  };

  const optionDetails = async (selector) => {
    await open(selector);
    const details = await evaluate(
      `${optionsExpression(selector)}.map(option=>({label:option.textContent.trim(),disabled:option.getAttribute('aria-disabled')==='true'||option.disabled===true}))`,
    );
    await close(selector);
    return details;
  };

  const optionLabels = async (selector) =>
    (await optionDetails(selector)).map((option) => option.label);

  const chooseOption = async (selector, label) => {
    await open(selector);
    const option = `${optionsExpression(selector)}.find(option=>option.textContent.trim()===${JSON.stringify(label)})`;
    await wait(`!!${option}`, `Select option is available: ${label}`);
    const point = await evaluate(
      `(()=>{const option=${option};option.scrollIntoView({block:'nearest'});const r=option.getBoundingClientRect();return{x:r.left+r.width/2,y:r.top+r.height/2,disabled:option.getAttribute('aria-disabled')==='true'}})()`,
    );
    assert.equal(point.disabled, false, `Select option is enabled: ${label}`);
    await clickAt(point);
    await wait(
      `${triggerExpression(selector)}?.textContent.includes(${JSON.stringify(label)})&&${triggerExpression(selector)}?.getAttribute('aria-expanded')==='false'`,
      `Select chooses ${label}: ${selector}`,
    );
  };

  const chooseOptionByKeyboard = async (selector, label) => {
    await open(selector);
    const labels = await evaluate(
      `${optionsExpression(selector)}.map(option=>option.textContent.trim())`,
    );
    const index = labels.indexOf(label);
    assert.notEqual(index, -1, `Select option is available: ${label}`);
    await pressKey("Home", "Home", 36, 115);
    for (let i = 0; i < index; i += 1) {
      await pressKey("ArrowDown", "ArrowDown", 40, 125);
    }
    await pressKey("Enter", "Enter", 13, 36, "\r");
    await wait(
      `${triggerExpression(selector)}?.textContent.includes(${JSON.stringify(label)})&&${triggerExpression(selector)}?.getAttribute('aria-expanded')==='false'`,
      `Select keyboard chooses ${label}: ${selector}`,
    );
  };

  return {
    optionDetails,
    optionLabels,
    chooseOption,
    chooseOptionByKeyboard,
  };
}
