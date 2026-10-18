import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// The SDK the store serves beside every revision (crates/agent).
const SDK = readFileSync(
  join(import.meta.dir, "../../../../crates/agent/src/studios/bridge.js"),
  "utf8",
);

type Studio = {
  ready: () => Promise<unknown>;
  storage: { get: (key: string) => Promise<unknown> };
  actions: { handle: (name: string, fn: (input: unknown) => unknown) => void };
};

type Listener = (event: Record<string, unknown>) => void;

function load() {
  const posted: Record<string, unknown>[] = [];
  const listeners = new Map<string, Listener>();
  const timers: (() => void)[] = [];
  const parent = {
    postMessage: (message: Record<string, unknown>) => posted.push(message),
  };
  const window = {
    parent,
    addEventListener: (type: string, fn: Listener) => listeners.set(type, fn),
  } as unknown as { rushdino: { studio: Studio } };
  // Timers run only when the test says so.
  const setTimeout = (fn: () => void) => timers.push(fn);
  new Function("window", "setTimeout", SDK)(window, setTimeout);
  const doc = posted[0].doc as string;
  const message = (data: unknown, source: unknown = parent) =>
    listeners.get("message")?.({ source, data });
  return {
    studio: window.rushdino.studio,
    posted,
    doc,
    fromHost: (data: Record<string, unknown>) => message({ doc, ...data }),
    fromElsewhere: (data: Record<string, unknown>) =>
      message({ doc, ...data }, {}),
    raw: (data: unknown) => message(data),
    fire: (type: string, event: Record<string, unknown> = {}) =>
      listeners.get(type)?.(event),
    runTimers: () => timers.splice(0).forEach((fn) => fn()),
    results: () => posted.filter((m) => m.method === "actions.result"),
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
  expect(sdk.results()).toHaveLength(0);
  sdk.studio.actions.handle("addNote", (input) => ({ got: input }));
  await settle();
  expect(sdk.results()).toEqual([
    expect.objectContaining({
      params: { callId: "c1", ok: true, result: { got: { text: "hi" } } },
    }),
  ]);
  sdk.runTimers();
  await settle();
  expect(sdk.results()).toHaveLength(1);
});

test("an action whose handler never comes fails once after the wait", async () => {
  const sdk = load();
  sdk.fromHost({
    rushdinoStudio: 1,
    event: "action",
    data: { callId: "c1", name: "missing", input: {} },
  });
  await settle();
  expect(sdk.results()).toHaveLength(0);
  sdk.runTimers();
  await settle();
  expect(sdk.results()).toEqual([
    expect.objectContaining({
      params: {
        callId: "c1",
        ok: false,
        error: "no handler for action missing",
      },
    }),
  ]);
  sdk.studio.actions.handle("missing", () => 1);
  sdk.runTimers();
  await settle();
  expect(sdk.results()).toHaveLength(1);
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

test("replies and events for another document are ignored", async () => {
  const sdk = load();
  expect(sdk.doc).toMatch(/^[0-9a-f]{32}$/);
  const value = sdk.studio.storage.get("new-key");
  const id = sdk.posted.at(-1)?.id;
  let settled: unknown = "pending";
  void value.then((result) => (settled = result));
  sdk.raw({
    rushdinoStudio: 1,
    re: id,
    doc: "earlier0doc",
    ok: true,
    result: "old",
  });
  sdk.studio.actions.handle("addNote", () => 1);
  sdk.raw({
    rushdinoStudio: 1,
    event: "action",
    doc: "earlier0doc",
    data: { callId: "c1", name: "addNote", input: {} },
  });
  await settle();
  expect(settled).toBe("pending");
  expect(sdk.results()).toHaveLength(0);
  sdk.fromHost({ rushdinoStudio: 1, re: id, ok: true, result: "new" });
  await settle();
  expect(settled).toBe("new");
});

test("an unloading document says so, and a restored one opens again", () => {
  const sdk = load();
  sdk.fire("pagehide");
  expect(sdk.posted.at(-1)).toMatchObject({
    method: "bridge.closing",
    doc: sdk.doc,
    params: {},
  });
  sdk.fire("pageshow", { persisted: true });
  expect(sdk.posted.at(-1)).toMatchObject({ method: "bridge.ready" });
});
