/**
 * Studio bridge v1 (ADR 0035): the messages a sandboxed Studio frame may post
 * to its host page. The served SDK (`rushdino-bridge.js`) speaks this
 * protocol; anything else is dropped. The server checks every permission
 * again, so this validation is defence in depth.
 */
export const PROTOCOL = 1;
export const MAX_REQUEST_BYTES = 600 * 1024;
const MAX_MESSAGE_CHARS = 8000;

export type BridgeRequest =
  | { id: number; method: "bridge.ready"; params: Record<string, never> }
  | { id: number; method: "storage.get"; params: { key: string } }
  | {
      id: number;
      method: "storage.set";
      params: { key: string; value: unknown };
    }
  | { id: number; method: "storage.list"; params: Record<string, never> }
  | { id: number; method: "state.publish"; params: { summary: unknown } }
  | { id: number; method: "agent.send"; params: { text: string } }
  | {
      id: number;
      method: "actions.result";
      params: { callId: string; ok: boolean; result?: unknown; error?: string };
    };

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
    !exactKeys(value, ["rushdinoStudio", "id", "method", "params"]) ||
    value.rushdinoStudio !== PROTOCOL ||
    !Number.isSafeInteger(value.id) ||
    (value.id as number) <= lastId ||
    typeof value.method !== "string" ||
    !isRecord(value.params) ||
    !validParams(value.method, value.params)
  )
    return null;
  return {
    id: value.id as number,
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

export function reply(id: number, outcome: Reply) {
  return { rushdinoStudio: PROTOCOL, re: id, ...outcome };
}

export function event(name: "action" | "agent.message", data: unknown) {
  return { rushdinoStudio: PROTOCOL, event: name, data };
}

/**
 * The bridge state of the document now in the Studio frame. Each document's
 * SDK opens with `bridge.ready`, which starts a new generation: request ids
 * restart, and calls the previous document never answered are handed back
 * so the host can fail them. Work finishing for an older generation must
 * not reach the new document.
 */
export class BridgeDocument<Call extends { id: string } = { id: string }> {
  generation = 0;
  ready = false;
  private lastId = 0;
  private queued: Call[] = [];
  private inFlight = new Set<string>();

  /** The request in `value` for this document, starting a new one on `bridge.ready`. */
  accept(value: unknown): { request: BridgeRequest; lost: string[] } | null {
    const opening = parseBridgeRequest(value, 0);
    if (opening?.method === "bridge.ready") {
      const lost = this.reset();
      this.lastId = opening.id;
      return { request: opening, lost };
    }
    const request = parseBridgeRequest(value, this.lastId);
    if (!request) return null;
    this.lastId = request.id;
    return { request, lost: [] };
  }

  /** Forgets the current document; returns the calls it never answered. */
  reset(): string[] {
    this.generation += 1;
    this.lastId = 0;
    this.ready = false;
    const lost = [...this.inFlight];
    this.inFlight.clear();
    return lost;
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

  /** Drops queued calls, e.g. when the session changes. */
  clearQueue() {
    this.queued = [];
  }

  isCurrent(generation: number) {
    return generation === this.generation;
  }
}
