export type PanelEntityType = "project" | "task" | "workflow";

export type PanelRow = {
  id: string;
  label: string;
  status: string;
};

export type PanelCount = { label: string; value: number };

export type PanelBinding = {
  title: string;
  entityType: PanelEntityType;
  rows: PanelRow[];
  counts: PanelCount[];
};

export type PanelAction = {
  id: string;
  label: string;
  entityType: PanelEntityType;
  entityId: string;
};

export type PanelDocument = {
  version: 1;
  libraryId: "rushdino";
  libraryVersion: "1";
  panelId: string;
  source: string;
  sourceHash: string;
  snapshotAt: string;
  fallbackText: string;
  scopeProjectId: string | null;
  dataBindings: Record<string, PanelBinding>;
  actions: PanelAction[];
};

export type PanelState = {
  filter: string;
  sort: "name" | "status";
  reviewed: boolean;
};

export type PanelMount = {
  protocolVersion: 1;
  panel: PanelDocument;
  generationId: string;
  state: PanelState;
  dark: boolean;
};

export type PanelEventType =
  "ready" | "stateChanged" | "openEntity" | "fallback" | "resize";

export type PanelEvent = {
  protocolVersion: 1;
  panelId: string;
  generationId: string;
  eventId: number;
  type: PanelEventType;
  body: Record<string, unknown>;
};

export type PanelStateResponse = {
  sourceHash: string;
  version: number;
  values: PanelState;
};

export const initialPanelState: PanelState = {
  filter: "all",
  sort: "name",
  reviewed: false,
};

const entityTypes = new Set<PanelEntityType>(["project", "task", "workflow"]);
const maxPanelSourceBytes = 64 * 1024;
const maxPanelDocumentBytes = 256 * 1024;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function nonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function boundedUtf8String(value: unknown, maxBytes: number): value is string {
  return (
    nonEmptyString(value) &&
    new TextEncoder().encode(value).byteLength <= maxBytes
  );
}

function validIdentifier(value: string): boolean {
  if (value.length < 1 || value.length > 32) return false;
  const first = value.charCodeAt(0);
  if (!(
    first === 95 ||
    (first >= 65 && first <= 90) ||
    (first >= 97 && first <= 122)
  ))
    return false;
  for (let index = 1; index < value.length; index++) {
    const code = value.charCodeAt(index);
    if (!(
      code === 95 ||
      (code >= 65 && code <= 90) ||
      (code >= 97 && code <= 122) ||
      (code >= 48 && code <= 57)
    ))
      return false;
  }
  return true;
}

function hasOnlyKeys(record: Record<string, unknown>, keys: string[]): boolean {
  return Object.keys(record).every((key) => keys.includes(key));
}

