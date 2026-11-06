import { describe, expect, test } from "bun:test";
import type {
  ExperimentResults,
  InputModelResults,
  TrialInput,
  TrialResult,
} from "./api";
import {
  formatDuration,
  hasActiveTrials,
  rerunBody,
  trialStatus,
  trialText,
  withoutModel,
} from "./experiment-model";

const trial = (over: Partial<TrialResult> = {}): TrialResult => ({
  id: "t1",
  experimentId: "e1",
  inputId: "i1",
  profileId: "p1",
  model: "m1",
  epochId: "ep1",
  repeatIndex: 0,
  status: "completed",
  output: "done",
  error: null,
  createdAt: "2026-10-30T10:00:00Z",
  startedAt: null,
  finishedAt: null,
  figures: { costMicroUsd: 28_600 },
  durationMs: 4_400,
  diff: null,
  ...over,
});

const group = (over: Partial<InputModelResults> = {}): InputModelResults => ({
  profileId: "p1",
  model: "m1",
  statusCounts: { completed: 2 },
  spread: { costMicroUsd: { n: 2, mean: 28_400, min: 1, max: 1, stddev: 0 } },
  trials: [trial(), trial({ id: "t2", repeatIndex: 1 })],
  ...over,
});

const input: TrialInput = {
  id: "i1",
  experimentId: "e1",
  input: "Write the notes",
  projectId: null,
  fixtures: { web_fetch: "ok" },
  cli: [{ command: "rushdino status", stdout: "fine" }],
  createdAt: "2026-10-30T10:00:00Z",
};

describe("trial status", () => {
  test("names each status and colours finished outcomes", () => {
    expect(trialStatus(trial())).toEqual({
      label: "Completed",
      variant: "positive",
    });
    expect(trialStatus(trial({ status: "failed" }))).toEqual({
      label: "Failed",
      variant: "destructive",
    });
    expect(trialStatus(trial({ status: "running" })).label).toBe("Running");
    expect(trialStatus(trial({ status: "queued" })).label).toBe("Queued");
    expect(
      trialStatus(trial({ status: "stopped", error: "operator_stopped" }))
        .label,
    ).toBe("Stopped");
    expect(
      trialStatus(trial({ status: "stopped", error: "discarded" })).label,
    ).toBe("Discarded");
    expect(trialStatus(trial({ status: "paused" })).label).toBe("paused");
  });

  test("words stop codes instead of showing them raw", () => {
    expect(
      trialText(
        trial({ status: "stopped", output: null, error: "operator_stopped" }),
      ),
    ).toBeNull();
    expect(
      trialText(trial({ status: "stopped", output: null, error: "discarded" })),
    ).toBeNull();
    expect(
      trialText(
        trial({ status: "failed", output: null, error: "interrupted" }),
      ),
    ).toBe("The server stopped before this Trial finished.");
    expect(trialText(trial({ status: "running", output: null }))).toBeNull();
  });
});

describe("summaries", () => {
  test("formats durations in seconds and minutes", () => {
    expect(formatDuration(860)).toBe("0.9 s");
    expect(formatDuration(12_800)).toBe("12.8 s");
    expect(formatDuration(125_000)).toBe("2 min 5 s");
  });
});

describe("activity", () => {
  const results = (statuses: string[]): ExperimentResults => ({
    experimentId: "e1",
    inputs: [
      {
        input,
        models: [
          group({ trials: statuses.map((status) => trial({ status })) }),
        ],
      },
    ],
  });

  test("is active while a trial is queued or running", () => {
    expect(hasActiveTrials(results(["completed", "queued"]))).toBe(true);
    expect(hasActiveTrials(results(["running"]))).toBe(true);
    expect(hasActiveTrials(results(["completed", "failed", "stopped"]))).toBe(
      false,
    );
    expect(hasActiveTrials(undefined)).toBe(false);
  });
});

describe("requests", () => {
  test("runs an input again with its project and fixtures", () => {
    expect(rerunBody(input)).toEqual({
      input: "Write the notes",
      fixtures: { web_fetch: "ok" },
      cli: [{ command: "rushdino status", stdout: "fine" }],
    });
    expect(rerunBody({ ...input, projectId: "proj" }).projectId).toBe("proj");
  });

  test("removes one model and keeps the others in order", () => {
    const models = [
      { profileId: "p1", model: "a" },
      { profileId: "p1", model: "b" },
      { profileId: "p2", model: "a" },
    ];
    expect(withoutModel(models, { profileId: "p1", model: "b" })).toEqual([
      { profileId: "p1", model: "a" },
      { profileId: "p2", model: "a" },
    ]);
  });
});
