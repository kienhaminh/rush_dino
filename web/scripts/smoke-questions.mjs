import assert from "node:assert/strict";

export async function smokeQuestions({
  base,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
}) {
  await send("Page.navigate", { url: `${base}/chat` });
  await wait(
    `!!document.querySelector('textarea[aria-label="Message RushDino"]')`,
    "Main composer",
  );
  await input('textarea[aria-label="Message RushDino"]', "web-smoke-question");
  await click("Send message");
  await wait(
    `document.querySelectorAll('[data-slot="card"] [role="combobox"]').length === 2`,
    "question choices",
  );
  assert.equal(
    await evaluate(
      `document.querySelector('[data-slot="card"] form').checkValidity()`,
    ),
    false,
  );
  await click("Submit");
  assert.ok(
    await evaluate(`!!document.querySelector('[data-slot="card"] form')`),
  );
  await input(
    '[data-slot="card"] form input[name="note"]',
    "browser smoke answer",
  );
  const open = async (label) => {
    await evaluate(
      `document.getElementById([...document.querySelectorAll('[data-slot="card"] label')].find(n => n.textContent.replaceAll("*", "").trim() === ${JSON.stringify(label)}).htmlFor).click()`,
    );
    await wait(`!!document.querySelector('[role="option"]')`, "choice popup");
    await wait(
      `getComputedStyle(document.querySelector('[data-slot="select-content"]')).opacity === "1"`,
      "choice popup animation",
    );
  };
  const choose = async (label) => {
    assert.ok(
      await evaluate(
        `(() => { const option = [...document.querySelectorAll('[role="option"]')].find(n => n.textContent.trim() === ${JSON.stringify(label)}); option?.click(); return !!option; })()`,
      ),
    );
  };
  assert.equal(
    await evaluate(`!!document.querySelector('input[name="module"]')`),
    false,
    "Conditional field starts hidden",
  );
  await open("Answer");
  await screenshot("question-select-desktop");
  await choose("Create documentation in the workspace and report its location");
  await wait(
    `!!document.querySelector('input[name="module"]')`,
    "conditional required field",
  );
  assert.equal(
    await evaluate(
      `document.querySelector('[data-slot="card"] form').checkValidity()`,
    ),
    false,
  );
  await input('input[name="module"]', "hidden-module-not-sent-731");
  await evaluate(
    `[...document.querySelectorAll("label")].find(n => n.textContent.trim() === "Manual").click()`,
  );
  await input('input[name="count"]', "4");
  await input('input[name="due"]', "2026-10-10");
  await input('textarea[name="details"]', "Document decisions and vocabulary.");
  await evaluate(
    `[...document.querySelectorAll("label")].find(n => n.textContent.replaceAll("*", "").trim() === "Confirm scope").click()`,
  );
  await open("Topics");
  await choose("Architecture decisions");
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Escape",
    code: "Escape",
  });
  const values = await evaluate(
    `Object.fromEntries([['answer', new FormData(document.querySelector('[data-slot="card"] form')).get('answer')], ['topics', new FormData(document.querySelector('[data-slot="card"] form')).getAll('topics')]])`,
  );
  assert.equal(values.answer, "workspace");
  assert.deepEqual(values.topics.sort(), ["adr", "glossary"]);
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await open("Answer");
  await screenshot("question-select-mobile");
  assert.ok(
    await evaluate(
      `[...document.querySelectorAll('[role="option"]')].every(n => n.scrollWidth <= n.clientWidth)`,
    ),
    "Long choices wrap without clipping",
  );
  assert.ok(
    await evaluate(
      `(() => { const r = document.querySelector('[role="listbox"]').getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth; })()`,
    ),
  );
  await choose("Review the existing documentation first");
  await wait(
    `!document.querySelector('input[name="module"]')`,
    "hidden field removed after scope change",
  );
  await evaluate(
    `(() => { const original = window.fetch; window.fetch = async (...args) => { if (String(args[0]).includes('/api/input-requests/') && args[1]?.method === 'POST') { window.formSubmittedValues = JSON.parse(args[1].body).values; window.fetch = original; return new Response(JSON.stringify({error: 'Temporary form submission failure'}), {status: 503, headers: {'Content-Type': 'application/json'}}); } return original(...args); }; })()`,
  );
  await click("Submit");
  await wait(
    `document.querySelector('[data-slot="card"] form').textContent.includes('Temporary form submission failure')`,
    "submission failure",
  );
  assert.equal(
    await evaluate(`document.querySelector('input[name="note"]').value`),
    "browser smoke answer",
    "Retry retains answers",
  );
  await wait(
    `[...document.querySelectorAll('[data-slot="select-content"]')].every(node => !node.checkVisibility() || node.hasAttribute('data-closed'))`,
    "choice popup closed",
  );
  await evaluate(
    `document.querySelector('[data-slot="card"] button[type="submit"]').scrollIntoView({block: 'center'})`,
  );
  const submitted = await evaluate("window.formSubmittedValues");
  assert.equal(
    submitted.enabled,
    false,
    "Legacy boolean false remains a valid required answer",
  );
  assert.equal(submitted.confirmed, true);
  assert.equal(submitted.count, 4);
  assert.equal(submitted.due, "2026-10-10");
  assert.ok(!Object.hasOwn(submitted, "module"));
  await screenshot("question-form-retry-mobile");
  await click("Submit");
  await wait(
    `!!document.querySelector('[aria-label="Main conversation"]')?.textContent.includes('Smoke answer received.')`,
    "question resumed run",
  );
  const reply = await evaluate(
    `document.querySelector('[aria-label="Main conversation"]').textContent`,
  );
  assert.ok(
    reply.includes("review") &&
      reply.includes("glossary") &&
      reply.includes("adr") &&
      reply.includes("browser smoke answer"),
    "Selected values reach the resumed agent",
  );
  assert.ok(
    reply.includes("manual") &&
      reply.includes("2026-10-10") &&
      reply.includes("Document decisions and vocabulary."),
  );
  assert.ok(
    !reply.includes("hidden-module-not-sent-731"),
    "Hidden answers are excluded from agent result",
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1180,
    height: 780,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await input(
    'textarea[aria-label="Message RushDino"]',
    "web-smoke-question-cancel",
  );
  await click("Send message");
  await wait(
    `!!document.querySelector('[data-slot="card"] form')`,
    "second form",
  );
  await click("Cancel");
  await wait(
    `!document.querySelector('[data-slot="card"] form') && document.querySelector('[aria-label="Main conversation"]').textContent.includes('cancelled')`,
    "cancelled form resumes run",
  );
  pass(
    "Versioned forms render typed fields, sections and conditions; retry retains answers, hidden data is omitted, and submit/cancel resume the real run",
  );
}
