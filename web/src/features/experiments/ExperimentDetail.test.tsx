import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { settingsKeys } from "../settings/api";
import { experimentKeys } from "./api";
import type { ExperimentResults, ExperimentView, TrialResult } from "./api";
import { ExperimentDetail } from "./ExperimentDetail";

const experiment = (archivedAt: string | null = null): ExperimentView => ({
  id: "e1",
  name: "Concise release notes",
  description: "Compare two release-note styles.",
  createdAt: "2026-10-30T10:00:00Z",
  archivedAt,
  models: [
    { profileId: "p1", model: "model-a" },
    { profileId: "p1", model: "model-b" },
  ],
});

const trial = (over: Partial<TrialResult>): TrialResult => ({
  id: "t1",
  experimentId: "e1",
  inputId: "i1",
  profileId: "p1",
  model: "model-a",
  epochId: "ep1",
  repeatIndex: 0,
  status: "completed",
  output: "Operators can recover safely.",
  error: null,
  createdAt: "2026-10-30T10:00:00Z",
  startedAt: null,
  finishedAt: null,
  figures: { costMicroUsd: 28_600 },
  durationMs: 4_400,
  diff: null,
  ...over,
});

const results = (second: Partial<TrialResult>): ExperimentResults => ({
  experimentId: "e1",
  inputs: [
    {
      input: {
        id: "i1",
        experimentId: "e1",
        input: "Write the release summary.",
        projectId: null,
        fixtures: {},
        cli: [],
        createdAt: "2026-10-30T10:00:00Z",
      },
      models: [
        {
          profileId: "p1",
          model: "model-a",
          statusCounts: { completed: 1 },
          spread: {
            costMicroUsd: { n: 1, mean: 28_600, min: 0, max: 0, stddev: 0 },
          },
          trials: [trial({})],
        },
        {
          profileId: "p1",
          model: "model-b",
          statusCounts: { [second.status ?? "completed"]: 1 },
          spread: {},
          trials: [trial({ id: "t2", model: "model-b", ...second })],
        },
      ],
    },
  ],
});

function render(view: ExperimentView, data: ExperimentResults) {
  const client = new QueryClient({
    defaultOptions: { queries: { staleTime: Infinity, retry: false } },
  });
  client.setQueryData(experimentKeys.detail("e1"), view);
  client.setQueryData(experimentKeys.results("e1"), data);
  client.setQueryData(settingsKeys.profiles, [
    {
      id: "p1",
      name: "Anthropic",
      provider_kind: "anthropic",
      auth_method: "",
    },
  ]);
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <ExperimentDetail id="e1" />
      </MemoryRouter>
    </QueryClientProvider>,
  ).replace(/<[^>]+>/g, " ");
}

test("shows each model's trials with status, output and figures", () => {
  const text = render(
    experiment(),
    results({ status: "failed", output: null, error: "timed out" }),
  );
  expect(text).toContain("Concise release notes");
  expect(text).toContain("Write the release summary.");
  expect(text).toContain("1 of 1 completed · mean $0.0286");
  expect(text).toContain("Operators can recover safely.");
  expect(text).toContain("$0.0286 · 4.4 s");
  expect(text).toContain("Failed");
  expect(text).toContain("timed out");
  expect(text).toContain("Anthropic");
  expect(text).toContain("Run again");
  expect(text).toContain("Default repeats per model");
  expect(text).toContain(
    "Completed means a Trial finished running; it does not assess output quality.",
  );
  expect(text).not.toContain("multiple Epochs");
  expect(text).not.toContain("Stop trials");

  const completed = results({ durationMs: null });
  const completedGroup = completed.inputs[0].models[0];
  completedGroup.statusCounts = { completed: 2 };
  completedGroup.spread = {
    costMicroUsd: {
      n: 2,
      mean: 28_400,
      min: 12_300,
      max: 44_500,
      stddev: 16_100,
    },
  };
  completedGroup.trials[0].figures = { costMicroUsd: 44_500 };
  completedGroup.trials.push(
    trial({
      id: "t3",
      repeatIndex: 1,
      durationMs: null,
      figures: { costMicroUsd: 12_300 },
    }),
  );
  const completedText = render(experiment(), completed);
  expect(completedText).toContain("2 of 2 completed · mean $0.0284");
  expect(completedText).toContain("$0.0123");
  expect(completedText).not.toContain("$0.0123 ·");

  const pending = results({
    status: "failed",
    output: null,
    error: "timed out",
  });
  const pendingGroup = pending.inputs[0].models[0];
  pendingGroup.statusCounts = { running: 1, failed: 1 };
  pendingGroup.spread = {};
  pendingGroup.trials = [
    trial({ status: "running", output: null }),
    trial({ id: "t3", status: "failed", output: null, error: "timed out" }),
  ];
  const pendingText = render(experiment(), pending);
  expect(pendingText).toContain("0 of 2 completed");
  expect(pendingText).not.toContain("mean $");
});

