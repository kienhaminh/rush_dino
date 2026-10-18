import { describe, expect, test } from "bun:test";
import {
  BridgeDocument,
  MAX_REQUEST_BYTES,
  parseBridgeRequest,
  permissionFor,
  reply,
  storageKeyProblem,
} from "./bridge";

const DOC = "doc0first";
const request = (
  id: number,
  method: string,
  params: unknown,
  doc: string = DOC,
) => ({
  rushdinoStudio: 1,
  id,
  doc,
  method,
  params,
});

describe("studio bridge requests", () => {
  test("accepts each v1 method with exact params", () => {
    for (const [method, params] of [
      ["bridge.ready", {}],
      ["bridge.closing", {}],
      ["storage.get", { key: "song" }],
      ["storage.set", { key: "song", value: { tempo: 120 } }],
      ["storage.set", { key: "song", value: null }],
      ["storage.list", {}],
      ["state.publish", { summary: { tracks: [] } }],
      ["agent.send", { text: "add a bass track" }],
      ["actions.result", { callId: "c1", ok: true, result: { id: 2 } }],
      ["actions.result", { callId: "c1", ok: false, error: "no name" }],
    ] as const) {
      expect(parseBridgeRequest(request(1, method, params), 0)).toEqual({
        id: 1,
        doc: DOC,
        method,
        params,
      } as never);
    }
  });

  test("refuses forged or malformed messages", () => {
    for (const value of [
      null,
      "storage.get",
      { ...request(1, "storage.get", { key: "a" }), extra: true },
      { ...request(1, "storage.get", { key: "a" }), rushdinoStudio: 2 },
      request(1, "studio.publish", {}),
      request(1, "storage.get", { key: "a", path: "../x" }),
      request(1, "storage.get", { key: 3 }),
      request(1, "storage.get", {}),
      request(1, "storage.set", { key: "a" }),
      request(1, "agent.send", { text: "" }),
      request(1, "agent.send", { text: "x".repeat(8001) }),
      request(1, "actions.result", { callId: "c", ok: "yes" }),
      request(1, "actions.result", { callId: "c", ok: false }),
      request(1.5, "storage.list", {}),
      request(1, "storage.list", []),
      request(1, "storage.list", {}, "short"),
      request(1, "storage.list", {}, "not/a-token"),
      { rushdinoStudio: 1, id: 1, method: "storage.list", params: {} },
    ]) {
      expect(parseBridgeRequest(value, 0)).toBeNull();
    }
  });

  test("ids only move forward", () => {
    expect(parseBridgeRequest(request(3, "storage.list", {}), 3)).toBeNull();
    expect(parseBridgeRequest(request(2, "storage.list", {}), 3)).toBeNull();
    expect(
      parseBridgeRequest(request(4, "storage.list", {}), 3),
    ).not.toBeNull();
  });

  test("oversized messages are dropped", () => {
    const big = "x".repeat(MAX_REQUEST_BYTES);
    expect(
      parseBridgeRequest(
        request(1, "storage.set", { key: "a", value: big }),
        0,
      ),
    ).toBeNull();
  });

  test("methods map to the permission they need", () => {
    expect(permissionFor("storage.set")).toBe("storage");
    expect(permissionFor("storage.list")).toBe("storage");
    expect(permissionFor("agent.send")).toBe("agent");
    expect(permissionFor("state.publish")).toBeNull();
    expect(permissionFor("bridge.ready")).toBeNull();
  });

  test("storage keys are one safe segment", () => {
    for (const key of ["song", "a.b_c-1", "x".repeat(128)])
      expect(storageKeyProblem(key)).toBeNull();
    for (const key of ["", ".hidden", "../escape", "a/b", "x".repeat(129)])
      expect(storageKeyProblem(key)).toContain("Storage key");
  });

  test("replies carry the request id and its document", () => {
    expect(reply(4, DOC, { ok: true, result: 1 })).toEqual({
      rushdinoStudio: 1,
      re: 4,
      doc: DOC,
      ok: true,
      result: 1,
    });
  });
});

describe("bridge document lifecycle", () => {
  const call = (id: string) => ({ id });

  test("calls wait for bridge.ready, then go to the document", () => {
    const frame = new BridgeDocument();
    expect(frame.offer(call("c1"))).toBe(false);
    const opened = frame.accept(request(1, "bridge.ready", {}));
    expect(opened?.lost).toEqual([]);
    expect(frame.open()).toEqual([call("c1")]);
    expect(frame.offer(call("c2"))).toBe(true);
    expect(frame.answer("c2")).toBe(true);
    expect(frame.answer("c2")).toBe(false);
  });

  test("a reloaded document restarts its ids and fails unanswered calls", () => {
    const frame = new BridgeDocument();
    frame.accept(request(1, "bridge.ready", {}));
    frame.open();
    frame.offer(call("c1"));
    expect(frame.accept(request(5, "storage.list", {}))).not.toBeNull();
    // The app navigated: its new SDK starts again at id 1.
    const reopened = frame.accept(request(1, "bridge.ready", {}, "doc0second"));
    expect(reopened?.lost).toEqual(["c1"]);
    expect(frame.ready).toBe(false);
    expect(frame.doc).toBe("doc0second");
    expect(frame.accept(request(6, "storage.list", {}))).toBeNull();
    expect(
      frame.accept(request(2, "storage.list", {}, "doc0second")),
    ).not.toBeNull();
    expect(frame.answer("c1")).toBe(false);
  });

  test("late completions belong to their own generation", () => {
    const frame = new BridgeDocument();
    frame.accept(request(1, "bridge.ready", {}));
    const sent = frame.generation;
    frame.accept(request(2, "storage.list", {}));
    expect(frame.isCurrent(sent)).toBe(true);
    // The session changed (or the frame reloaded) before the reply came back.
    frame.reset();
    expect(frame.isCurrent(sent)).toBe(false);
  });

  test("a session change drops queued calls and fails delivered ones", () => {
    const frame = new BridgeDocument();
    frame.offer(call("queued"));
    frame.accept(request(1, "bridge.ready", {}));
    frame.open();
    frame.offer(call("delivered"));
    frame.offer(call("later"));
    expect(frame.reset().sort()).toEqual(["delivered", "later"]);
    frame.offer(call("waiting"));
    expect(frame.clearQueue()).toEqual(["waiting"]);
    frame.accept(request(1, "bridge.ready", {}));
    expect(frame.open()).toEqual([]);
  });

  test("an unloading document holds new calls until the next one is ready", () => {
    const frame = new BridgeDocument();
    frame.accept(request(1, "bridge.ready", {}));
    frame.open();
    frame.offer(call("taken"));
    const before = frame.generation;
    // Another document cannot close this one.
    expect(
      frame.accept(request(2, "bridge.closing", {}, "doc0other")),
    ).toBeNull();
    const closing = frame.accept(request(2, "bridge.closing", {}));
    expect(closing?.lost).toEqual(["taken"]);
    expect(frame.isCurrent(before)).toBe(false);
    expect(frame.offer(call("during reload"))).toBe(false);
    // The old document's late requests no longer count.
    expect(frame.accept(request(3, "storage.list", {}))).toBeNull();
    frame.accept(request(1, "bridge.ready", {}, "doc0second"));
    expect(frame.open()).toEqual([call("during reload")]);
  });
});
