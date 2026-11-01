import { request, segment } from "../../lib/http";

export type SpecSummary = {
  slug: string;
  title: string;
  current: number | null;
  openState: "draft" | "submitted" | null;
  path: string;
  drift: number;
  retiredAt: string | null;
};

export type SpecRevision = {
  id: string;
  number: number | null;
  baseNumber: number | null;
  state: "draft" | "submitted" | "approved" | "superseded" | "rejected";
  content: string;
  criteria: string[];
  author: string;
  note: string | null;
  submittedAt: string | null;
  decidedBy: string | null;
  decidedAt: string | null;
  createdAt: string;
};

export type SpecDrift = {
  criterion: string;
  occurrences: number;
  lastSeenAt: string;
  lastEvidence: unknown;
};

export type SpecDetail = {
  slug: string;
  title: string;
  path: string;
  revisions: SpecRevision[];
  drift: SpecDrift[];
  restored: boolean;
  retiredAt: string | null;
};

export type SpecDecision = "approve" | "request_changes" | "reject";

type SpecListResponse = { items: SpecSummary[] };

export const specKeys = {
  list: (projectId: string) => ["projects", projectId, "specs"] as const,
  detail: (projectId: string, slug: string) =>
    ["projects", projectId, "specs", slug] as const,
};

function specsPath(projectId: string, rest = "") {
  return `/api/projects/${segment(projectId)}/specs${rest}`;
}

export const specsApi = {
  list: (projectId: string, signal?: AbortSignal) =>
    request<SpecListResponse>(specsPath(projectId), { signal }),

  get: (projectId: string, slug: string, signal?: AbortSignal) =>
    request<SpecDetail>(specsPath(projectId, `/${segment(slug)}`), { signal }),

  decide: (
    projectId: string,
    slug: string,
    revisionId: string,
    decision: SpecDecision,
    note?: string,
  ) =>
    request<{ revision: SpecRevision }>(
      specsPath(
        projectId,
        `/${segment(slug)}/revisions/${segment(revisionId)}/decision`,
      ),
      {
        method: "POST",
        body: { decision, ...(note ? { note } : {}) },
      },
    ),

  retire: (projectId: string, slug: string) =>
    request<SpecDetail>(specsPath(projectId, `/${segment(slug)}/retire`), {
      method: "POST",
    }),

  reinstate: (projectId: string, slug: string) =>
    request<SpecDetail>(specsPath(projectId, `/${segment(slug)}/reinstate`), {
      method: "POST",
    }),
};
