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

  function receiveAction(call) {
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
      await request("actions.result", {
        callId: call.callId,
        ok: true,
        result: result === undefined ? null : result,
      });
    } catch (error) {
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

  const ready = request("bridge.ready");
  // The host holds new calls while no document is open, and fails the ones
  // this document took but never answered.
  window.addEventListener("pagehide", () => post("bridge.closing"));
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) void request("bridge.ready").catch(() => {});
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
