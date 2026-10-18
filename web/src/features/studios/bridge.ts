/**
 * Studio bridge v1 (ADR 0035): the messages a sandboxed Studio frame may post
 * to its host page. The served SDK (`rushdino-bridge.js`) speaks this
 * protocol; anything else is dropped. The server checks every permission
 * again, so this validation is defence in depth.
 */
export const PROTOCOL = 1;
export const MAX_REQUEST_BYTES = 600 * 1024;
const MAX_MESSAGE_CHARS = 8000;

/** The random token one document's SDK sends with every request. */
const DOCUMENT_TOKEN = /^[A-Za-z0-9]{8,64}$/;

export type BridgeRequest = { id: number; doc: string } & (
  | { method: "bridge.ready"; params: Record<string, never> }
  | { method: "bridge.closing"; params: Record<string, never> }
  | { method: "storage.get"; params: { key: string } }
  | { method: "storage.set"; params: { key: string; value: unknown } }
  | { method: "storage.list"; params: Record<string, never> }
  | { method: "state.publish"; params: { summary: unknown } }
  | { method: "agent.send"; params: { text: string } }
  | {
      method: "actions.result";
      params: { callId: string; ok: boolean; result?: unknown; error?: string };
    }
);

export type BridgeMethod = BridgeRequest["method"];

type Reply = { ok: true; result: unknown } | { ok: false; error: string };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function exactKeys(record: Record<string, unknown>, keys: string[]): boolean {
  return (
    Object.keys(record).length === keys.length &&
    keys.every((key) => Object.hasOwn(record, key))
  );
}

function validParams(method: string, params: Record<string, unknown>): boolean {
  switch (method) {
    case "bridge.ready":
    case "bridge.closing":
    case "storage.list":
      return exactKeys(params, []);
    case "storage.get":
      return exactKeys(params, ["key"]) && typeof params.key === "string";
    case "storage.set":
      return (
        exactKeys(params, ["key", "value"]) && typeof params.key === "string"
      );
    case "state.publish":
      return exactKeys(params, ["summary"]);
    case "agent.send":
      return (
        exactKeys(params, ["text"]) &&
        typeof params.text === "string" &&
        params.text.trim().length > 0 &&
        params.text.length <= MAX_MESSAGE_CHARS
      );
    case "actions.result":
      if (typeof params.callId !== "string" || typeof params.ok !== "boolean")
        return false;
      return params.ok
        ? exactKeys(params, ["callId", "ok", "result"])
        : exactKeys(params, ["callId", "ok", "error"]) &&
            typeof params.error === "string";
    default:
      return false;
  }
}

/** The request in `value`, or null unless it is a well-formed v1 request with an id after `lastId`. */
export function parseBridgeRequest(
  value: unknown,
  lastId: number,
): BridgeRequest | null {
  if (!isRecord(value)) return null;
  try {
    if (
      new TextEncoder().encode(JSON.stringify(value)).byteLength >
      MAX_REQUEST_BYTES
    )
      return null;
  } catch {
    return null;
  }
  if (
    !exactKeys(value, ["rushdinoStudio", "id", "doc", "method", "params"]) ||
    value.rushdinoStudio !== PROTOCOL ||
    typeof value.doc !== "string" ||
    !DOCUMENT_TOKEN.test(value.doc) ||
    !Number.isSafeInteger(value.id) ||
    (value.id as number) <= lastId ||
    typeof value.method !== "string" ||
    !isRecord(value.params) ||
    !validParams(value.method, value.params)
  )
    return null;
  return {
    id: value.id as number,
    doc: value.doc,
    method: value.method,
    params: value.params,
  } as BridgeRequest;
}

const STORAGE_KEY = /^(?!\.)[A-Za-z0-9._-]{1,128}$/;

/** Why `key` is not a storage key, or null; the server applies the same rule. */
export function storageKeyProblem(key: string): string | null {
  return STORAGE_KEY.test(key)
    ? null
    : `Storage key "${key.slice(0, 40)}" must be 1 to 128 letters, digits, ".", "_" or "-", not starting with ".".`;
}

export function permissionFor(
  method: BridgeMethod,
): "storage" | "agent" | null {
  if (method.startsWith("storage.")) return "storage";
  if (method === "agent.send") return "agent";
  return null;
}

/** A reply to request `id` of document `doc`; other documents ignore it. */
export function reply(id: number, doc: string, outcome: Reply) {
  return { rushdinoStudio: PROTOCOL, re: id, doc, ...outcome };
}

export function event(
  name: "action" | "agent.message",
  doc: string,
  data: unknown,
) {
  return { rushdinoStudio: PROTOCOL, event: name, doc, data };
}

