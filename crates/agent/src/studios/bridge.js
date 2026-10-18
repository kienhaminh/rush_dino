// RushDino Studio bridge v1 (ADR 0035). Served at `rushdino-bridge.js` beside
// every Studio revision; load it with <script src="rushdino-bridge.js">.
(() => {
  "use strict";
  const PROTOCOL = 1;
  const pending = new Map();
  const handlers = new Map();
  const listeners = new Set();
  // Calls that arrived before the app registered their handler.
  const early = new Map();
  const HANDLER_WAIT_MS = 10000;
  // Names this document, so replies meant for an earlier one are ignored.
  const doc = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
  let next = 0;
  // The id of the `bridge.ready` that opened this document now, or null
  // while it is hidden. The host stamps each action with the opening it
  // was sent under; actions from an earlier opening were already failed.
  let opened = null;

  function post(method, params) {
    const id = ++next;
    window.parent.postMessage(
      { rushdinoStudio: PROTOCOL, id, doc, method, params: params ?? {} },
      "*",
    );
    return id;
  }

  function request(method, params) {
    return new Promise((resolve, reject) => {
      pending.set(post(method, params), { resolve, reject });
    });
  }

  function live(call) {
    return (
      opened !== null && (call.opened === undefined || call.opened === opened)
    );
  }

  function receiveAction(call) {
    if (!live(call)) return;
    if (handlers.has(call.name)) return void runAction(call);
    const waiting = early.get(call.name) ?? [];
    waiting.push(call);
    early.set(call.name, waiting);
    setTimeout(() => {
      const still = early.get(call.name);
      if (!still || !still.includes(call)) return;
      still.splice(still.indexOf(call), 1);
      void runAction(call);
    }, HANDLER_WAIT_MS);
  }

  async function runAction(call) {
    const handler = handlers.get(call.name);
    try {
      if (!handler) throw new Error(`no handler for action ${call.name}`);
      const result = await handler(call.input);
      if (!live(call)) return;
      await request("actions.result", {
        callId: call.callId,
        ok: true,
        result: result === undefined ? null : result,
      });
    } catch (error) {
      if (!live(call)) return;
      await request("actions.result", {
        callId: call.callId,
        ok: false,
        error: String((error && error.message) || error),
      }).catch(() => {});
    }
  }

  window.addEventListener("message", (event) => {
    if (event.source !== window.parent) return;
    const message = event.data;
    if (!message || message.rushdinoStudio !== PROTOCOL || message.doc !== doc)
      return;
    if (typeof message.re === "number") {
      const waiter = pending.get(message.re);
      if (!waiter) return;
      pending.delete(message.re);
      if (message.ok) waiter.resolve(message.result);
      else waiter.reject(new Error(String(message.error)));
    } else if (message.event === "action") {
      receiveAction(message.data);
    } else if (message.event === "agent.message") {
      for (const listener of listeners) listener(message.data);
    }
  });

  const open = () => {
    const opening = new Promise((resolve, reject) => {
      opened = post("bridge.ready");
      pending.set(opened, { resolve, reject });
    });
    opening.catch(() => {});
    return opening;
  };
  let ready = open();
  // Hidden, the document stops taking actions: the host fails the ones it
  // took and holds new ones, and requests sent before hiding fail here.
  // Requests sent while hiding (from the app's own pagehide) still go
  // through. Shown again from the back/forward cache, it opens again.
  window.addEventListener("pagehide", () => {
    opened = null;
    post("bridge.closing");
    early.clear();
    for (const [id, waiter] of pending) {
      pending.delete(id);
      waiter.reject(new Error("The Studio was hidden before the host answered."));
    }
  });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) ready = open();
  });

  window.rushdino = Object.freeze({
    studio: Object.freeze({
      /** Resolves with {studio, revision, permissions, actions, projectId}. */
      ready: () => ready,
      storage: Object.freeze({
        get: (key) => request("storage.get", { key }),
        /** `null` or `undefined` removes the key. */
        set: (key, value) =>
          request("storage.set", { key, value: value === undefined ? null : value }),
        list: () => request("storage.list"),
      }),
      state: Object.freeze({
        publish: (summary) => request("state.publish", { summary }),
      }),
      agent: Object.freeze({
        send: (text) => request("agent.send", { text }),
        onMessage: (listener) => {
          listeners.add(listener);
          return () => listeners.delete(listener);
        },
      }),
      /** The managed Library folder of the session's Project; UTF-8 text. */
      files: Object.freeze({
        /** Resolves with {entries: [{path, bytes}], truncated}. */
        list: () => request("files.list"),
        /** Resolves with {path, content, digest}. */
        read: (path) => request("files.read", { path }),
        /**
         * Needs `projectFiles: "readwrite"`; resolves with {path, digest,
         * created}. Pass the digest from `read` as `baseDigest` to refuse
         * overwriting a change made since; the error names the new digest.
         */
        write: (path, content, options) =>
          request(
            "files.write",
            options && options.baseDigest
              ? { path, content, baseDigest: options.baseDigest }
              : { path, content },
          ),
      }),
      actions: Object.freeze({
        /** Calls that arrived before this runs wait up to 10 seconds for it. */
        handle: (name, handler) => {
          handlers.set(name, handler);
          const waiting = early.get(name) ?? [];
          early.delete(name);
          for (const call of waiting) void runAction(call);
        },
      }),
    }),
  });
})();
