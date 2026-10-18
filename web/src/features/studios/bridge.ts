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
  | { method: "files.list"; params: Record<string, never> }
  | { method: "files.read"; params: { path: string } }
  | {
      method: "files.write";
      params: { path: string; content: string; baseDigest?: string };
    }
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
export type BridgeRefusal = { id: number; doc: string; refused: string };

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
  if (/\p{Cs}/u.test(content))
    return "A Project file must be valid Unicode text; this one has a lone surrogate.";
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
 * large; or null unless it is a v1 message from a document with an id after
 * `lastId`.
 */
export function parseBridgeRequest(
  value: unknown,
  lastId: number,
): BridgeRequest | BridgeRefusal | null {
  if (!isRecord(value)) return null;
  if (
    !exactKeys(value, ["rushdinoStudio", "id", "doc", "method", "params"]) ||
    value.rushdinoStudio !== PROTOCOL ||
    typeof value.doc !== "string" ||
    !DOCUMENT_TOKEN.test(value.doc) ||
    !Number.isSafeInteger(value.id) ||
    (value.id as number) <= lastId
  )
    return null;
  const id = value.id as number;
  const doc = value.doc;
  let bytes: number;
  try {
    bytes = envelopeBytes(value);
  } catch {
    return { id, doc, refused: "The request could not be encoded as JSON." };
  }
  if (bytes > MAX_REQUEST_BYTES)
    return {
      id,
      doc,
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
    if (problem) return { id, doc, refused: problem };
  }
  return {
    id,
    doc,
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
  accept(
    value: unknown,
  ): { request: BridgeRequest | BridgeRefusal; lost: string[] } | null {
    const opening = parseBridgeRequest(value, 0);
    if (opening && "method" in opening && opening.method === "bridge.ready") {
      const lost = opening.doc === this.doc ? this.hide() : this.reset();
      this.doc = opening.doc;
      this.lastId = opening.id;
      this.opened = opening.id;
      return { request: opening, lost };
    }
    const request = parseBridgeRequest(value, this.lastId);
    if (!request || request.doc !== this.doc) return null;
    this.lastId = request.id;
    if ("refused" in request) return { request, lost: [] };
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
 * same document generation is current. `bridge.closing` gets no reply; a
 * refused request gets an error reply. Null when `value` is not for the frame.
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
): Promise<void> | null {
  const accepted = frameDoc.accept(value);
  if (!accepted) return null;
  const { request, lost } = accepted;
  if (lost.length) host.fail(lost);
  const generation = frameDoc.generation;
  const finish = (outcome: Reply) => {
    if (frameDoc.isCurrent(generation))
      host.post(reply(request.id, request.doc, outcome));
  };
  const failWith = (text: string) => {
    host.onError?.(text);
    finish({ ok: false, error: text });
  };
  if ("refused" in request) {
    failWith(request.refused);
    return Promise.resolve();
  }
  if (request.method === "bridge.closing") return Promise.resolve();
  return host.handle(request).then(
    (result) => finish({ ok: true, result }),
    (error: unknown) =>
      failWith(error instanceof Error ? error.message : String(error)),
  );
}

/** The frame's session or revision changed: the calls to fail. */
export function leave<Call extends { id: string }>(
  frameDoc: BridgeDocument<Call>,
): string[] {
  return [...frameDoc.reset(), ...frameDoc.clearQueue()];
}
