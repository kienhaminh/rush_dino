import assert from "node:assert/strict";

export async function smokeNestedTemplateInputs({
  evaluate,
  input,
  selectOption,
  click,
  wait,
  screenshot,
  send,
  projectId,
  graph,
  pass,
}) {
  const recipientSchema = {
    type: "object",
    title: "Recipient",
    properties: {
      name: { type: "string", title: "Name", minLength: 3 },
      quota: {
        type: "integer",
        title: "Quota",
        minimum: 0,
        maximum: 5,
        default: 0,
      },
      channels: {
        type: "array",
        title: "Channels",
        minItems: 1,
        maxItems: 2,
        default: ["Email"],
        items: { type: "string", enum: ["Email", "SMS"] },
      },
    },
    required: ["name", "quota", "channels"],
    additionalProperties: true,
  };
  const schema = {
    type: "object",
    properties: {
      delivery: {
        type: "object",
        title: "Delivery",
        properties: {
          campaign: {
            type: "string",
            title: "Campaign",
            minLength: 3,
            default: "Weekly digest",
          },
          enabled: { type: "boolean", title: "Enabled", default: false },
          recipients: {
            type: "array",
            title: "Recipients",
            minItems: 1,
            maxItems: 3,
            items: recipientSchema,
          },
          options: {
            type: "object",
            title: "Options",
            properties: {
              locale: { type: "string", title: "Locale", default: "en" },
              urgent: { type: "boolean", title: "Urgent", default: false },
            },
            required: ["locale", "urgent"],
            additionalProperties: false,
          },
          metadata: {
            type: "object",
            title: "Metadata",
            properties: {
              note: { type: "string", title: "Note", minLength: 3 },
            },
            required: ["note"],
            additionalProperties: false,
          },
        },
        required: ["campaign", "enabled", "recipients"],
        additionalProperties: false,
      },
      scope_approved: { type: "boolean", title: "Scope approved", const: true },
    },
    required: ["delivery", "scope_approved"],
    additionalProperties: true,
  };
  const savedInput = {
    savedContext: "Preserve root defaults",
    scope_approved: true,
    delivery: {
      campaign: "Saved campaign",
      enabled: false,
      recipients: [
        {
          name: "Ada",
          quota: 0,
          channels: ["Email"],
          savedNote: "Preserve nested defaults",
        },
        { name: "Bea", quota: 1, channels: ["SMS"] },
      ],
    },
  };
  const template = await evaluate(
    `(async()=>{const graph=${JSON.stringify(graph)};const inputSchema=${JSON.stringify(schema)};graph.inputSchema=inputSchema;graph.input=${JSON.stringify(savedInput)};const response=await fetch('/api/workflow-templates/commands',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({commandId:crypto.randomUUID(),projectId:${JSON.stringify(projectId)},action:'template_save',name:'Nested delivery template',expectedVersion:0,graph,inputSchema})});const result=await response.json();if(!response.ok)throw new Error(JSON.stringify(result));return result})()`,
  );
  assert.ok(template.templateId);
  await click("Graph templates");
  await wait(
    `document.querySelector('.workflow-template-list')?.textContent.includes('Nested delivery template')`,
    "nested template is listed",
  );
  await evaluate(
    `(()=>{const row=[...document.querySelectorAll('.workflow-template-row')].find(e=>e.textContent.includes('Nested delivery template'));row.querySelector('button').click()})()`,
  );
  const selector = (label) =>
    `:is(input,select,textarea,[role="combobox"])[aria-label=${JSON.stringify(label)}]`;
  const field = async (label, value) => input(selector(label), value);
  const value = async (label) =>
    evaluate(
      `(()=>{const field=document.querySelector(${JSON.stringify(selector(label))});return field?.getAttribute('role')==='combobox'?field.textContent.trim():field?.value})()`,
    );
  const p = "Delivery / Recipients";
  await wait(
    `!!document.querySelector(${JSON.stringify(selector(`${p} / Item 1 / Name`))})`,
    "nested recipient fields replace unsupported-input warning",
  );
  const confirmation = `[role=checkbox][aria-label="Scope approved"]`;
  assert.equal(
    await evaluate(
      `document.querySelector(${JSON.stringify(confirmation)})?.getAttribute('aria-checked')`,
    ),
    "false",
    "A const:true confirmation starts unchecked even when the saved input approved it",
  );
  assert.equal(await value("Delivery / Campaign"), "Saved campaign");
  assert.equal(await value("Delivery / Enabled"), "no");
  assert.equal(await value(`${p} / Item 1 / Quota`), "0");
  assert.equal(await value(`${p} / Item 2 / Name`), "Bea");
  assert.ok(
    await evaluate(
      `!document.querySelector('[role=dialog] pre')&&!document.querySelector('.workflow-template-unsupported')`,
    ),
    "Nested forms do not display schema dumps or unsupported warnings",
  );
  const beforeCount = await evaluate(
    `(async()=>{const r=await fetch('/api/workflows');return (await r.json()).items.length})()`,
  );
  await send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 480,
    deviceScaleFactor: 1,
    mobile: true,
  });
  const visibleFooter = `(()=>{const d=document.querySelector('[role=dialog]');const v=d?.querySelector('[data-slot=scroll-area-viewport]');const actions=[...d?.querySelectorAll('.workflow-template-footer button')??[]];const run=actions.find(e=>e.textContent.includes('Run template'));const close=[...d?.querySelectorAll('button')??[]].find(e=>e.textContent.trim()==='Close');const inside=e=>{const r=e?.getBoundingClientRect();return !!r&&r.top>=0&&r.bottom<=innerHeight&&r.left>=0&&r.right<=innerWidth};return !!v&&v.clientHeight>0&&inside(run)&&inside(close)&&document.documentElement.scrollWidth<=innerWidth&&v.scrollWidth<=v.clientWidth+1})()`;
  await wait(
    visibleFooter,
    "nested mobile form retains Run and Close without horizontal overflow",
  );
  await field(`${p} / Item 1 / Quota`, "-1");
  await click("Run template");
  await wait(
    `document.querySelector('.workflow-template-footer [role=alert]')?.textContent.includes('Quota')`,
    "nested numeric validation names the offending field",
  );
  assert.ok(
    await evaluate(visibleFooter),
    "Validation preserves fixed mobile actions",
  );
  assert.equal(
    await evaluate(
      `(async()=>{const r=await fetch('/api/workflows');return (await r.json()).items.length})()`,
    ),
    beforeCount,
    "Invalid nested data does not create a workflow",
  );
  await field(`${p} / Item 1 / Quota`, "2");
  await click(`Remove ${p} / Item 2`);
  assert.ok(
    await evaluate(
      `document.querySelector('button[aria-label=${JSON.stringify(`Remove ${p} / Item 1`)}]')?.disabled`,
    ),
    "Required minimum prevents removing the final recipient",
  );
  await click(`Add item to ${p}`);
  assert.equal(
    await value(`${p} / Item 2 / Quota`),
    "0",
    "New object item applies nested numeric default",
  );
  await field(`${p} / Item 2 / Name`, "Cy");
  await click("Run template");
  await wait(
    `(()=>{const t=document.querySelector('.workflow-template-footer [role=alert]')?.textContent??'';return t.includes('Item 2')&&t.includes('Name')})()`,
    "nested string validation identifies array item and field",
  );
  await field(`${p} / Item 2 / Name`, "Cyd");
  await click(`Add item to ${p} / Item 1 / Channels`);
  await selectOption(selector(`${p} / Item 1 / Channels / Item 2`), "SMS");
  assert.ok(
    await evaluate(
      `document.querySelector('button[aria-label=${JSON.stringify(`Add item to ${p} / Item 1 / Channels`)}]')?.disabled`,
    ),
    "Nested array maximum disables Add",
  );
  await click(`Remove ${p} / Item 1 / Channels / Item 1`);
  await click(`Add item to ${p}`);
  await field(`${p} / Item 3 / Name`, "Dex");
  assert.ok(
    await evaluate(
      `document.querySelector('button[aria-label=${JSON.stringify(`Add item to ${p}`)}]')?.disabled`,
    ),
    "Recipient maximum disables Add",
  );
  await click(`Remove ${p} / Item 2`);
  assert.equal(
    await value(`${p} / Item 2 / Name`),
    "Dex",
    "Removing a middle row retains the following item's values",
  );
  const accessibility = await send("Accessibility.getFullAXTree");
  assert.ok(
    accessibility.nodes.some(
      (node) =>
        node.role?.value === "checkbox" &&
        node.name?.value === "Include Delivery / Options",
    ),
    "Optional group keeps its full accessible path while showing a short label",
  );
  await click("Include Delivery / Options");
  assert.equal(await value("Delivery / Options / Locale"), "en");
  assert.equal(await value("Delivery / Options / Urgent"), "no");
  await field("Delivery / Options / Locale", "vi");
  await click("Include Delivery / Metadata");
  await click("Run template");
  await wait(
    `document.querySelector('.workflow-template-footer [role=alert]')?.textContent.includes('Note')`,
    "Included optional group enforces nested required fields",
  );
  await click("Include Delivery / Metadata");
  await evaluate(
    `(()=>{const v=document.querySelector('[role=dialog] [data-slot=scroll-area-viewport]');v.scrollTo({top:v.scrollHeight,behavior:'instant'})})()`,
  );
  await wait(visibleFooter, "Run remains visible at the end of nested form");
  await screenshot("workflow-nested-template-mobile");
  await click("Run template");
  await wait(
    `document.querySelector('.workflow-template-footer [role=alert]')?.textContent.includes('Scope approved')`,
    "Run requires the user to confirm the const:true field",
  );
  await click("Scope approved");
  assert.equal(
    await evaluate(
      `document.querySelector(${JSON.stringify(confirmation)})?.getAttribute('aria-checked')`,
    ),
    "true",
  );
  const oldHash = await evaluate("(location.pathname + location.search)");
  await click("Run template");
  await wait(
    `(location.pathname + location.search)!==${JSON.stringify(oldHash)}&&!document.querySelector('[role=dialog]')&&!!document.querySelector('.workflow-node')`,
    "nested template creates a new real workflow",
    30000,
  );
  const actual = await evaluate(
    `(async()=>{const id=decodeURIComponent((location.pathname + location.search).split('/').at(-1));const r=await fetch('/api/workflows/'+id);if(!r.ok)throw new Error(await r.text());return (await r.json()).graph.input})()`,
  );
  assert.deepEqual(
    actual,
    {
      savedContext: "Preserve root defaults",
      scope_approved: true,
      delivery: {
        campaign: "Saved campaign",
        enabled: false,
        recipients: [
          {
            name: "Ada",
            quota: 2,
            channels: ["SMS"],
            savedNote: "Preserve nested defaults",
          },
          { name: "Dex", quota: 0, channels: ["Email"] },
        ],
        options: { locale: "vi", urgent: false },
      },
    },
    "Real template run preserves nested types, array order, defaults and omits disabled optional groups",
  );
  await send("Emulation.clearDeviceMetricsOverride");
  pass(
    "Nested template groups and arrays validate, edit, and persist exact typed input with fixed mobile Run",
  );
}
