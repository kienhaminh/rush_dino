import { request, segment } from "../../lib/http";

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
  kind: "memory" | "guidance" | string;
  text: string;
  status: string;
  version: number;
  effect?: Effect;
};

export type DreamRun = {
  id: string;
  trigger: string;
  status: string;
  detail: string | null;
  approvals: number;
  startedAt: string;
  finishedAt: string | null;
};

export type PinnedInstruction = {
  id: string;
  text: string;
  subject: string;
  attribute: string;
  createdAt: string;
  updatedAt: string;
  /** Whether it fits the pinned-instruction budget. */
  delivered: boolean;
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
  "id" | "skill" | "rationale" | "createdAt"
>;

export type SkillProposalDecision = "acknowledged" | "dismissed";

/** Why the operator turns a change down; the server accepts only these. */
export type DecisionReason = "wrong" | "unclear" | "not_now";

export const learningKeys = {
  all: ["learning"] as const,
  journal: ["learning", "journal"] as const,
  records: ["learning", "records"] as const,
  runs: ["learning", "runs"] as const,
  pins: ["learning", "pins"] as const,
  pendingSkillReviews: ["learning", "pending-skill-reviews"] as const,
  skillProposals: ["learning", "skill-proposals"] as const,
};

export const learningApi = {
  pendingSkillReviews: (signal?: AbortSignal) =>
    request<{ proposals: PendingSkillReview[] }>(
      "/api/dreams/pending-skill-reviews",
      { signal },
    ),
  skillProposals: (signal?: AbortSignal) =>
    request<{
      proposals: SkillProposal[];
      skippedObservations: SkillObservation[];
    }>("/api/dreams/skill-proposals", { signal }),
  decideSkillProposal: (id: string, decision: SkillProposalDecision) =>
    request<SkillProposal>(
      `/api/dreams/skill-proposals/${segment(id)}/decision`,
      {
        method: "POST",
        body: { decision },
      },
    ),
  journal: (signal?: AbortSignal) =>
    request<{ changes: DreamChange[]; effects: Record<string, Effect> }>(
      "/api/dreams/journal",
      { signal },
    ),
  records: (signal?: AbortSignal) =>
    request<{ records: DerivedRecord[] }>("/api/dreams/records", { signal }),
  runs: (signal?: AbortSignal) =>
    request<{ runs: DreamRun[] }>("/api/dreams?limit=1", { signal }),
  dream: () => request<{ run: DreamRun }>("/api/dreams", { method: "POST" }),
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
