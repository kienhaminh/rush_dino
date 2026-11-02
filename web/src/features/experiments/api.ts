import { request, segment } from "../../lib/http";

/** A provider profile and one of its models. */
export type ExperimentModel = { profileId: string; model: string };

export type Experiment = {
  id: string;
  name: string;
  description: string;
  createdAt: string;
  archivedAt: string | null;
};

export type ExperimentView = Experiment & { models: ExperimentModel[] };

export type TrialInput = {
  id: string;
  experimentId: string;
  input: string;
  projectId: string | null;
  fixtures: Record<string, string>;
  /** CLI fixtures, sent back unchanged when the input runs again. */
  cli: unknown[];
  createdAt: string;
};

export type Trial = ExperimentModel & {
  id: string;
  experimentId: string;
  inputId: string;
  epochId: string;
  repeatIndex: number;
  /** `queued`, `running`, `completed`, `failed` or `stopped`. */
  status: string;
  output: string | null;
  error: string | null;
  createdAt: string;
  startedAt: string | null;
  finishedAt: string | null;
};

export type Spread = {
  n: number;
  mean: number;
  min: number;
  max: number;
  stddev: number;
};

export type DiffSummary = {
  filesChanged: number;
  linesAdded: number;
  linesRemoved: number;
};

export type TrialResult = Trial & {
  figures: { costMicroUsd: number };
  durationMs: number | null;
  diff: DiffSummary | null;
};

export type EpochCohort = {
  epochId: string;
  trials: number;
  statusCounts: Record<string, number>;
  figures: { costMicroUsd: number };
  spread: Record<string, Spread>;
};

export type InputModelResults = ExperimentModel & {
  statusCounts: Record<string, number>;
  /** Over completed Trials, keyed by figure (`costMicroUsd`, `durationMs`, …). */
  spread: Record<string, Spread>;
  trials: TrialResult[];
  mixedEpochs?: boolean;
  epochCohorts?: EpochCohort[];
};

export type InputResults = {
  input: TrialInput;
  mixedEpochs?: boolean;
  models: InputModelResults[];
};

export type ExperimentResults = {
  experimentId: string;
  mixedEpochs?: boolean;
  inputs: InputResults[];
};

export type CreateExperimentBody = {
  name: string;
  description: string;
  models: ExperimentModel[];
};

export type RunTrialsBody = {
  input: string;
  repeats?: number;
  projectId?: string;
  fixtures?: Record<string, string>;
  cli?: unknown[];
};

export const experimentKeys = {
  all: ["experiments"] as const,
  list: () => ["experiments", "list"] as const,
  detail: (id: string) => ["experiments", "detail", id] as const,
  results: (id: string) => ["experiments", "results", id] as const,
};

const base = (id: string) => `/api/experiments/${segment(id)}`;

export const experimentsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: Experiment[] }>("/api/experiments", { signal }),
  create: (body: CreateExperimentBody) =>
    request<ExperimentView>("/api/experiments", { method: "POST", body }),
  get: (id: string, signal?: AbortSignal) =>
    request<ExperimentView>(base(id), { signal }),
  results: (id: string, signal?: AbortSignal) =>
    request<ExperimentResults>(`${base(id)}/results`, { signal }),
  setModels: (id: string, models: ExperimentModel[]) =>
    request<ExperimentView>(`${base(id)}/models`, {
      method: "PUT",
      body: { models },
    }),
  run: (id: string, body: RunTrialsBody) =>
    request<{ input: TrialInput; trials: Trial[] }>(`${base(id)}/trials`, {
      method: "POST",
      body,
    }),
  stop: (id: string) => request<null>(`${base(id)}/stop`, { method: "POST" }),
  archive: (id: string) =>
    request<Experiment>(`${base(id)}/archive`, { method: "POST" }),
};
