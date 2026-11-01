import { formatUsd } from "../../lib/usd";
import type {
  ExperimentModel,
  ExperimentResults,
  InputModelResults,
  RunTrialsBody,
  Trial,
  TrialInput,
  TrialResult,
} from "./api";

type StatusVariant = "positive" | "destructive" | "attention" | "secondary";

const statuses: Record<string, { label: string; variant: StatusVariant }> = {
  queued: { label: "Queued", variant: "secondary" },
  running: { label: "Running", variant: "attention" },
  completed: { label: "Completed", variant: "positive" },
  failed: { label: "Failed", variant: "destructive" },
};

export function trialStatus(trial: Pick<Trial, "status" | "error">): {
  label: string;
  variant: StatusVariant;
} {
  if (trial.status === "stopped")
    return {
      label: trial.error === "discarded" ? "Discarded" : "Stopped",
      variant: "secondary",
    };
  return (
    statuses[trial.status] ?? { label: trial.status, variant: "secondary" }
  );
}

/** What a Trial produced: its output, or its error worded for a person. */
export function trialText(
  trial: Pick<Trial, "status" | "output" | "error">,
): string | null {
  if (trial.status === "completed") return trial.output;
  if (trial.error === "operator_stopped" || trial.error === "discarded")
    return null;
  if (trial.error === "interrupted")
    return "The server stopped before this Trial finished.";
  return trial.error;
}

const usdOfMicro = (micro: number) => formatUsd(micro / 1_000_000);

export function formatDuration(ms: number): string {
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)} min ${whole % 60} s`;
}

/** "2 of 2 completed · mean $0.0284" for one model's Trials of one input. */
export function modelsSummary(group: InputModelResults): string {
  const completed = group.statusCounts.completed ?? 0;
  const counted = `${completed} of ${group.trials.length} completed`;
  const cost = group.spread.costMicroUsd;
  return cost ? `${counted} · mean ${usdOfMicro(cost.mean)}` : counted;
}

export function trialFigures(trial: TrialResult): string {
  const cost = usdOfMicro(trial.figures.costMicroUsd);
  return trial.durationMs === null
    ? cost
    : `${cost} · ${formatDuration(trial.durationMs)}`;
}

export function hasActiveTrials(results: ExperimentResults | undefined) {
  return (
    results?.inputs.some((input) =>
      input.models.some((group) =>
        group.trials.some(
          (trial) => trial.status === "queued" || trial.status === "running",
        ),
      ),
    ) ?? false
  );
}

/** The request that runs a recorded input again, with its folder and fixtures. */
export function rerunBody(input: TrialInput): RunTrialsBody {
  return {
    input: input.input,
    ...(input.projectId ? { projectId: input.projectId } : {}),
    fixtures: input.fixtures,
    cli: input.cli,
  };
}

export const sameModel = (a: ExperimentModel, b: ExperimentModel) =>
  a.profileId === b.profileId && a.model === b.model;

export const withoutModel = (
  models: ExperimentModel[],
  removed: ExperimentModel,
) => models.filter((model) => !sameModel(model, removed));