test("offers Stop while a trial is running", () => {
  const text = render(
    experiment(),
    results({ status: "running", output: null, durationMs: null }),
  );
  expect(text).toContain("Stop trials");
  expect(text).toContain("Running");
});

test("an archived experiment can no longer run or change", () => {
  const text = render(experiment("2026-10-31T10:00:00Z"), results({}));
  expect(text).toContain("Archived");
  expect(text).not.toContain("Run again");
  expect(text).not.toContain("Add model");
  expect(text).not.toContain("Default repeats per model");
});

test("separates mixed Epoch figures and labels the pooled mean", () => {
  const data = results({});
  const input = data.inputs[0];
  const group = input.models[0];
  const spread = (mean: number) => ({
    n: 1,
    mean,
    min: mean,
    max: mean,
    stddev: 0,
  });
  data.mixedEpochs = true;
  input.mixedEpochs = true;
  group.mixedEpochs = true;
  group.statusCounts = { completed: 2 };
  group.trials = [
    trial({ figures: { costMicroUsd: 10_000 } }),
    trial({
      id: "t3",
      epochId: "ep2",
      repeatIndex: 1,
      figures: { costMicroUsd: 30_000 },
    }),
  ];
  group.spread = { costMicroUsd: { ...spread(20_000), n: 2 } };
  group.epochCohorts = [
    {
      epochId: "ep1",
      trials: 1,
      statusCounts: { completed: 1 },
      figures: { costMicroUsd: 10_000 },
      spread: { costMicroUsd: spread(10_000) },
    },
    {
      epochId: "ep2",
      trials: 1,
      statusCounts: { completed: 1 },
      figures: { costMicroUsd: 30_000 },
      spread: { costMicroUsd: spread(30_000) },
    },
  ];

  const text = render(experiment(), data).replace(/\s+/g, " ");
  expect(text).toContain("These results include multiple Epochs.");
  expect(text).toContain("This input was run with multiple Epochs;");
  expect(text).toContain("compare Trials within the same Epoch.");
  expect(text).toContain("All Epochs · 2 of 2 completed · mean $0.02");
  expect(text).toMatch(/Epoch [a-z0-9]+ · 1 of 1 completed · mean \$0\.01/);
  expect(text).toMatch(/Epoch [a-z0-9]+ · 1 of 1 completed · mean \$0\.03/);
});

test("keeps an Epoch label stable when another Epoch is added", () => {
  const data = results({});
  const before = render(experiment(), data).replace(/\s+/g, " ");
  data.inputs[0].models[1].trials[0].epochId = "aaa";
  const after = render(experiment(), data).replace(/\s+/g, " ");

  const label = before.match(/Epoch ([a-z0-9]+) /)?.[1];
  expect(label).toBeDefined();
  expect(after).toContain(`Epoch ${label}`);
  expect(after).not.toContain("Epoch ep1");
});

test("disambiguates colliding Epoch fingerprints", () => {
  const data = results({});
  const first = "epoch_0000000000000000000000000000789b";
  const second = "epoch_000000000000000000000000000489c8";
  data.inputs[0].models[0].trials[0].epochId = first;
  data.inputs[0].models[1].trials[0].epochId = second;
  const text = render(experiment(), data).replace(/\s+/g, " ");
  const labels = [...text.matchAll(/Epoch ([a-z0-9-]+) /g)].map(
    (match) => match[1],
  );
  expect(labels).toHaveLength(2);
  expect(labels.every((label) => label.startsWith("19e8v3-"))).toBe(true);
  expect(labels[0]).not.toBe(labels[1]);
  expect(text).not.toContain(first);
  expect(text).not.toContain(second);
});
