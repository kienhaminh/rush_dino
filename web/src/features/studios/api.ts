import { request, segment } from "../../lib/http";
import type { Conversation } from "../chat/api";

export type StudioPermissions = {
  network: string[];
  storage?: boolean;
  agent?: boolean;
};

export type StudioAction = {
  name: string;
  description?: string | null;
  input: Record<string, unknown>;
};

export type StudioSession = {
  conversationId: string;
  studioId: string;
  projectId?: string | null;
  state?: unknown;
  stateRevision?: number | null;
  stateUpdatedAt?: string | null;
};

export type StudioActionCall = { id: string; name: string; input: unknown };

export type StorageEntry = { key: string; bytes: number };

export type RevisionStatus = "ready" | "awaiting_approval" | "rejected";

export type StudioSummary = {
  id: string;
  name: string;
  description?: string | null;
  activeRevision?: number | null;
  entry?: string | null;
  latestRevision: number;
  awaitingApproval: boolean;
  updatedAt: string;
};

export type StudioRevision = {
  studioId: string;
  revision: number;
  status: RevisionStatus;
  active: boolean;
  permissions: StudioPermissions;
  fileCount: number;
  byteSize: number;
  bundleHash: string;
  author: string;
  decidedBy?: string | null;
  decidedAt?: string | null;
  createdAt: string;
};

export type StudioDetail = {
  id: string;
  name: string;
  description?: string | null;
  activeRevision?: number | null;
  entry?: string | null;
  approvedPermissions: StudioPermissions;
  /** What the active revision asked for, which the bridge grants it. */
  activePermissions?: StudioPermissions | null;
  actions?: StudioAction[];
  revisions: StudioRevision[];
  /** Capability in the active revision's frame address; changes on restart. */
  frameKey?: string | null;
};

export const studioKeys = {
  all: ["studios"] as const,
  detail: (id: string) => ["studios", id] as const,
  session: (id: string, projectId: string | null) =>
    ["studios", id, "session", projectId] as const,
  conversation: (conversationId: string) =>
    ["studio-conversation", conversationId] as const,
};

const revisionPath = (id: string, revision: number) =>
  `/api/studios/${segment(id)}/revisions/${revision}`;

export const studiosApi = {
  list: (signal?: AbortSignal) =>
    request<{ studios: StudioSummary[] }>("/api/studios", { signal }),
  detail: (id: string, signal?: AbortSignal) =>
    request<StudioDetail>(`/api/studios/${segment(id)}`, { signal }),
  decide: (id: string, revision: number, decision: "approve" | "reject") =>
    request<StudioRevision>(`${revisionPath(id, revision)}/decision`, {
      method: "POST",
      body: { decision },
    }),
  activate: (id: string, revision: number) =>
    request<StudioRevision>(`${revisionPath(id, revision)}/activate`, {
      method: "POST",
      body: {},
    }),
  remove: (id: string) =>
    request<void>(`/api/studios/${segment(id)}`, { method: "DELETE" }),
  conversation: (conversationId: string, signal?: AbortSignal) =>
    request<Conversation>(`/api/conversations/${segment(conversationId)}`, {
      signal,
    }),
  openSession: (id: string, projectId: string | null) =>
    request<StudioSession>(`/api/studios/${segment(id)}/sessions`, {
      method: "POST",
      body: projectId ? { projectId } : {},
    }),
  storageGet: (id: string, revision: number, key: string) =>
    request<{ value: unknown }>(
      `/api/studios/${segment(id)}/storage/${segment(key)}?revision=${revision}`,
    ),
  storageSet: (id: string, revision: number, key: string, value: unknown) =>
    request<void>(`/api/studios/${segment(id)}/storage/${segment(key)}`, {
      method: "PUT",
      body: { revision, value: value ?? null },
    }),
  storageList: (id: string, revision: number) =>
    request<{ entries: StorageEntry[] }>(
      `/api/studios/${segment(id)}/storage?revision=${revision}`,
    ),
  publishState: (
    id: string,
    conversationId: string,
    revision: number,
    summary: unknown,
  ) =>
    request<void>(`${sessionPath(id, conversationId)}/state`, {
      method: "PUT",
      body: { revision, summary },
    }),
  send: (
    id: string,
    conversationId: string,
    body: { message: string; fromApp?: boolean; revision?: number },
  ) =>
    request<{ id: string }>(`${sessionPath(id, conversationId)}/messages`, {
      method: "POST",
      body,
    }),
  pendingActions: (id: string, conversationId: string, signal?: AbortSignal) =>
    request<{ calls: StudioActionCall[] }>(
      `${sessionPath(id, conversationId)}/actions`,
      { signal },
    ),
  /** The page hosting the session closed; waiting calls fail at once. */
  closeActions: (id: string, conversationId: string) =>
    request<void>(`${sessionPath(id, conversationId)}/actions`, {
      method: "DELETE",
    }),
  resolveAction: (
    id: string,
    conversationId: string,
    callId: string,
    body: { ok: boolean; result?: unknown; error?: string },
  ) =>
    request<void>(
      `${sessionPath(id, conversationId)}/actions/${segment(callId)}`,
      { method: "POST", body },
    ),
};

const sessionPath = (id: string, conversationId: string) =>
  `/api/studios/${segment(id)}/sessions/${segment(conversationId)}`;

/** Address of a revision's document in the sandboxed frame route. */
export function studioFrameSource(
  id: string,
  revision: number,
  key: string,
  entry: string,
): string {
  const path = entry.split("/").map(segment).join("/");
  return `/studio-frame/${segment(id)}/${revision}/${segment(key)}/${path}`;
}

/** Bridge capabilities a revision asks for beyond what the operator approved. */
export function requestedBridge(
  revision: StudioRevision,
  approved: StudioPermissions,
): ("storage" | "agent")[] {
  const asked: ("storage" | "agent")[] = [];
  if (revision.permissions.storage && !approved.storage) asked.push("storage");
  if (revision.permissions.agent && !approved.agent) asked.push("agent");
  return asked;
}

/**
 * The revision awaiting approval the banner shows: the one the operator chose,
 * else the newest. Revisions arrive newest first.
 */
export function revisionToReview(
  revisions: StudioRevision[],
  chosen: number | undefined,
): StudioRevision | undefined {
  const awaiting = revisions.filter(
    (revision) => revision.status === "awaiting_approval",
  );
  return (
    awaiting.find((revision) => revision.revision === chosen) ?? awaiting[0]
  );
}

/** Network domains a revision asks for beyond what the operator approved. */
export function requestedDomains(
  revision: StudioRevision,
  approved: StudioPermissions,
): string[] {
  const granted = new Set(approved.network);
  return revision.permissions.network.filter((domain) => !granted.has(domain));
}
