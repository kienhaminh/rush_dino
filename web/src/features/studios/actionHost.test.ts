import { expect, test } from "bun:test";
import { hostActions } from "./actionHost";
import type { StudioActionCall } from "./api";

function fakes(calls: StudioActionCall[][] = []) {
  const polls: string[] = [];
  const closes: { host: string; keepalive: boolean }[] = [];
  const listeners = new Map<string, () => void>();
  const timers: (() => void)[] = [];
  let next = 0;
  const api = {
    pendingActions: async (_id: string, _c: string, host: string) => {
      polls.push(host);
      return { calls: calls.shift() ?? [] };
    },
    closeActions: async (
      _id: string,
      _c: string,
      host: string,
      keepalive = false,
    ) => {
      closes.push({ host, keepalive });
    },
  };
  const page = {
    addEventListener: (type: string, fn: () => void) => listeners.set(type, fn),
    removeEventListener: (type: string) => listeners.delete(type),
    setTimeout: (fn: () => void) => timers.push(fn),
    clearTimeout: () => {},
  } as never;
  return {
    api,
    page,
    polls,
    closes,
    listeners,
    fire: (type: string) => listeners.get(type)?.(),
    tick: () => timers.splice(0).forEach((fn) => fn()),
    hostId: () => `host${++next}`,
  };
}

const settle = () => new Promise((done) => setTimeout(done, 0));

test("the page polls as its own host and delivers calls", async () => {
  const f = fakes([[{ id: "c1", name: "addNote", input: {} }]]);
  const delivered: string[] = [];
  const stop = hostActions({
    studioId: "s",
    conversationId: "conv",
    deliver: (call) => delivered.push(call.id),
    api: f.api,
    page: f.page,
    hostId: f.hostId,
  });
  await settle();
  f.tick();
  await settle();
  expect(f.polls).toEqual(["host1", "host1"]);
  expect(delivered).toEqual(["c1"]);
  stop();
});

test("unmounting or switching the session closes this page's hold", async () => {
  const f = fakes();
  const stop = hostActions({
    studioId: "s",
    conversationId: "conv",
    deliver: () => {},
    api: f.api,
    page: f.page,
    hostId: f.hostId,
  });
  await settle();
  stop();
  await settle();
  expect(f.closes).toEqual([{ host: "host1", keepalive: false }]);
  expect(f.listeners.size).toBe(0);
  f.tick();
  await settle();
  expect(f.polls).toEqual(["host1"]);
});

test("a hidden page closes with keepalive and resumes as a new host", async () => {
  const f = fakes();
  let released = 0;
  const stop = hostActions({
    studioId: "s",
    conversationId: "conv",
    deliver: () => {},
    onRelease: () => (released += 1),
    api: f.api,
    page: f.page,
    hostId: f.hostId,
  });
  await settle();
  f.fire("pagehide");
  await settle();
  expect(f.closes).toEqual([{ host: "host1", keepalive: true }]);
  expect(released).toBe(1);
  f.tick();
  await settle();
  expect(f.polls).toEqual(["host1"]);
  f.fire("pageshow");
  await settle();
  expect(f.polls).toEqual(["host1", "host2"]);
  stop();
  await settle();
  expect(f.closes.at(-1)).toEqual({ host: "host2", keepalive: false });
  expect(released).toBe(2);
});
