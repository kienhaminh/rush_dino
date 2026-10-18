/**
 * Studio bridge v1 (ADR 0035): the messages a sandboxed Studio frame may post
 * to its host page. The served SDK (`rushdino-bridge.js`) speaks this
 * protocol; anything else is dropped. The server checks every permission
 * again, so this validation is defence in depth.
 */
import type { StudioPermissions } from "./api";

export const PROTOCOL = 1;
/** Every request but the content of `files.write`, which is capped on its own. */
export const MAX_REQUEST_BYTES = 600 * 1024;
/** UTF-8 bytes of one Project file; the server applies the same cap. */
export const MAX_PROJECT_FILE_BYTES = 1024 * 1024;
const MAX_MESSAGE_CHARS = 8000;
const MAX_PATH_CHARS = 1024;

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
  | { id: number; method: "files.list"; params: Record<string, never> }
  | { id: number; method: "files.read"; params: { path: string } }
  | {
      id: number;
      method: "files.write";
      params: { path: string; content: string; baseDigest?: string };
    }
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
    case "files.list":
      return exactKeys(params, []);
    case "files.read":
      return exactKeys(params, ["path"]) && typeof params.path === "string";
    case "files.write":
      return (
        (exactKeys(params, ["path", "content"]) ||
          (exactKeys(params, ["path", "content", "baseDigest"]) &&
            typeof params.baseDigest === "string" &&
            /^[0-9a-f]{64}$/.test(params.baseDigest))) &&
        typeof params.path === "string" &&
        typeof params.content === "string"
      );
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

/** A request refused before it reaches the server; the frame still gets a reply. */
export type BridgeRefusal = { id: number; refused: string };

/** UTF-8 size of `value` as JSON, leaving out a `files.write` content. */
function envelopeBytes(value: Record<string, unknown>): number {
  const params = value.params;
  const trimmed =
    value.method === "files.write" &&
    isRecord(params) &&
    typeof params.content === "string"
      ? { ...value, params: { ...params, content: "" } }
      : value;
  return new TextEncoder().encode(JSON.stringify(trimmed)).byteLength;
}

/** Why `content` cannot be written as a Project file, or null. */
export function projectFileContentProblem(content: string): string | null {
  // A lone surrogate would be replaced silently when encoded as UTF-8.
  if (/\p{Cs}/u.test(content))
    return "A Project file must be valid Unicode text; this one has a lone surrogate.";
  // A UTF-16 unit is at least one UTF-8 byte: skip encoding a huge string.
  const bytes =
    content.length > MAX_PROJECT_FILE_BYTES
      ? content.length
      : new TextEncoder().encode(content).byteLength;
  return bytes > MAX_PROJECT_FILE_BYTES
    ? `A Project file is at most ${MAX_PROJECT_FILE_BYTES} bytes of UTF-8 text; this one is larger.`
    : null;
}

/**
 * The request in `value`; a refusal for a well-addressed request that is too
 * large; or null unless it is a v1 message with an id after `lastId`.
 */
export function parseBridgeRequest(
  value: unknown,
  lastId: number,
): BridgeRequest | BridgeRefusal | null {
  if (!isRecord(value)) return null;
  if (
    !exactKeys(value, ["rushdinoStudio", "id", "method", "params"]) ||
    value.rushdinoStudio !== PROTOCOL ||
    !Number.isSafeInteger(value.id) ||
    (value.id as number) <= lastId
  )
    return null;
  const id = value.id as number;
  let bytes: number;
  try {
    bytes = envelopeBytes(value);
  } catch {
    return { id, refused: "The request could not be encoded as JSON." };
  }
  if (bytes > MAX_REQUEST_BYTES)
    return {
      id,
      refused: `A bridge request is at most ${MAX_REQUEST_BYTES} bytes besides file content.`,
    };
  if (
    typeof value.method !== "string" ||
    !isRecord(value.params) ||
    !validParams(value.method, value.params)
  )
    return null;
  if (value.method === "files.write") {
    const problem = projectFileContentProblem(value.params.content as string);
    if (problem) return { id, refused: problem };
  }
  return { id, method: value.method, params: value.params } as BridgeRequest;
}

const STORAGE_KEY = /^(?!\.)[A-Za-z0-9._-]{1,128}$/;

/** Why `key` is not a storage key, or null; the server applies the same rule. */
export function storageKeyProblem(key: string): string | null {
  return STORAGE_KEY.test(key)
    ? null
    : `Storage key "${key.slice(0, 40)}" must be 1 to 128 letters, digits, ".", "_" or "-", not starting with ".".`;
}

/** Why `path` is not a Project file path, or null; the server walks it again without following links. */
export function projectFilePathProblem(path: string): string | null {
  const segments = path.split("/");
  return path.length > 0 &&
    path.length <= MAX_PATH_CHARS &&
    segments.every((part) => part !== "" && part !== "." && part !== "..")
    ? null
    : `Project file path "${path.slice(0, 40)}" must be relative, without empty, "." or ".." segments.`;
}

/** The permission `method` needs that `permissions` lacks, or null. */
export function missingPermission(
  method: BridgeMethod,
  permissions: StudioPermissions,
): string | null {
  if (method.startsWith("storage."))
    return permissions.storage ? null : "storage";
  if (method === "agent.send") return permissions.agent ? null : "agent";
  if (method === "files.write")
    return permissions.projectFiles === "readwrite"
      ? null
      : "projectFiles readwrite";
  if (method.startsWith("files."))
    return permissions.projectFiles ? null : "projectFiles";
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
  accept(
    value: unknown,
  ): { request: BridgeRequest | BridgeRefusal; lost: string[] } | null {
    const opening = parseBridgeRequest(value, 0);
    if (opening && "method" in opening && opening.method === "bridge.ready") {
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

/**
 * Accepts `value` for `doc` and runs it through `handle`, posting the reply
 * only while the document that asked is current: a session change resets
 * `doc`, so a late answer never reaches the next frame. Null when `value`
 * is not a request for `doc`.
 */
export function serveRequest<Call extends { id: string }>(
  doc: BridgeDocument<Call>,
  value: unknown,
  handle: (request: BridgeRequest) => Promise<unknown>,
  post: (message: ReturnType<typeof reply>) => void,
  onLost: (callIds: string[]) => void,
  onError: (text: string) => void,
): Promise<void> | null {
  const accepted = doc.accept(value);
  if (!accepted) return null;
  const { request, lost } = accepted;
  onLost(lost);
  const generation = doc.generation;
  const finish = (outcome: Reply) => {
    if (doc.isCurrent(generation)) post(reply(request.id, outcome));
  };
  const fail = (text: string) => {
    onError(text);
    finish({ ok: false, error: text });
  };
  if ("refused" in request) {
    fail(request.refused);
    return Promise.resolve();
  }
  return handle(request).then(
    (result) => finish({ ok: true, result }),
    (error: unknown) =>
      fail(error instanceof Error ? error.message : String(error)),
  );
}