/** The event delivering `call` to the document that `frameDoc` last opened. */
export function actionEvent(
  frameDoc: BridgeDocument<{ id: string }>,
  call: { id: string; name: string; input: unknown },
) {
  return event("action", frameDoc.doc ?? "", {
    callId: call.id,
    name: call.name,
    input: call.input,
    opened: frameDoc.opened,
  });
}

/**
 * The bridge state of the document now in the Studio frame. Each document's
 * SDK names itself with a random token, opens with `bridge.ready` and says
 * `bridge.closing` when the browser hides it. A new document starts a new
 * generation, so work finishing for the old one never reaches it. A hidden
 * document takes no actions: the ones it held are handed back for the host
 * to fail, and new ones wait for the next `bridge.ready`. Its other requests
 * still count, so an app can save from its own `pagehide`. The same document
 * shown again from the back/forward cache opens again in its generation.
 * Requests from any other document are dropped, and the SDK drops replies
 * and events not meant for it.
 */
export class BridgeDocument<Call extends { id: string } = { id: string }> {
  generation = 0;
  ready = false;
  /** The current document's token, once it opened. */
  doc: string | null = null;
  /** The id of the `bridge.ready` that last opened it; actions carry it. */
  opened: number | null = null;
  private lastId = 0;
  private queued: Call[] = [];
  private inFlight = new Set<string>();

  /** The request in `value` for this document, starting a new one on `bridge.ready`. */
  accept(value: unknown): { request: BridgeRequest; lost: string[] } | null {
    const opening = parseBridgeRequest(value, 0);
    if (opening?.method === "bridge.ready") {
      const lost = opening.doc === this.doc ? this.hide() : this.reset();
      this.doc = opening.doc;
      this.lastId = opening.id;
      this.opened = opening.id;
      return { request: opening, lost };
    }
    const request = parseBridgeRequest(value, this.lastId);
    if (!request || request.doc !== this.doc) return null;
    this.lastId = request.id;
    if (request.method === "bridge.closing")
      return { request, lost: this.hide() };
    return { request, lost: [] };
  }

  /** Forgets the current document; returns the calls it never answered. */
  reset(): string[] {
    this.generation += 1;
    this.lastId = 0;
    this.doc = null;
    this.opened = null;
    return this.hide();
  }

  /** Stops giving actions to the document; returns the ones it held. */
  private hide(): string[] {
    this.ready = false;
    const lost = [...this.inFlight];
    this.inFlight.clear();
    return lost;
  }

  /** This page let go of the session: forgets every call it was given. */
  release() {
    this.queued = [];
    this.inFlight.clear();
  }

  /** Marks the document ready; returns the calls that waited for it. */
  open(): Call[] {
    this.ready = true;
    return this.queued.splice(0);
  }

  /** Whether `call` can go to the document now; otherwise it waits. */
  offer(call: Call): boolean {
    if (!this.ready) {
      this.queued.push(call);
      return false;
    }
    this.inFlight.add(call.id);
    return true;
  }

  /** Whether `callId` was waiting on this document; it no longer is. */
  answer(callId: string): boolean {
    return this.inFlight.delete(callId);
  }

  /** Drops queued calls, e.g. when the session changes; returns their ids. */
  clearQueue(): string[] {
    return this.queued.splice(0).map((call) => call.id);
  }

  isCurrent(generation: number) {
    return generation === this.generation;
  }
}

/**
 * Handles one message from the Studio frame: fails the calls a document
 * change lost, answers requests through `handle`, and replies only while the
 * same document generation is current. `bridge.closing` gets no reply.
 */
export function receive<Call extends { id: string }>(
  frameDoc: BridgeDocument<Call>,
  value: unknown,
  host: {
    handle: (request: BridgeRequest) => Promise<unknown>;
    post: (message: unknown) => void;
    fail: (callIds: string[]) => void;
    onError?: (message: string) => void;
  },
): void {
  const accepted = frameDoc.accept(value);
  if (!accepted) return;
  const { request, lost } = accepted;
  if (lost.length) host.fail(lost);
  if (request.method === "bridge.closing") return;
  const generation = frameDoc.generation;
  const finish = (outcome: Reply) => {
    if (frameDoc.isCurrent(generation))
      host.post(reply(request.id, request.doc, outcome));
  };
  host.handle(request).then(
    (result) => finish({ ok: true, result }),
    (error: unknown) => {
      const text = error instanceof Error ? error.message : String(error);
      host.onError?.(text);
      finish({ ok: false, error: text });
    },
  );
}

/** The frame's session or revision changed: the calls to fail. */
export function leave<Call extends { id: string }>(
  frameDoc: BridgeDocument<Call>,
): string[] {
  return [...frameDoc.reset(), ...frameDoc.clearQueue()];
}
