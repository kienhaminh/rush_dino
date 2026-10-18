import { describe, expect, test } from "bun:test";
import {
  MAX_PROJECT_FILE_BYTES,
  BridgeDocument,
  MAX_REQUEST_BYTES,
  parseBridgeRequest,
  missingPermission,
  projectFilePathProblem,
  reply,
  serveRequest,
  storageKeyProblem,
} from "./bridge";

const request = (id: number, method: string, params: unknown) => ({
  rushdinoStudio: 1,
  id,
  method,
  params,
});

describe("studio bridge requests", () => {
  test("accepts each v1 method with exact params", () => {
    for (const [method, params] of [
      ["bridge.ready", {}],
      ["storage.get", { key: "song" }],
      ["storage.set", { key: "song", value: { tempo: 120 } }],
      ["storage.set", { key: "song", value: null }],
      ["storage.list", {}],
      ["state.publish", { summary: { tracks: [] } }],
      ["agent.send", { text: "add a bass track" }],
      ["files.list", {}],
      ["files.read", { path: "notes/set-list.md" }],
      ["files.write", { path: "notes/set-list.md", content: "# Set" }],
      [
        "files.write",
        { path: "a.md", content: "", baseDigest: "a".repeat(64) },
      ],
      ["actions.result", { callId: "c1", ok: true, result: { id: 2 } }],
      ["actions.result", { callId: "c1", ok: false, error: "no name" }],
    ] as const) {
      expect(parseBridgeRequest(request(1, method, params), 0)).toEqual({
        id: 1,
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
      request(1, "files.read", {}),
      request(1, "files.read", { path: 3 }),
      request(1, "files.write", { path: "a.md" }),
      request(1, "files.write", { path: "a.md", content: 1 }),
      request(1, "files.write", { path: "a.md", content: "", baseDigest: "x" }),
      request(1, "files.list", { path: "a" }),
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

  test("oversized requests get a refusal instead of silence", () => {
    const big = "x".repeat(MAX_REQUEST_BYTES);
    expect(
      parseBridgeRequest(
        request(1, "storage.set", { key: "a", value: big }),
        0,
      ),
    ).toEqual({ id: 1, refused: expect.stringContaining("at most") });
    expect(
      parseBridgeRequest(
        request(2, "files.write", {
          path: "a.md",
          content: "é".repeat(MAX_PROJECT_FILE_BYTES / 2 + 1),
        }),
        1,
      ),
    ).toEqual({ id: 2, refused: expect.stringContaining("Project file") });
  });

  test("content that cannot be encoded is refused with a reply", () => {
    expect(
      parseBridgeRequest(
        request(1, "files.write", { path: "a.md", content: "half \ud800" }),
        0,
      ),
    ).toEqual({ id: 1, refused: expect.stringContaining("lone surrogate") });
    expect(
      parseBridgeRequest(
        request(2, "files.write", { path: "a.md", content: "pair \u{1f3b5}" }),
        1,
      ),
    ).toMatchObject({ id: 2, method: "files.write" });
    expect(
      parseBridgeRequest(request(3, "storage.set", { key: "a", value: 1n }), 2),
    ).toEqual({ id: 3, refused: expect.stringContaining("JSON") });
  });

  test("a 1 MiB file write fits however JSON escapes it", () => {
    const content = "\n".repeat(MAX_PROJECT_FILE_BYTES);
    expect(
      parseBridgeRequest(
        request(1, "files.write", { path: "a.md", content }),
        0,
      ),
    ).toEqual({
      id: 1,
      method: "files.write",
      params: { path: "a.md", content },
    });
  });

  test("methods need their permission", () => {
    const none = { network: [] };
    expect(missingPermission("storage.set", none)).toBe("storage");
    expect(missingPermission("storage.list", { ...none, storage: true })).toBe(
      null,
    );
    expect(missingPermission("agent.send", none)).toBe("agent");
    expect(missingPermission("state.publish", none)).toBeNull();
    expect(missingPermission("bridge.ready", none)).toBeNull();
    expect(missingPermission("files.list", none)).toBe("projectFiles");
    const read = { ...none, projectFiles: "read" as const };
    expect(missingPermission("files.read", read)).toBeNull();
    expect(missingPermission("files.list", read)).toBeNull();
    expect(missingPermission("files.write", read)).toBe(
      "projectFiles readwrite",
    );
    expect(
      missingPermission("files.write", {
        ...none,
        projectFiles: "readwrite",
      }),
    ).toBeNull();
  });

  test("project file paths stay relative", () => {
    for (const path of ["a.md", "notes/set-list.md", "specs/x.draft.md"])
      expect(projectFilePathProblem(path)).toBeNull();
    for (const path of [
      "",
      "/etc/hosts",
      "../x",
      "a/../../x",
      "a//b",
      "x".repeat(1025),
    ])
      expect(projectFilePathProblem(path)).toContain("Project file path");
  });

  test("storage keys are one safe segment", () => {
    for (const key of ["song", "a.b_c-1", "x".repeat(128)])
      expect(storageKeyProblem(key)).toBeNull();
    for (const key of ["", ".hidden", "../escape", "a/b", "x".repeat(129)])
      expect(storageKeyProblem(key)).toContain("Storage key");
  });

  test("replies carry the request id", () => {
    expect(reply(4, { ok: true, result: 1 })).toEqual({
      rushdinoStudio: 1,
      re: 4,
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
    const reopened = frame.accept(request(1, "bridge.ready", {}));
    expect(reopened?.lost).toEqual(["c1"]);
    expect(frame.ready).toBe(false);
    expect(frame.accept(request(2, "storage.list", {}))).not.toBeNull();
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

  test("a files.read pending across a Project switch never answers the new frame", () => {
    const frame = new BridgeDocument();
    frame.accept(request(1, "bridge.ready", {}));
    const pending = frame.accept(
      request(2, "files.read", { path: "notes/a.md" }),
    );
    expect(pending?.request).toMatchObject({ id: 2, method: "files.read" });
    const inProjectA = frame.generation;
    // Switching Project opens a new session: the hook resets, and the new
    // frame's SDK starts again and reuses id 2.
    frame.reset();
    frame.accept(request(1, "bridge.ready", {}));
    const fresh = frame.accept(
      request(2, "files.read", { path: "notes/a.md" }),
    );
    expect(fresh?.request.id).toBe(2);
    expect(frame.isCurrent(inProjectA)).toBe(false);
    expect(frame.isCurrent(frame.generation)).toBe(true);
  });

  test("an oversized request in a document still gets its id", () => {
    const frame = new BridgeDocument();
    frame.accept(request(1, "bridge.ready", {}));
    const big = frame.accept(
      request(2, "files.write", {
        path: "a.md",
        content: "x".repeat(MAX_PROJECT_FILE_BYTES + 1),
      }),
    );
    expect(big?.request).toEqual({
      id: 2,
      refused: expect.stringContaining("Project file"),
    });
    expect(frame.accept(request(2, "storage.list", {}))).toBeNull();
  });

  test("a session change drops queued calls and fails delivered ones", () => {
    const frame = new BridgeDocument();
    frame.offer(call("queued"));
    frame.accept(request(1, "bridge.ready", {}));
    frame.open();
    frame.offer(call("delivered"));
    frame.offer(call("later"));
    expect(frame.reset().sort()).toEqual(["delivered", "later"]);
    frame.clearQueue();
    frame.accept(request(1, "bridge.ready", {}));
    expect(frame.open()).toEqual([]);
  });

  test("a late reply from the old Project never reaches the new frame", async () => {
    const frame = new BridgeDocument();
    const posted: unknown[] = [];
    const hooks = {
      post: (message: unknown) => posted.push(message),
      onLost: () => {},
      onError: () => {},
    };
    let finishRead: (value: unknown) => void = () => {};
    const slowRead = () =>
      new Promise((resolve) => {
        finishRead = resolve;
      });
    serveRequest(
      frame,
      request(1, "bridge.ready", {}),
      async () => ({}),
      hooks,
    );
    const pending = serveRequest(
      frame,
      request(2, "files.read", { path: "a.md" }),
      slowRead,
      hooks,
    );
    // Project B: the hook resets the document and the new frame starts over.
    frame.reset();
    await serveRequest(
      frame,
      request(1, "bridge.ready", {}),
      async () => ({}),
      hooks,
    );
    posted.length = 0;
    finishRead({ path: "a.md", content: "from Project A" });
    await pending;
    expect(posted).toEqual([]);
    await serveRequest(
      frame,
      request(2, "files.read", { path: "a.md" }),
      async () => ({ content: "from Project B" }),
      hooks,
    );
    expect(posted).toEqual([
      reply(2, { ok: true, result: { content: "from Project B" } }),
    ]);
  });

  test("refusals and failures are replied to and reported", async () => {
    const frame = new BridgeDocument();
    const posted: unknown[] = [];
    const errors: string[] = [];
    const serve = (value: unknown, handle = async () => ({})) =>
      serveRequest(frame, value, handle, {
        post: (m) => posted.push(m),
        onLost: () => {},
        onError: (e) => errors.push(e),
      });
    await serve(request(1, "bridge.ready", {}));
    await serve(
      request(2, "files.write", {
        path: "a.md",
        content: "x".repeat(MAX_PROJECT_FILE_BYTES + 1),
      }),
    );
    await serve(request(3, "files.list", {}), async () => {
      throw new Error("no Project");
    });
    expect(posted.slice(1)).toEqual([
      reply(2, { ok: false, error: errors[0] }),
      reply(3, { ok: false, error: "no Project" }),
    ]);
    expect(errors[0]).toContain("Project file");
    expect(serve({ hello: 1 })).toBeNull();
  });

  test("a second bridge.ready reports the calls the old document lost", async () => {
    const frame = new BridgeDocument();
    const lost: string[][] = [];
    const hooks = {
      post: () => {},
      onLost: (ids: string[]) => lost.push(ids),
      onError: () => {},
    };
    await serveRequest(
      frame,
      request(1, "bridge.ready", {}),
      async () => ({}),
      hooks,
    );
    frame.open();
    frame.offer({ id: "call-1" });
    frame.offer({ id: "call-2" });
    await serveRequest(
      frame,
      request(1, "bridge.ready", {}),
      async () => ({}),
      hooks,
    );
    expect(lost).toEqual([[], ["call-1", "call-2"]]);
  });
});
