import { request, segment } from "../../lib/http";

export type StudioPermissions = { network: string[] };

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
  revisions: StudioRevision[];
  /** Capability in the active revision's frame address; changes on restart. */
  frameKey?: string | null;
};

export const studioKeys = {
  all: ["studios"] as const,
  detail: (id: string) => ["studios", id] as const,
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
};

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
