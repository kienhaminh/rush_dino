import assert from "node:assert/strict";

export async function smokeUpdates({
  base,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
}) {
  const ids = `Array.from(document.querySelectorAll('#cscroll [data-message-id]')).map(n=>n.dataset.messageId).filter(id=>id.startsWith('history-'))`;
  const button = `Array.from(document.querySelectorAll('button')).find(n=>n.textContent==='Load earlier messages')`;
  const composer = 'textarea[aria-label="Message RushDino"]';
  await send("Page.addScriptToEvaluateOnNewDocument", {
    source: `(()=>{
      const original=window.fetch;
      window.eventEvidence={connections:0,closed:0,blocked:0,requests:[]};
      window.fetch=async(...args)=>{
        const url=String(args[0] instanceof Request?args[0].url:args[0]);
        window.eventEvidence.requests.push({url,method:args[1]?.method??'GET'});
        if(!url.endsWith('/api/conversations/desktop/events'))return original(...args);
        if(window.blockConversationEvents){window.eventEvidence.blocked++;return new Response('',{status:503});}
        const response=await original(...args);
        if(!response.ok)return response;
        window.eventEvidence.connections++;
        const reader=response.body.getReader();
        window.disconnectConversationEvents=()=>reader.cancel();
        return new Response(new ReadableStream({
          async pull(controller){
            try{const {done,value}=await reader.read();if(done){window.eventEvidence.closed++;controller.close();}else controller.enqueue(value);}
            catch(error){window.eventEvidence.closed++;controller.error(error);}
          },
          cancel(){window.eventEvidence.closed++;return reader.cancel();}
        }),{status:response.status,headers:response.headers});
      };
    })()`,
  });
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
    await send("Page.navigate", { url: `${base}/chat` });
    await wait(`${ids}.length===100 && !!(${button})`, "bounded snapshot");
    await wait(
      "window.eventEvidence.connections===1",
      "authenticated SSE connection",
    );
    await screenshot(`updates-${label}-initial`);
    assert.deepEqual(
      await evaluate(ids),
      Array.from(
        { length: 100 },
        (_, i) => `history-${String(i + 150).padStart(3, "0")}`,
      ),
    );
    await evaluate(`(()=>{
      const original=window.fetch;
      window.chatRequests=[];
      window.fetch=async(...args)=>{
        const url=String(args[0] instanceof Request?args[0].url:args[0]);
        window.chatRequests.push(url);
        if(url.includes('/api/conversations/desktop/messages?')){
          if(window.failHistory){window.failHistory=false;throw new TypeError('Simulated history connection loss');}
          const response=await original(...args);
          if(window.holdHistory)await new Promise(resolve=>window.releaseHistory=resolve);
          return response;
        }
        return original(...args);
      };
      window.holdHistory=true;
    })()`);
    const viewport = await evaluate(
      `(()=>{const r=document.querySelector('#cscroll').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`,
    );
    await send("Input.dispatchMouseEvent", {
      type: "mouseWheel",
      ...viewport,
      deltaX: 0,
      deltaY: -100000,
    });
    await wait(
      `document.querySelector('#cscroll').scrollTop<1`,
      "history start reached by wheel",
    );
    await send("Input.dispatchMouseEvent", {
      type: "mouseWheel",
      ...viewport,
      deltaX: 0,
      deltaY: 350,
    });
    await wait(
      `document.querySelector('#cscroll').scrollTop>100`,
      "history reading position",
    );
    const anchor = await evaluate(`(()=>{
      const v=document.querySelector('#cscroll'), top=v.getBoundingClientRect().top;
      const n=Array.from(v.querySelectorAll('[data-message-id]')).find(n=>n.dataset.messageId.startsWith('history-')&&n.getBoundingClientRect().top>=top);
      return {id:n.dataset.messageId,offset:n.getBoundingClientRect().top-top};
    })()`);
    await click("Load earlier messages");
    await wait(
      `typeof window.releaseHistory==='function'`,
      "history response held",
    );
    assert.equal(await evaluate(`${ids}.length`), 100);
    await screenshot(`updates-${label}-loading`);
    await evaluate(
      `(()=>{window.releaseHistory(); window.holdHistory=false;})()`,
    );
    await wait(`${ids}.length===200`, "older page prepended");
    await wait(
      `!document.querySelector('#cscroll').hasAttribute('data-pending-scroll')`,
      "anchoring settled",
    );
    const offset = await evaluate(
      `(()=>{const v=document.querySelector('#cscroll');return v.querySelector('[data-message-id="${anchor.id}"]').getBoundingClientRect().top-v.getBoundingClientRect().top})()`,
    );
    assert.ok(
      Math.abs(offset - anchor.offset) <= 3,
      `${label} prepend changed reading anchor by ${offset - anchor.offset}px`,
    );
    pass(`${label}: bounded initial history and preserved prepend anchor`);
    await evaluate(`window.failHistory=true`);
    await click("Load earlier messages");
    await wait(
      `!!document.querySelector('[role="alert"]')`,
      "history failure notice",
    );
    assert.equal(await evaluate(`${ids}.length`), 200);
    await screenshot(`updates-${label}-retry`);
    await click("Load earlier messages");
    await wait(
      `${ids}.length===250 && !(${button})`,
      "history retry completed",
    );
    assert.deepEqual(
      await evaluate(ids),
      Array.from(
        { length: 250 },
        (_, i) => `history-${String(i).padStart(3, "0")}`,
      ),
    );
    await evaluate(`document.querySelector('#cscroll').scrollTop=0`);
    await screenshot(`updates-${label}-history`);
    assert.ok(
      await evaluate(`document.documentElement.scrollWidth<=innerWidth`),
      "No horizontal overflow",
    );
    const idleReads = await evaluate(
      `window.chatRequests.filter(u=>u.includes('/updates')).length`,
    );
    await new Promise((resolve) => setTimeout(resolve, 4200));
    assert.equal(
      await evaluate(
        `window.chatRequests.filter(u=>u.includes('/updates')).length`,
      ),
      idleReads,
      "An idle connected SSE stream must suppress transcript polling",
    );
    assert.deepEqual(
      await evaluate(
        `window.chatRequests.filter(u=>new URL(u,location.origin).pathname==='/api/conversations/desktop')`,
      ),
      [],
    );
    pass(
      `${label}: history retry, exact ordering, SSE without idle polling and no overflow`,
    );
  }
  await input(composer, "web-smoke-updates-live");
  await click("Send message");
  await wait(
    `Array.from(document.querySelectorAll('[role="article"]')).some(n=>n.textContent.includes('Local web smoke reply.')) && !document.querySelector('[aria-label="Steer Main"]')`,
    "live completion through deltas",
  );
  await screenshot("updates-mobile-live");
  await send("Page.reload");
  await wait(`${ids}.length===98`, "reload restores bounded latest page");
  pass("Live completion and bounded reload preserve the new turn");
  await input(composer, "Draft survives a conversation resync");
  assert.equal(
    await evaluate(
      `(async()=>(await fetch('/api/sessions/desktop/reset',{method:'POST'})).status)()`,
    ),
    200,
  );
  await wait(
    `!!document.querySelector('[aria-label="Conversation start"]')`,
    "reset resync",
  );
  assert.equal(
    await evaluate(`document.querySelector(${JSON.stringify(composer)}).value`),
    "Draft survives a conversation resync",
  );
  await input(composer, "web-smoke-updates-after-reset");
  await click("Send message");
  await wait(
    `Array.from(document.querySelectorAll('[role="article"]')).some(n=>n.textContent.includes('Local web smoke reply.')) && !document.querySelector('[aria-label="Steer Main"]')`,
    "turn after reset",
  );
  await screenshot("updates-mobile-after-reset");
  pass("Reset forces fresh snapshot without losing draft; next turn works");

  const notifyWithoutUI = async (marker) =>
    evaluate(`(async()=>{
      const response=await fetch('/api/runs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({conversationId:'desktop',message:${JSON.stringify(marker)}})});
      if(!response.ok)throw new Error('Fixture admission failed: '+response.status);
      const run=await response.json();
      for(let i=0;i<80;i++){
        const {snapshot:current}=await(await fetch('/api/runs/'+run.id)).json();
        if(current.state==='completed')return run.id;
        if(current.state==='failed')throw new Error(current.error);
        await new Promise(resolve=>setTimeout(resolve,25));
      }
      throw new Error('Fixture run did not complete');
    })()`);
  const shown = (marker) =>
    `Array.from(document.querySelectorAll('[role="article"]')).some(n=>n.textContent.includes(${JSON.stringify(marker)}))`;
  await wait(
    "window.eventEvidence.connections>0 && typeof window.disconnectConversationEvents==='function'",
    "SSE before missed update",
  );
  await evaluate("window.disconnectConversationEvents()");
  const admitted = await evaluate(
    "window.eventEvidence.requests.filter(r=>r.method==='POST'&&r.url==='/api/runs').length",
  );
  await notifyWithoutUI("SSE reconnect missed update 7319");
  await wait(shown("SSE reconnect missed update 7319"), "reconnect catch-up");
  assert.equal(
    await evaluate(
      "window.eventEvidence.requests.filter(r=>r.method==='POST'&&r.url==='/api/runs').length",
    ),
    admitted + 1,
    "Reconnect never resubmits a mutation",
  );
  await wait("window.eventEvidence.connections>=2", "SSE reconnected");
  pass(
    "SSE reconnect catches missed completed turns without replaying admission",
  );

  await evaluate(
    "(window.blockConversationEvents=true,window.disconnectConversationEvents())",
  );
  await wait("window.eventEvidence.blocked>0", "SSE failure injected");
  await notifyWithoutUI("SSE fallback polling 4926");
  await wait(shown("SSE fallback polling 4926"), "polling fallback");
  const connections = await evaluate("window.eventEvidence.connections");
  await evaluate("window.blockConversationEvents=false");
  await wait(
    `window.eventEvidence.connections>${connections}`,
    "SSE recovered after polling fallback",
  );
  pass(
    "SSE unavailable falls back to deltas and reconnects without losing history",
  );

  const closed = await evaluate("window.eventEvidence.closed");
  await evaluate(
    `(()=>{history.pushState(null,'','/settings');window.dispatchEvent(new PopStateEvent('popstate'));})()`,
  );
  await wait(
    `window.eventEvidence.closed>${closed}`,
    "leaving Chat cancels its event reader",
  );
  pass("Leaving Chat closes the SSE reader");
}
