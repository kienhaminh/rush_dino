import type { StatusDotStatus } from "@/components/ui/status-dot";
import type {
  ExperimentStatus,
  ResearchExperiment,
  ResearchRun,
  RunStatus,
} from "./api";

export const experimentStatusLabel: Record<ExperimentStatus, string> = {
  planned: "Planned",
  running: "Running",
  done: "Done",
  failed: "Failed",
  frozen: "Frozen",
};

export const runStatusLabel: Record<RunStatus, string> = {
  queued: "Queued",
  running: "Running",
  done: "Done",
  failed: "Failed",
  oom: "OOM",
  cancelled: "Cancelled",
};

export function experimentDot(status: ExperimentStatus): StatusDotStatus {
  switch (status) {
    case "running":
      return "running";
    case "done":
    case "frozen":
      return "done";
    case "failed":
      return "failed";
    default:
      return "idle";
  }
}

export function runDot(status: RunStatus): StatusDotStatus {
  switch (status) {
    case "running":
      return "running";
    case "queued":
      return "waiting";
    case "done":
      return "done";
    case "failed":
    case "oom":
      return "failed";
    default:
      return "idle";
  }
}

export function isLiveRun(run: ResearchRun): boolean {
  return run.status === "running" || run.status === "queued";
}

const BACKEND_LABELS: Record<string, string> = {
  local: "Local",
  ssh: "SSH",
  modal: "Modal",
};

export function backendLabel(backend: string): string {
  return (
    BACKEND_LABELS[backend] ??
    backend.charAt(0).toUpperCase() + backend.slice(1)
  );
}

export function metricLabel(name: string): string {
  const words = name.replace(/[_-]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The primary metric reads as a percentage; others as plain numbers. */
export function formatMetric(value: number | undefined, percent: boolean) {
  if (value === undefined || !Number.isFinite(value)) return "—";
  const rounded = Math.abs(value) >= 100 ? value.toFixed(0) : value.toFixed(1);
  return percent ? `${rounded}%` : rounded;
}

/** `+17.1`, `−0.9` (a real minus sign), or nothing without both sides. */
export function formatDelta(
  value: number | undefined,
  base: number | undefined,
): string | null {
  if (value === undefined || base === undefined) return null;
  const delta = value - base;
  const text = Math.abs(delta).toFixed(1);
  return delta < 0 ? `−${text}` : `+${text}`;
}

/** The metric tiles: the primary metric first, then the rest by name. */
export function metricNames(
  metrics: Record<string, number>,
  primary: string,
): string[] {
  const rest = Object.keys(metrics)
    .filter((name) => name !== primary)
    .sort();
  return primary in metrics ? [primary, ...rest] : rest;
}

export interface TreeRow {
  experiment: ResearchExperiment;
  depth: number;
}

/** Experiments depth-first from their roots, each child under its parent, in creation order. */
export function experimentTree(experiments: ResearchExperiment[]): TreeRow[] {
  const ids = new Set(experiments.map((item) => item.id));
  const children = new Map<string, ResearchExperiment[]>();
  const roots: ResearchExperiment[] = [];
  for (const item of experiments) {
    if (item.parentId && ids.has(item.parentId)) {
      const list = children.get(item.parentId) ?? [];
      list.push(item);
      children.set(item.parentId, list);
    } else {
      roots.push(item);
    }
  }
  const rows: TreeRow[] = [];
  const visit = (item: ResearchExperiment, depth: number) => {
    rows.push({ experiment: item, depth });
    for (const child of children.get(item.id) ?? []) visit(child, depth + 1);
  };
  for (const root of roots) visit(root, 0);
  return rows;
}

/** Experiments with a value for the primary metric, highest first. */
export function comparison(
  experiments: ResearchExperiment[],
  primary: string,
): { experiment: ResearchExperiment; value: number }[] {
  const rows: { experiment: ResearchExperiment; value: number }[] = [];
  for (const item of experiments) {
    const value = item.metrics[primary];
    if (value !== undefined && Number.isFinite(value)) {
      rows.push({ experiment: item, value });
    }
  }
  return rows.sort((a, b) => b.value - a.value);
}

/** The short name of an experiment in a comparison: its branch without `orx/`. */
export function shortName(experiment: ResearchExperiment): string {
  return experiment.branchName?.replace(/^orx\//, "") ?? experiment.title;
}

export function titleFromPrompt(prompt: string): string {
  const line = prompt.trim().split("\n")[0] ?? "";
  return line.length > 60 ? `${line.slice(0, 57)}…` : line || "Experiment";
}
