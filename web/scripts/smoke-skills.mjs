import assert from "node:assert/strict";

export async function smokeSkills({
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
  await wait("!!document.querySelector('textarea')", "chat composer");
  // Exercise a stale server response without replacing the real admission/provider path.
  await evaluate(`(() => {
    window.__skillMenuOriginalFetch = window.fetch;
    window.fetch = (...args) => String(args[0]).includes('/api/skill-catalog')
      ? Promise.resolve(new Response('{}', { status: 404, headers: { 'Content-Type': 'application/json' } }))
      : window.__skillMenuOriginalFetch(...args);
  })()`);
  await click("Choose skills");
  await wait(
    "document.querySelector('[role=alert]')?.textContent.includes('Couldn’t load skills')",
    "friendly catalog error",
  );
  assert.equal(
    await evaluate(
      "document.querySelector('[role=alert]')?.textContent.includes('404')",
    ),
    false,
  );
  await screenshot("chat-skill-menu-error");
  await evaluate(
    "(() => { window.fetch = window.__skillMenuOriginalFetch; delete window.__skillMenuOriginalFetch; })()",
  );
  await click("Retry");
  await wait(
    "!!document.querySelector('[cmdk-item]')",
    "retry restores the live skill menu",
  );
  assert.equal(
    await evaluate(
      "document.querySelector('[cmdk-item]').getBoundingClientRect().height <= 40",
    ),
    true,
    "Skill names and descriptions share a compact single row",
  );
  assert.equal(
    await evaluate(
      `(() => { const menu = document.querySelector('[data-slot=popover-content]').getBoundingClientRect(); const composer = document.querySelector('.chat-composer > [data-slot=input-group]').getBoundingClientRect(); return Math.abs(menu.width - composer.width) < 2 && Math.abs(menu.left - composer.left) < 2; })()`,
    ),
    true,
    "Slash menu matches composer width and left edge",
  );
  await screenshot("chat-skill-menu");
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await wait("!document.querySelector('[cmdk-list]')", "close recovered menu");
  pass("Catalog errors stay concise and Retry restores live skills");
  await input("textarea", "https://example.com/docs/skills");
  assert.equal(
    await evaluate("!!document.querySelector('[cmdk-list]')"),
    false,
    "URL slashes do not open the command menu",
  );
  await input("textarea", "");
  const name = "web-smoke-live-skill";
  const save = async (version) => {
    const body = {
      name,
      description: `Browser skill version ${version}`,
      instructions:
        version === 1
          ? "skill-evidence-version-one-824"
          : "skill-evidence-version-two-931",
    };
    await evaluate(
      `(async()=>{const r=await fetch('/api/skills',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(${JSON.stringify(body)})});if(!r.ok)throw new Error(await r.text())})()`,
    );
  };
  await save(1);
  // Continue after the UI's initial conversation has already been created.
  await click("Choose skills");
  await wait("!!document.querySelector('[cmdk-list]')", "live skill picker");
  await input("textarea", "Please use /" + name);
  await wait(
    `document.body.innerText.includes('Browser skill version 1')`,
    "newly installed skill",
  );
  assert.equal(
    await evaluate("document.querySelector('textarea').value"),
    "Please use /" + name,
    "Slash query remains in the composer",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "ArrowDown",
    code: "ArrowDown",
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Enter",
    code: "Enter",
  });
  await wait(
    `!!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "selected skill chip",
  );
  await wait(
    "document.activeElement?.tagName === 'TEXTAREA' && document.querySelector('textarea').value === 'Please use ' && !document.querySelector('[cmdk-list]')",
    "selection consumes only the slash query and preserves surrounding message text",
  );
  await screenshot("chat-selected-skill");
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await wait(
    "!document.querySelector('[cmdk-list]')",
    "finish choosing skills",
  );
  await input("textarea", "web-smoke-selected-skill-first");
  await wait(
    `document.querySelector('textarea')?.value === 'web-smoke-selected-skill-first' && !!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "draft and selected skill are ready before navigation",
  );
  await evaluate(
    `(() => { history.pushState(null, "", '/settings'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `!!document.querySelector('.settings-page')`,
    "navigate away from the composer",
  );
  await evaluate(
    `(() => { history.pushState(null, "", '/chat'); window.dispatchEvent(new PopStateEvent("popstate")); })()`,
  );
  await wait(
    `document.querySelector('textarea')?.value === 'web-smoke-selected-skill-first' && !!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "draft and selected skill survive route navigation",
  );
  await send("Page.reload");
  await wait(
    `document.querySelector('textarea')?.value === 'web-smoke-selected-skill-first' && !!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "draft and selected skill survive reload",
  );
  await screenshot("chat-skill-composer");
  await click("Send message");
  await wait(
    "document.querySelector('#cscroll')?.textContent.includes('Selected skill context: v1')",
    "server injects selected skill content",
  );
  await wait(
    `!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "successful submit clears selection",
  );
  pass(
    "New skill appears without restart; keyboard selection reaches real model context",
  );

  await save(2);
  await evaluate("document.querySelector('textarea').focus()");
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "/",
    code: "Slash",
  });
  await wait(
    "!!document.querySelector('[cmdk-list]')",
    "slash opens skill picker",
  );
  await input("textarea", "/" + name);
  await wait(
    "document.body.innerText.includes('Browser skill version 2')",
    "edited skill refreshes",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await wait("!document.querySelector('[cmdk-list]')", "escape closes picker");
  await click("Choose skills");
  await input("textarea", "/" + name);
  await wait(
    `document.activeElement?.tagName === 'TEXTAREA' && !!document.querySelector('[cmdk-item][data-value="${name}"]')?.checkVisibility()`,
    "second picker is ready for keyboard selection",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "ArrowDown",
    code: "ArrowDown",
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Enter",
    code: "Enter",
  });
  await wait(
    `!!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "second selection",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await wait(
    "!document.querySelector('[cmdk-list]')",
    "finish second selection",
  );
  await evaluate(
    `(async()=>{const r=await fetch('/api/skills/${name}',{method:'DELETE'});if(!r.ok)throw new Error(await r.text())})()`,
  );
  await input("textarea", "web-smoke-selected-skill-retry");
  await click("Send message");
  await wait(
    `!![...document.querySelectorAll('[role="alert"]')].find(node=>node.textContent.includes(${JSON.stringify(name)}) && node.textContent.includes('not found'))`,
    "missing skill admission error",
  );
  assert.equal(
    await evaluate(
      `!!document.querySelector('[role="article"][aria-label="You: web-smoke-selected-skill-retry"]')`,
    ),
    true,
    "Failed admission keeps the outgoing message visible",
  );
  assert.equal(
    await evaluate("document.querySelector('textarea').value"),
    "",
    "The outgoing message no longer occupies the composer",
  );
  await save(2);
  const failedSendOrigin = await evaluate("performance.timeOrigin");
  await send("Page.reload");
  await wait(
    `performance.timeOrigin!==${failedSendOrigin} && !!document.querySelector('textarea') && !![...document.querySelectorAll('[role="alert"]')].find(node=>node.textContent.includes(${JSON.stringify(name)}) && node.textContent.includes('not found')) && !!document.querySelector('[role="article"][aria-label="You: web-smoke-selected-skill-retry"]')`,
    "failed send and its message survive reload",
  );
  await click("Retry");
  await wait(
    "document.querySelector('#cscroll')?.textContent.includes('Selected skill context: v2')",
    "retry loads latest skill",
  );
  pass(
    "Edited skill refreshes; failed admission retains the message and selected skill for Retry after reload",
  );
  await click("Choose skills");
  await input("textarea", "/" + name);
  await wait(
    `document.activeElement?.tagName === 'TEXTAREA' && !!document.querySelector('[cmdk-item][data-value="${name}"]')?.checkVisibility()`,
    "mobile picker is ready for keyboard selection",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "ArrowDown",
    code: "ArrowDown",
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Enter",
    code: "Enter",
  });
  await wait(
    `!!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "chip before removal",
  );
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await wait(
    "!document.querySelector('[cmdk-list]')",
    "finish mobile selection",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await wait(
    "!document.querySelector('[aria-label=\"Close runtime status\"]')?.checkVisibility() && !document.querySelector('.runtime-status')",
    "mobile inspector has finished closing",
  );
  assert.equal(
    await evaluate("document.documentElement.scrollWidth <= innerWidth"),
    true,
    "Skill composer fits mobile viewport",
  );
  await screenshot("chat-selected-skill-mobile");
  await click(`Remove skill ${name}`);
  await wait(
    `!document.querySelector('[aria-label="Remove skill ${name}"]')`,
    "remove selected skill",
  );
  await click("Choose skills");
  await input("textarea", "/");
  await wait("!!document.querySelector('[cmdk-item]')", "mobile skill menu");
  await wait(
    `(() => { const popup = document.querySelector('[data-slot=popover-content]'); const r = popup.getBoundingClientRect(); return !popup.getAnimations().some(a => a.playState === 'running') && r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight; })()`,
    "mobile picker positioning and opening animation",
  );
  assert.equal(
    await evaluate(
      `(() => { const r = document.querySelector('[data-slot=popover-content]').getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight; })()`,
    ),
    true,
    "Skill menu fits the mobile viewport",
  );
  await screenshot("chat-skill-menu-mobile");
  pass(
    "Selected skill chip fits mobile and can be removed; menu stays in viewport",
  );
}
