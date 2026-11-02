import { request, segment } from "../../lib/http";

/** `global`, or a Project id. */
export type DreamScope = string;

export type DreamChangeStatus =
  | "waiting"
  | "proposed"
  | "applied"
  | "approved"
  | "rejected"
  | "expired"
  | "undone"
  | "dropped"
  | "logged";

export type ComprehensionCase = {
  episode: string;
  expected: boolean;
  applies: boolean | null;
};

export type Effect = {
  opportunities: number;
  complied: number;
  harmed: number;
  flagged: number;
  verdict: "insufficient_data" | "harmful" | "low_compliance" | "measured";
};

export type DreamChange = {
  id: string;
  dreamId: string;
  scope: string;
  operation: string;
  recordId: string | null;
  inputs: string[];
  baseVersion: number | null;
  text: string | null;
  detail: Record<string, unknown> | null;
  evidence: string[];
  status: DreamChangeStatus | string;
  reason: string | null;
  createdAt: string;
  decidedAt: string | null;
  gate: "auto" | "approval" | null;
  gateReason: string | null;
  undoneAt: string | null;
};

export type DerivedRecord = {
  id: string;
  scope: string;
  kind: "memory" | "guidance" | string;
  text: string;
  status: string;
  version: number;
  effect?: Effect;
};

export type DreamRun = {
  id: string;
  scope: string;
  trigger: string;
  status: string;
  detail: string | null;
  approvals: number;
  startedAt: string;
  finishedAt: string | null;
};

export type PinnedInstruction = {
  id: string;
  projectId: string | null;
  text: string;
  subject: string;
  attribute: string;
  createdAt: string;
  updatedAt: string;
  /** Whether it fits the budget of its own scope. */
  delivered: boolean;
  /** For a global pin, the Projects whose briefs leave it out. */
  crowdedOutIn: string[];
};

export type SkillObservation = {
  id: string;
  content: string;
  provenance?: "user" | "system" | "agent" | "third_party";
  kind?:
    | "feedback"
    | "correction"
    | "trace"
    | "agent_note"
    | "question_answer"
    | "rejection";
  evidence?: {
    conversationId?: string;
    inputRequestId?: string;
    toolCallId?: string;
    spanId?: string;
    documentVersion?: string;
  };
};

export type SkillProposal = {
  id: string;
  scope: string;
  skill: string;
  baseHash: string;
  diff: string;
  rationale: string;
  observations: SkillObservation[];
  status: string;
  createdAt: string;
  decidedAt: string | null;
};

export type PendingSkillReview = Pick<
  SkillProposal,
  "id" | "scope" | "skill" | "rationale" | "createdAt"
>;

export type SkillProposalDecision = "acknowledged" | "dismissed";

/** Why the operator turns a change down; the server accepts only these. */
export type DecisionReason = "wrong" | "unclear" | "not_now";

export const learningKeys = {
  all: ["learning"] as const,
  journal: (scope: DreamScope) => ["learning", "journal", scope] as const,
  records: (scope: DreamScope) => ["learning", "records", scope] as const,
  runs: (scope: DreamScope) => ["learning", "runs", scope] as const,
  pins: ["learning", "pins"] as const,
  pendingSkillReviews: ["learning", "pending-skill-reviews"] as const,
  skillProposals: (scope: DreamScope) =>
    ["learning", "skill-proposals", scope] as const,
};

export const learningApi = {
  pendingSkillReviews: (signal?: AbortSignal) =>
    request<{ proposals: PendingSkillReview[] }>(
      "/api/dreams/pending-skill-reviews",
      { signal },
    ),
  skillProposals: (scope: DreamScope, signal?: AbortSignal) =>
    request<{
      proposals: SkillProposal[];
      skippedObservations: SkillObservation[];
    }>(`/api/dreams/skill-proposals?${new URLSearchParams({ scope })}`, {
      signal,
    }),
  decideSkillProposal: (id: string, decision: SkillProposalDecision) =>
    request<SkillProposal>(
      `/api/dreams/skill-proposals/${segment(id)}/decision`,
      {
        method: "POST",
        body: { decision },
      },
    ),
  journal: (scope: DreamScope, signal?: AbortSignal) =>
    request<{ changes: DreamChange[]; effects: Record<string, Effect> }>(
      `/api/dreams/journal?${new URLSearchParams({ scope })}`,
      { signal },
    ),
  records: (scope: DreamScope, signal?: AbortSignal) =>
    request<{ records: DerivedRecord[] }>(
      `/api/dreams/records?${new URLSearchParams({ scope })}`,
      { signal },
    ),
  runs: (scope: DreamScope, signal?: AbortSignal) =>
    request<{ runs: DreamRun[] }>(
      `/api/dreams?${new URLSearchParams({ scope, limit: "1" })}`,
      { signal },
    ),
  dream: (scope: DreamScope) =>
    request<{ run: DreamRun }>("/api/dreams", {
      method: "POST",
      body: { scope },
    }),
  approve: (change: Pick<DreamChange, "id" | "baseVersion">) =>
    request<DreamChange>(`/api/dreams/journal/${segment(change.id)}/approve`, {
      method: "POST",
      body: { expectedVersion: change.baseVersion },
    }),
  reject: (id: string, reason: DecisionReason) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/reject`, {
      method: "POST",
      body: { reason },
    }),
  undo: (id: string, reason: DecisionReason) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/undo`, {
      method: "POST",
      body: { reason },
    }),
  pins: (signal?: AbortSignal) =>
    request<{ pins: PinnedInstruction[]; budgetChars: number }>(
      "/api/pinned-instructions",
      { signal },
    ),
};
