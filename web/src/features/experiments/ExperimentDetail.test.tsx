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
  expect(text).not.toContain("Stop trials");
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
