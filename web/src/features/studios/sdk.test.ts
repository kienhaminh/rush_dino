import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// The SDK the store serves beside every revision (crates/agent).
const SDK = readFileSync(
  join(import.meta.dir, "../../../../crates/agent/src/studios/bridge.js"),
  "utf8",
);

type Studio = {
  actions: { handle: (name: string, fn: (input: unknown) => unknown) => void };
};

function load() {
  const posted: Record<string, unknown>[] = [];
  let listener: (event: { source: unknown; data: unknown }) => void = () => {};
  const parent = {
    postMessage: (message: Record<string, unknown>) => posted.push(message),
  };
  const window = {
    parent,
    addEventListener: (_: string, fn: typeof listener) => (listener = fn),
  } as unknown as { rushdino: { studio: Studio } };
  new Function("window", SDK)(window);
  return {
    studio: window.rushdino.studio,
    posted,
    fromHost: (data: unknown) => listener({ source: parent, data }),
    fromElsewhere: (data: unknown) => listener({ source: {}, data }),
  };
}

const settle = () => new Promise((done) => setTimeout(done, 0));

test("an action that arrives before its handler waits for it", async () => {
  const sdk = load();
  sdk.fromHost({
    rushdinoStudio: 1,
    event: "action",
    data: { callId: "c1", name: "addNote", input: { text: "hi" } },
  });
  await settle();
  expect(sdk.posted.some((m) => m.method === "actions.result")).toBe(false);
  sdk.studio.actions.handle("addNote", (input) => ({ got: input }));
  await settle();
  expect(sdk.posted.find((m) => m.method === "actions.result")).toMatchObject({
    params: { callId: "c1", ok: true, result: { got: { text: "hi" } } },
  });
});

test("events from anything but the host are ignored", async () => {
  const sdk = load();
  sdk.studio.actions.handle("addNote", () => 1);
  sdk.fromElsewhere({
    rushdinoStudio: 1,
    event: "action",
    data: { callId: "c1", name: "addNote", input: {} },
  });
  await settle();
  expect(sdk.posted.map((m) => m.method)).toEqual(["bridge.ready"]);
});