export function isPanelDocument(value: unknown): value is PanelDocument {
  if (!isRecord(value)) return false;
  try {
    if (
      new TextEncoder().encode(JSON.stringify(value)).byteLength >
      maxPanelDocumentBytes
    )
      return false;
  } catch {
    return false;
  }
  if (
    !hasOnlyKeys(value, [
      "version",
      "libraryId",
      "libraryVersion",
      "panelId",
      "source",
      "sourceHash",
      "snapshotAt",
      "fallbackText",
      "scopeProjectId",
      "dataBindings",
      "actions",
    ]) ||
    value.version !== 1 ||
    value.libraryId !== "rushdino" ||
    value.libraryVersion !== "1" ||
    !boundedUtf8String(value.panelId, 128) ||
    typeof value.source !== "string" ||
    new TextEncoder().encode(value.source).byteLength < 1 ||
    new TextEncoder().encode(value.source).byteLength > maxPanelSourceBytes ||
    typeof value.sourceHash !== "string" ||
    !/^[a-f0-9]{64}$/.test(value.sourceHash) ||
    typeof value.snapshotAt !== "string" ||
    !Number.isFinite(Date.parse(value.snapshotAt)) ||
    !nonEmptyString(value.fallbackText) ||
    !(
      value.scopeProjectId === null || typeof value.scopeProjectId === "string"
    ) ||
    !isRecord(value.dataBindings) ||
    Object.keys(value.dataBindings).length > 3 ||
    !Array.isArray(value.actions) ||
    value.actions.length > 200
  )
    return false;

  let rowCount = 0;
  const requiredActions = new Map<string, PanelBinding["entityType"]>();
  for (const [name, item] of Object.entries(value.dataBindings)) {
    if (
      !validIdentifier(name) ||
      !isRecord(item) ||
      !hasOnlyKeys(item, ["title", "entityType", "rows", "counts"]) ||
      !nonEmptyString(item.title) ||
      !entityTypes.has(item.entityType as PanelEntityType) ||
      !Array.isArray(item.rows) ||
      !Array.isArray(item.counts)
    )
      return false;
    const binding = item as unknown as PanelBinding;
    rowCount += binding.rows.length;
    if (rowCount > 200) return false;
    const rowIds = new Set<string>();
    for (const row of binding.rows) {
      if (
        !isRecord(row) ||
        !hasOnlyKeys(row, ["id", "label", "status"]) ||
        !nonEmptyString(row.id) ||
        !nonEmptyString(row.label) ||
        !nonEmptyString(row.status)
      )
        return false;
      if (rowIds.has(row.id)) return false;
      rowIds.add(row.id);
      requiredActions.set(`${name}:${row.id}`, binding.entityType);
    }
    for (const count of binding.counts) {
      if (
        !isRecord(count) ||
        !hasOnlyKeys(count, ["label", "value"]) ||
        !nonEmptyString(count.label) ||
        !Number.isSafeInteger(count.value) ||
        (count.value as number) < 0
      )
        return false;
    }
  }

  const actionIds = new Set<string>();
  for (const item of value.actions) {
    if (
      !isRecord(item) ||
      !hasOnlyKeys(item, ["id", "label", "entityType", "entityId"]) ||
      !nonEmptyString(item.id) ||
      !nonEmptyString(item.label) ||
      !entityTypes.has(item.entityType as PanelEntityType) ||
      !nonEmptyString(item.entityId) ||
      actionIds.has(item.id)
    )
      return false;
    actionIds.add(item.id);
    if (requiredActions.get(item.id) !== item.entityType) return false;
    const separator = item.id.indexOf(":");
    if (separator <= 0 || separator === item.id.length - 1) return false;
    const bindingName = item.id.slice(0, separator);
    const rowId = item.id.slice(separator + 1);
    const binding = value.dataBindings[bindingName] as PanelBinding | undefined;
    const row = binding?.rows.find((candidate) => candidate.id === rowId);
    if (!row || row.id !== item.entityId || row.label !== item.label)
      return false;
  }
  return actionIds.size === requiredActions.size;
}

export function isPanelState(
  value: unknown,
  panel: PanelDocument,
): value is PanelState {
  if (
    !isRecord(value) ||
    !hasOnlyKeys(value, ["filter", "sort", "reviewed"]) ||
    typeof value.filter !== "string" ||
    (value.sort !== "name" && value.sort !== "status") ||
    typeof value.reviewed !== "boolean"
  )
    return false;
  if (value.filter === "all") return true;
  return Object.values(panel.dataBindings).some((binding) =>
    binding.rows.some((row) => row.status === value.filter),
  );
}

export function isPanelStateResponse(
  value: unknown,
  panel: PanelDocument,
): value is PanelStateResponse {
  return (
    isRecord(value) &&
    value.sourceHash === panel.sourceHash &&
    Number.isSafeInteger(value.version) &&
    (value.version as number) >= 0 &&
    isPanelState(value.values, panel)
  );
}

export async function sha256Hex(source: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(source),
  );
  return Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

/** The agent's text without the server snapshot the message tool appends to it. */
export function panelExplanation(
  text: string,
  panel: Pick<PanelDocument, "fallbackText">,
): string {
  const snapshot = panel.fallbackText;
  if (!snapshot) return text.trim();
  if (text.trim() === snapshot.trim()) return "";
  const suffix = `\n\n${snapshot}`;
  return (text.endsWith(suffix) ? text.slice(0, -suffix.length) : text).trim();
}
