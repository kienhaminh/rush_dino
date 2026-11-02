import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { projectKeys, projectsApi } from "../projects/api";
import { settingsApi, settingsKeys } from "../settings/api";
import { experimentKeys, experimentsApi } from "./api";
import type {
  ExperimentModel,
  ExperimentView,
  InputModelResults,
  InputResults,
  RunTrialsBody,
} from "./api";
import {
  hasActiveTrials,
  modelsSummary,
  rerunBody,
  trialFigures,
  trialStatus,
  trialText,
  withoutModel,
} from "./experiment-model";
import { AddModelDialog, ArchiveExperimentDialog } from "./ExperimentDialogs";

const when = (at: string) =>
  new Date(at).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });

/** A, B, … in the order the operator listed the models. */
const letter = (index: number) => String.fromCharCode(65 + (index % 26));

function useProfileNames() {
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
  });
  const names = new Map(profiles.data?.map((p) => [p.id, p.name]));
  return (model: ExperimentModel) => names.get(model.profileId) ?? "";
}

function useRun(experimentId: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: RunTrialsBody) => experimentsApi.run(experimentId, body),
    onSuccess: () =>
      client.invalidateQueries({
        queryKey: experimentKeys.results(experimentId),
      }),
  });
}

export function ExperimentDetail({ id }: { id: string }) {
  const client = useQueryClient();
  const profileName = useProfileNames();
  const [dialog, setDialog] = useState<"add" | "archive" | null>(null);
  const experiment = useQuery({
    queryKey: experimentKeys.detail(id),
    queryFn: ({ signal }) => experimentsApi.get(id, signal),
  });
  const results = useQuery({
    queryKey: experimentKeys.results(id),
    queryFn: ({ signal }) => experimentsApi.results(id, signal),
    refetchInterval: (query) =>
      hasActiveTrials(query.state.data) ? 2000 : false,
  });
  const invalidate = () =>
    client.invalidateQueries({ queryKey: experimentKeys.all });
  const removeModel = useMutation({
    mutationFn: (model: ExperimentModel) =>
      experimentsApi.setModels(
        id,
        withoutModel(experiment.data?.models ?? [], model),
      ),
    onSuccess: invalidate,
  });
  const stop = useMutation({
    mutationFn: () => experimentsApi.stop(id),
    onSuccess: invalidate,
  });
  const run = useRun(id);
  const active = hasActiveTrials(results.data);
  const epochLabels = labelsForEpochs(
    results.data?.inputs.flatMap((input) =>
      input.models.flatMap((model) =>
        model.trials.map((trial) => trial.epochId),
      ),
    ) ?? [],
  );

  return (
    <AsyncContent
      pending={experiment.isPending}
      error={experiment.error}
      retry={() => void experiment.refetch()}
      pendingTitle="Loading experiment…"
      errorTitle="Unable to load experiment"
    >
      {experiment.data ? (
        <div className="mx-auto flex w-full max-w-5xl flex-col gap-4 p-4 md:p-6">
          <Button
            variant="ghost"
            size="sm"
            className="self-start md:hidden"
            render={<Link to="/experiments" />}
          >
            <QuietIcon name="back" data-icon="inline-start" />
            Experiments
          </Button>
          <header className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 [overflow-wrap:anywhere]">
              <div className="flex flex-wrap items-center gap-2">
                <h1 className="text-xl font-semibold">
                  {experiment.data.name}
                </h1>
                {experiment.data.archivedAt ? (
                  <Badge variant="secondary">Archived</Badge>
                ) : active ? (
                  <Badge variant="attention">Running</Badge>
                ) : null}
              </div>
              {experiment.data.description ? (
                <p className="mt-1 whitespace-pre-wrap text-sm text-muted-foreground">
                  {experiment.data.description}
                </p>
              ) : null}
            </div>
            {experiment.data.archivedAt ? null : (
              <div className="flex shrink-0 items-center gap-2">
                {active ? (
                  <Button
                    variant="outline"
                    disabled={stop.isPending}
                    onClick={() => stop.mutate()}
                  >
                    <QuietIcon name="stop" data-icon="inline-start" />
                    {stop.isPending ? "Stopping…" : "Stop trials"}
                  </Button>
                ) : null}
                <Button variant="outline" onClick={() => setDialog("add")}>
                  <QuietIcon name="plus" data-icon="inline-start" />
                  Add model
                </Button>
                <Button variant="ghost" onClick={() => setDialog("archive")}>
                  Archive
                </Button>
              </div>
            )}
          </header>
          <ErrorNotice error={stop.error ?? removeModel.error} />

          <section aria-label="Models" className="grid gap-2 sm:grid-cols-2">
            {experiment.data.models.map((model, index) => (
              <div
                key={`${model.profileId}:${model.model}`}
                className="flex min-w-0 items-center gap-3 rounded-lg border bg-card p-3"
              >
                <span
                  className="flex size-6 shrink-0 items-center justify-center rounded-md bg-muted text-xs font-semibold"
                  aria-hidden="true"
                >
                  {letter(index)}
                </span>
                <div className="min-w-0 flex-1">
                  <p
                    className="truncate text-sm font-medium"
                    title={model.model}
                  >
                    {model.model}
                  </p>
                  <p className="truncate text-xs text-muted-foreground">
                    {profileName(model) || model.profileId}
                  </p>
                </div>
                {experiment.data.archivedAt ||
                experiment.data.models.length < 2 ? null : (
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    aria-label={`Remove ${model.model}`}
                    disabled={removeModel.isPending}
                    onClick={() => removeModel.mutate(model)}
                  >
                    <QuietIcon name="close" />
                  </Button>
                )}
              </div>
            ))}
          </section>

          {experiment.data.archivedAt ? null : (
            <RunForm experiment={experiment.data} />
          )}

          <AsyncContent
            pending={results.isPending}
            error={results.error}
            retry={() => void results.refetch()}
            pendingTitle="Loading results…"
            errorTitle="Unable to load results"
          >
            {results.data?.inputs.length === 0 ? (
              <p className="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">
                No Trials yet. Run an input to compare the models.
              </p>
            ) : null}
            <ErrorNotice error={run.error} />
            {results.data?.inputs.length ? (
              <p className="text-sm text-muted-foreground">
                Completed means a Trial finished running; it does not assess
                output quality.
              </p>
            ) : null}
            {results.data?.mixedEpochs ? (
              <p
                role="status"
                className="rounded-lg border border-attention/40 bg-attention-surface p-3 text-sm text-attention"
              >
                These results include multiple Epochs. Instructions and tools
                may differ, so compare results within the same Epoch.
              </p>
            ) : null}
            {[...(results.data?.inputs ?? [])].reverse().map((input) => (
              <InputResultsCard
                key={input.input.id}
                input={input}
                listed={experiment.data.models}
                profileName={profileName}
                epochLabels={epochLabels}
                canRun={!experiment.data.archivedAt}
                running={run.isPending}
                onRun={() => run.mutate(rerunBody(input.input))}
              />
            ))}
          </AsyncContent>
        </div>
      ) : null}
      {dialog === "add" && experiment.data ? (
        <AddModelDialog
          experiment={experiment.data}
          onClose={() => setDialog(null)}
        />
      ) : null}
      {dialog === "archive" && experiment.data ? (
        <ArchiveExperimentDialog
          experiment={experiment.data}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </AsyncContent>
  );
}

function fingerprint(id: string): string {
  let hash = 2166136261;
  for (let index = 0; index < id.length; index++) {
    hash = Math.imul(hash ^ id.charCodeAt(index), 16777619);
  }
  return (hash >>> 0).toString(36);
}

function labelsForEpochs(ids: string[]): Map<string, string> {
  const groups = new Map<string, string[]>();
  for (const id of new Set(ids)) {
    const short = fingerprint(id);
    groups.set(short, [...(groups.get(short) ?? []), id]);
  }
  const labels = new Map<string, string>();
  for (const [short, group] of groups) {
    const secondary = (id: string) => fingerprint([...id].reverse().join(""));
    for (const id of group) {
      let suffix = "";
      if (group.length > 1) {
        const extra = secondary(id);
        suffix = `-${extra}`;
        if (group.filter((other) => secondary(other) === extra).length > 1) {
          const encoded = Array.from(id, (char) =>
            char.charCodeAt(0).toString(16).padStart(4, "0"),
          ).join("");
          suffix += `-${BigInt(`0x1${encoded}`).toString(36)}`;
        }
      }
      labels.set(id, `Epoch ${short}${suffix}`);
    }
  }
  return labels;
}

const emptyFolder = "none";

function RunForm({ experiment }: { experiment: ExperimentView }) {
  const [input, setInput] = useState("");
  const [projectId, setProjectId] = useState(emptyFolder);
  const [repeats, setRepeats] = useState("");
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const run = useRun(experiment.id);
  const count = Number(repeats);
  const validRepeats =
    repeats === "" || (Number.isInteger(count) && count >= 1);
  const folders = [
    { value: emptyFolder, label: "Empty folder" },
    ...(projects.data?.items ?? []).map((project) => ({
      value: project.id,
      label: project.name,
    })),
  ];
  const trials = validRepeats && repeats ? count * experiment.models.length : 0;
  return (
    <form
      aria-label="Run an input"
      className="space-y-3 rounded-lg border bg-card p-4"
      onSubmit={(event) => {
        event.preventDefault();
        run.mutate(
          {
            input: input.trim(),
            ...(repeats ? { repeats: count } : {}),
            ...(projectId !== emptyFolder ? { projectId } : {}),
          },
          { onSuccess: () => setInput("") },
        );
      }}
    >
      <Textarea
        aria-label="Input"
        placeholder="What should each model do?"
        rows={3}
        value={input}
        disabled={run.isPending}
        onChange={(event) => setInput(event.target.value)}
      />
      <div className="flex flex-wrap items-center gap-2">
        <Select
          items={folders}
          value={projectId}
          onValueChange={(value) => {
            if (typeof value === "string") setProjectId(value);
          }}
          disabled={run.isPending}
        >
          <SelectTrigger className="w-48 max-w-full" aria-label="Folder">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {folders.map((folder) => (
                <SelectItem key={folder.value} value={folder.value}>
                  {folder.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <Input
          aria-label="Repeats per model"
          aria-invalid={!validRepeats || undefined}
          className="w-36"
          type="number"
          min={1}
          step={1}
          placeholder="Repeats: default"
          value={repeats}
          disabled={run.isPending}
          onChange={(event) => setRepeats(event.target.value)}
        />
        <span className="text-xs text-muted-foreground">
          {trials
            ? `${trials} ${trials === 1 ? "Trial" : "Trials"}`
            : "Default repeats per model"}
        </span>
        <Button
          type="submit"
          className="ml-auto"
          disabled={run.isPending || !input.trim() || !validRepeats}
        >
          <QuietIcon name="up" data-icon="inline-start" />
          {run.isPending ? "Starting…" : "Run"}
        </Button>
      </div>
      <ErrorNotice error={run.error} />
    </form>
  );
}

function InputResultsCard({
  input,
  listed,
  profileName,
  epochLabels,
  canRun,
  running,
  onRun,
}: {
  input: InputResults;
  listed: ExperimentModel[];
  profileName: (model: ExperimentModel) => string;
  epochLabels: Map<string, string>;
  canRun: boolean;
  running: boolean;
  onRun: () => void;
}) {
  return (
    <article className="space-y-3 rounded-lg border bg-card p-4">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <p className="min-w-0 flex-1 whitespace-pre-wrap text-sm font-medium [overflow-wrap:anywhere]">
          {input.input.input}
        </p>
        <div className="flex shrink-0 items-center gap-2">
          <span className="text-xs text-muted-foreground">
            {when(input.input.createdAt)}
          </span>
          {canRun ? (
            <Button
              variant="outline"
              size="sm"
              disabled={running || listed.length === 0}
              onClick={onRun}
            >
              Run again
            </Button>
          ) : null}
        </div>
      </header>
      {input.mixedEpochs ? (
        <p className="text-sm text-attention">
          This input was run with multiple Epochs; compare Trials within the
          same Epoch.
        </p>
      ) : null}
      <div className="grid gap-3 md:grid-cols-2">
        {input.models.map((group) => (
          <ModelResults
            key={`${group.profileId}:${group.model}`}
            group={group}
            profileName={profileName}
            epochLabels={epochLabels}
          />
        ))}
      </div>
    </article>
  );
}

function ModelResults({
  group,
  profileName,
  epochLabels,
}: {
  group: InputModelResults;
  profileName: (model: ExperimentModel) => string;
  epochLabels: Map<string, string>;
}) {
  return (
    <section
      aria-label={group.model}
      className="min-w-0 space-y-2 rounded-lg bg-muted/30 p-3"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
        <h3
          className="min-w-0 truncate text-sm font-semibold"
          title={group.model}
        >
          {group.model}
          {profileName(group) ? (
            <span className="font-normal text-muted-foreground">
              {" "}
              · {profileName(group)}
            </span>
          ) : null}
        </h3>
        <span className="text-xs text-muted-foreground">
          {group.mixedEpochs ? "All Epochs · " : ""}
          {modelsSummary(group)}
        </span>
      </div>
      {group.epochCohorts?.map((cohort) => (
        <p
          key={cohort.epochId}
          className="text-xs text-muted-foreground [overflow-wrap:anywhere]"
        >
          {epochLabels.get(cohort.epochId)} ·{" "}
          {modelsSummary({
            ...group,
            statusCounts: cohort.statusCounts,
            spread: cohort.spread,
            trials: group.trials.filter(
              (trial) => trial.epochId === cohort.epochId,
            ),
          })}
        </p>
      ))}
      <ol className="space-y-2">
        {group.trials.map((trial) => {
          const status = trialStatus(trial);
          const text = trialText(trial);
          return (
            <li
              key={trial.id}
              className="space-y-1 rounded-md border bg-card p-3"
            >
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-xs font-semibold">
                  #{trial.repeatIndex + 1}
                </span>
                <Badge variant={status.variant}>{status.label}</Badge>
                <span className="min-w-0 text-xs text-muted-foreground [overflow-wrap:anywhere]">
                  {epochLabels.get(trial.epochId)}
                </span>
              </div>
              {text ? (
                <p className="line-clamp-6 whitespace-pre-wrap text-sm [overflow-wrap:anywhere]">
                  {text}
                </p>
              ) : null}
              <p className="text-xs text-muted-foreground">
                {trialFigures(trial)}
                {trial.diff
                  ? ` · ${trial.diff.filesChanged} ${trial.diff.filesChanged === 1 ? "file" : "files"} +${trial.diff.linesAdded} −${trial.diff.linesRemoved}`
                  : ""}
              </p>
            </li>
          );
        })}
      </ol>
    </section>
  );
}
