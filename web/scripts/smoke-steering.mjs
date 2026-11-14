import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";

export async function smokeSteering({
  base,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
  output,
}) {
  const composer = 'textarea[aria-label="Message RushDino"]';
  const conversation = `(await (await fetch('/api/conversations/desktop')).json())`;
  const read = () => evaluate(`(async()=>${conversation})()`);
  const terminal = async (id) => {
    await wait(
      `(async()=>['completed','aborted','failed'].includes((await (await fetch('/api/runs/${id}')).json()).snapshot.state))()`,
      "run terminal",
    );
    return evaluate(
      `(async()=>(await (await fetch('/api/runs/${id}')).json()).snapshot)()`,
    );
  };
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector(${JSON.stringify(composer)})`,
    "Main chat",
  );
  assert.equal(
    await evaluate(
      `(async()=>(await fetch('/api/system/kill-switch')).status)()`,
    ),
    404,
    "Retired system kill-switch API is absent",
  );
  assert.ok(
    await evaluate(
      `!document.querySelector('[aria-label="Master switch"]') && !document.body.textContent.includes('Autonomous work is off.')`,
    ),
    "Retired system controls are absent",
  );
  pass("System kill-switch API and controls are removed");
  for (const [label, width, height] of [
    ["desktop", 1440, 900],
    ["mobile", 390, 640],
  ]) {
    await send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: label === "mobile",
    });
    const beforeProgress = await evaluate(
      `Array.from(document.querySelectorAll('[role="article"]')).filter(n=>n.textContent.includes('Progress delivered before steering or Stop.')).length`,
    );
    await input(composer, `web-smoke-steering-start ${label}`);
    await wait(
      `document.querySelector('[aria-label="Send message"]')?.disabled===false`,
      "opening message ready",
    );
    await click("Send message");
    await wait(`(async()=>!!${conversation}.activeRun)()`, "Main active");
    const run = (await read()).activeRun;
    await wait(
      `(async()=>${conversation}.messages.some(m=>m.traceId===${JSON.stringify(run.traceId)}&&m.content==='Progress delivered before steering or Stop.'))()`,
      "delivered progress",
    );
    await wait(
      `Array.from(document.querySelectorAll('[role="article"]')).filter(n=>n.textContent.includes('Progress delivered before steering or Stop.')).length>${beforeProgress}`,
      "progress bubble rendered",
    );
    await wait(
      `!!document.querySelector('[aria-label="Steer Main"]')`,
      "steering control",
    );
    assert.equal(
      await evaluate(`!!document.querySelector('[aria-label="Stop run"]')`),
      false,
      "Active Main chat has no Stop control",
    );
    await input(composer, `web-smoke-steering-update ${label}`);
    await screenshot(`steering-${label}-active`);
    for (let i = 1; i <= 2; i++) {
      if (i === 2) await input(composer, `web-smoke-steering-update ${label}`);
      await wait(
        `document.querySelector('[aria-label="Steer Main"]')?.disabled===false`,
        "steering available",
      );
      await click("Steer Main");
      await wait(
        `(async()=>${conversation}.messages.filter(m=>m.role==='user'&&m.traceId===${JSON.stringify(run.traceId)}&&m.content===${JSON.stringify(`web-smoke-steering-update ${label}`)}).length===${i})()`,
        "steering durably visible",
      );
    }
    const origin = await evaluate("performance.timeOrigin");
    await send("Page.reload");
    await wait(
      `performance.timeOrigin!==${origin} && !!document.querySelector(${JSON.stringify(composer)})`,
      "reloaded chat",
    );
    const finished = await terminal(run.id);
    assert.equal(finished.state, "completed");
    const data = await read();
    const own = data.messages.filter((m) => m.traceId === run.traceId);
    assert.equal(
      own.filter((m) => m.role === "user").length,
      3,
      "One opening and two steering messages share the run",
    );
    assert.ok(
      own.some((m) => m.content.includes("Steering applied to 2 messages:")),
      "Model consumed both same-text steering messages",
    );
    assert.ok(
      own.some(
        (m) => m.content === "Progress delivered before steering or Stop.",
      ),
      "Delivered progress survives steering",
    );
    assert.ok(
      !own.some((m) => m.content.includes("STALE steering fallback")),
      "Stale fallback is suppressed",
    );
    const runs = await evaluate(
      `(async()=>(await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=20')).json()).items)()`,
    );
    assert.equal(
      runs.filter((r) => r.title.includes(`web-smoke-steering-start ${label}`))
        .length,
      1,
      "Steering creates no new run",
    );
    const rejected = await evaluate(
      `(async()=>{const r=await fetch('/api/runs/${run.id}/steer',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({message:'Too late',requestId:crypto.randomUUID()})});return r.status})()`,
    );
    assert.equal(
      rejected,
      409,
      "A new steering request cannot enter a closed run",
    );
    await wait(
      `document.querySelector('#cscroll')?.textContent.includes(${JSON.stringify(`Steering applied to 2 messages: web-smoke-steering-update ${label}`)}) && !!document.querySelector('[aria-label="Send message"]') && !document.querySelector('[aria-label="RushDino is working"]')`,
      "completed steering bubbles",
    );
    assert.ok(
      await evaluate("document.documentElement.scrollWidth<=innerWidth"),
      "No horizontal overflow",
    );
    const scroll = await evaluate(
      `(()=>{const e=document.querySelector('#cscroll'),r=e.getBoundingClientRect();return {top:e.scrollTop,overflow:e.scrollHeight>e.clientHeight,x:r.x+r.width/2,y:r.y+r.height/2}})()`,
    );
    if (scroll.overflow) {
      await send("Input.dispatchMouseEvent", {
        type: "mouseWheel",
        x: scroll.x,
        y: scroll.y,
        deltaX: 0,
        deltaY: -200,
      });
      await wait(
        `document.querySelector('#cscroll').scrollTop<${scroll.top}`,
        "wheel scroll reaches earlier messages",
      );
      await evaluate("document.querySelector('#cscroll').focus()");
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
        `(()=>{const e=document.querySelector('#cscroll');return e.scrollHeight-e.clientHeight-e.scrollTop<2})()`,
        "keyboard reaches latest message",
      );
    }
    await screenshot(`steering-${label}-completed`);
    pass(
      `${label}: same-run repeated steering, tool progress, reload, stale-response suppression and closed-run refusal`,
    );

    await input(composer, `web-smoke-steering-start stop-${label}`);
    await wait(
      `document.querySelector('[aria-label="Send message"]')?.disabled===false`,
      "next message ready after steering completion",
    );
    await click("Send message");
    await wait(
      `(async()=>!!${conversation}.activeRun)()`,
      "cancellable Main run",
    );
    const cancelled = (await read()).activeRun;
    await wait(
      `(async()=>${conversation}.messages.some(m=>m.traceId===${JSON.stringify(cancelled.traceId)}&&m.content==='Progress delivered before steering or Stop.'))()`,
      "progress before Stop",
    );
    await evaluate(`fetch('/api/runs/${cancelled.id}/abort',{method:'POST'})`);
    assert.equal((await terminal(cancelled.id)).state, "aborted");
    const stopped = (await read()).messages.filter(
      (m) => m.traceId === cancelled.traceId && m.role === "assistant",
    );
    assert.deepEqual(
      stopped.map((m) => m.content),
      ["Progress delivered before steering or Stop."],
      "Runtime cancellation preserves earlier progress but publishes no late reply",
    );
    await wait(
      `!!document.querySelector('[aria-label="Send message"]') && !document.querySelector('[aria-label="Stop run"]')`,
      "ready after runtime cancellation",
    );
    await screenshot(`steering-${label}-stopped`);
    pass(
      `${label}: no Stop UI; internal cancellation publishes no late fallback`,
    );

    await input(composer, `web-smoke-cancel plain-${label}`);
    await wait(
      `document.querySelector('[aria-label="Send message"]')?.disabled===false`,
      "plain message ready",
    );
    await click("Send message");
    await wait(
      `(async()=>!!${conversation}.activeRun)()`,
      "plain reply in flight",
    );
    const plain = (await read()).activeRun;
    // The external provider holds this request for ten seconds.
    await new Promise((resolve) => setTimeout(resolve, 1200));
    await evaluate(`fetch('/api/runs/${plain.id}/abort',{method:'POST'})`);
    assert.equal((await terminal(plain.id)).state, "aborted");
    const plainMessages = (await read()).messages.filter(
      (m) => m.traceId === plain.traceId && m.role === "assistant",
    );
    assert.deepEqual(
      plainMessages,
      [],
      "An aborted first reply never enters the display transcript",
    );
    await writeFile(
      join(output, `steering-${label}-state.json`),
      JSON.stringify(
        {
          run: finished,
          transcript: own,
          cancelled,
          stopped,
          plain,
          plainMessages,
          closedStatus: rejected,
        },
        null,
        2,
      ),
    );
    await wait(
      `!!document.querySelector('[aria-label="Send message"]') && !document.querySelector('[aria-label="Stop run"]')`,
      "ready after plain runtime cancellation",
    );
    pass(
      `${label}: internal cancellation suppresses a late first reply with no prior progress`,
    );
  }
  await input(composer, "Continue after Stop");
  await wait(
    `document.querySelector('[aria-label="Send message"]')?.disabled===false`,
    "recovery message ready",
  );
  await click("Send message");
  await wait(
    `(async()=>${conversation}.messages.some(m=>m.role==='user'&&m.content==='Continue after Stop')&&!${conversation}.activeRun)()`,
    "next Main turn completes after cancellation",
  );
  const next = await evaluate(
    `(async()=>(await (await fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')).json()).items[0])()`,
  );
  assert.equal(next.state, "completed");
  assert.ok(
    (await read()).messages.some(
      (m) =>
        m.traceId === next.traceId &&
        m.role === "assistant" &&
        m.content === "Local web smoke reply.",
    ),
    "The following turn delivers its reply",
  );
  pass("Main remains usable after repeated steering and cancellation");
}
