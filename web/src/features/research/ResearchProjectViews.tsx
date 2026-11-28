import { useState, type FormEvent } from "react";
import { EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { StatusDot } from "@/components/ui/status-dot";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { FormField } from "@/components/spaces/InspectorSection";
import type {
  CreateResearchExperimentInput,
  ResearchProjectDetail,
} from "./api";
import { PaperRow } from "./ResearchInspector";
import { ComparisonCard } from "./ResearchCharts";
import {
  backendLabel,
  comparison,
  experimentStatusLabel,
  formatMetric,
  isLiveRun,
  metricLabel,
  runDot,
  runStatusLabel,
} from "./researchMeta";

/** Compare runs: the comparison bars, then every run in the project. */
export function CompareView({
  detail,
  onSelectExperiment,
}: {
  detail: ResearchProjectDetail;
  onSelectExperiment: (id: string) => void;
}) {
  const primary = detail.project.primaryMetric;
  const rows = comparison(detail.experiments, primary);
  return (
    <div className="flex flex-col gap-4">
      <h2 className="text-base font-medium">Compare runs</h2>
      {rows.length === 0 ? (
        <EmptyState
          title="Nothing to compare yet"
          description={`Experiments appear here once a run reports ${metricLabel(primary).toLowerCase()}.`}
        />
      ) : (
        <ComparisonCard rows={rows} percent />
      )}
      {rows.length > 0 ? (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Experiment</TableHead>
              <TableHead>Status</TableHead>
              <TableHead className="text-right">Runs</TableHead>
              <TableHead className="text-right">
                {metricLabel(primary)}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map(({ experiment, value }) => (
              <TableRow key={experiment.id}>
                <TableCell>
                  <button
                    type="button"
                    className="text-left hover:underline"
                    onClick={() => onSelectExperiment(experiment.id)}
                  >
                    {experiment.title}
                  </button>
                </TableCell>
                <TableCell>
                  {experimentStatusLabel[experiment.status]}
                </TableCell>
                <TableCell className="text-right">
                  <span className="font-mono">{experiment.runCount}</span>
                </TableCell>
                <TableCell className="text-right">
                  <span className="font-mono tabular-nums">
                    {formatMetric(value, true)}
                  </span>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      ) : null}
    </div>
  );
}

export function LiteratureView({ detail }: { detail: ResearchProjectDetail }) {
  return (
    <div className="flex flex-col gap-3">
      <h2 className="text-base font-medium">Literature</h2>
      {detail.papers.length === 0 ? (
        <EmptyState
          title="No papers yet"
          description="Ask the team to find papers that support or refute a hypothesis; they record them here."
        />
      ) : (
        <div className="flex flex-col rounded-xl bg-item py-1">
          {detail.papers.map((paper) => (
            <PaperRow key={paper.id} paper={paper} />
          ))}
        </div>
      )}
    </div>
  );
}

/** Compute: the project's queued and running runs. */
export function ComputeView({ detail }: { detail: ResearchProjectDetail }) {
  const live = detail.runs.filter(isLiveRun);
  const titles = new Map(detail.experiments.map((e) => [e.id, e.title]));
  return (
    <div className="flex flex-col gap-3">
      <h2 className="text-base font-medium">Compute</h2>
      {live.length === 0 ? (
        <EmptyState
          title="No live runs"
          description="Runs the team starts show here while they are queued or running."
        />
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Run</TableHead>
              <TableHead>Experiment</TableHead>
              <TableHead>Backend</TableHead>
              <TableHead>Status</TableHead>
              <TableHead className="text-right">Sessions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {live.map((run) => (
              <TableRow key={run.id}>
                <TableCell>
                  <span className="font-mono">{run.label}</span>
                </TableCell>
                <TableCell>{titles.get(run.experimentId) ?? "—"}</TableCell>
                <TableCell>{backendLabel(run.backend)}</TableCell>
                <TableCell>
                  <span className="flex items-center gap-1.5">
                    <StatusDot status={runDot(run.status)} size="sm" />
                    {runStatusLabel[run.status]}
                  </span>
                </TableCell>
                <TableCell className="text-right">
                  <span className="font-mono tabular-nums">
                    {run.sessionsTotal
                      ? `${run.sessionsDone} / ${run.sessionsTotal}`
                      : run.sessionsDone}
                  </span>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
    </div>
  );
}

/** A new experiment: title, the experiment it grows from, hypothesis and command. */
export function NewExperimentForm({
  projectId,
  parent,
  onCreate,
  onCancel,
  creating,
  error,
}: {
  projectId: string;
  parent?: { id: string; title: string; branchName?: string | null };
  onCreate: (input: CreateResearchExperimentInput) => void;
  onCancel: () => void;
  creating: boolean;
  error: unknown;
}) {
  const [title, setTitle] = useState("");
  const [hypothesis, setHypothesis] = useState("");
  const [command, setCommand] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!title.trim()) return;
    onCreate({
      projectId,
      title: title.trim(),
      parentId: parent?.id,
      hypothesis: hypothesis.trim() || undefined,
      command: command.trim() || undefined,
    });
  };
  return (
    <form
      aria-label="New experiment"
      className="flex flex-col gap-3 rounded-xl bg-item p-4"
      onSubmit={submit}
    >
      <div className="flex flex-col gap-0.5">
        <h2 className="text-base font-medium">New experiment</h2>
        <p className="text-sm text-muted-foreground">
          {parent
            ? `Branches from ${parent.branchName ?? parent.title}.`
            : "Starts from the project's current branch."}
        </p>
      </div>
      <FormField id="research-exp-title" label="Title">
        <Input
          id="research-exp-title"
          value={title}
          placeholder="Ask only when uncertain"
          onChange={(event) => setTitle(event.target.value)}
        />
      </FormField>
      <FormField id="research-exp-hypothesis" label="Hypothesis (optional)">
        <Textarea
          id="research-exp-hypothesis"
          rows={2}
          value={hypothesis}
          onChange={(event) => setHypothesis(event.target.value)}
        />
      </FormField>
      <FormField id="research-exp-command" label="Command (optional)">
        <Input
          id="research-exp-command"
          value={command}
          placeholder="uv run eval.py --policy ask-first"
          onChange={(event) => setCommand(event.target.value)}
        />
      </FormField>
      <ErrorNotice error={error} />
      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          type="submit"
          variant="secondary"
          size="sm"
          disabled={creating || !title.trim()}
        >
          Create experiment
        </Button>
      </div>
    </form>
  );
}
