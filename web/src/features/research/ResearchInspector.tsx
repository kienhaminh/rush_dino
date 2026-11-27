import { GitBranch, Lock } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { StatusDot } from "@/components/ui/status-dot";
import { InspectorSection } from "../build/InspectorSection";
import type {
  ResearchExperiment,
  ResearchPaper,
  ResearchProject,
  ResearchRun,
} from "./api";
import { SeriesChart } from "./ResearchCharts";
import {
  backendLabel,
  experimentStatusLabel,
  formatDelta,
  formatMetric,
  metricLabel,
  metricNames,
  runDot,
  runStatusLabel,
} from "./researchMeta";

const statusVariant = {
  planned: "outline",
  running: "default",
  done: "positive",
  failed: "destructive",
  frozen: "secondary",
} as const;

/** The right column: what the experiment tests, how it scores, and its runs and evidence. */
export function ResearchInspector({
  experiment,
  parent,
  project,
  runs,
  papers,
  onNewChild,
  onRun,
  running,
}: {
  experiment?: ResearchExperiment;
  parent?: ResearchExperiment | null;
  project?: ResearchProject;
  runs: ResearchRun[];
  papers: ResearchPaper[];
  onNewChild: () => void;
  onRun: () => void;
  running: boolean;
}) {
  if (!experiment || !project) {
    return (
      <div className="flex flex-col gap-1 p-4">
        <h2 className="text-lg font-medium">Experiment</h2>
        <p className="text-sm text-muted-foreground">
          Select or create an experiment to see its hypothesis, metrics and
          runs.
        </p>
      </div>
    );
  }
  const primary = project.primaryMetric;
  const names = metricNames(experiment.metrics, primary);
  const latestSeries = runs.find((run) => run.series.length > 0)?.series ?? [];
  return (
    <div className="flex flex-col gap-5 p-4">
      <div className="flex items-center gap-2">
        <span className="flex-1 text-sm text-subtle-foreground">
          Experiment
        </span>
        <Button size="xs" variant="ghost" onClick={onNewChild}>
          New child
        </Button>
        <Button
          size="xs"
          variant="secondary"
          onClick={onRun}
          disabled={running || !experiment.command.trim()}
          title={
            experiment.command.trim()
              ? "Ask Dino to run the command"
              : "Add a command first"
          }
        >
          Run
        </Button>
      </div>

      <div className="flex flex-col gap-1.5">
        <h2 className="text-lg leading-snug font-medium">{experiment.title}</h2>
        <div className="flex flex-wrap items-center gap-1.5 text-xs text-subtle-foreground">
          <Badge variant={statusVariant[experiment.status]}>
            {experiment.status === "frozen" ? (
              <Lock aria-hidden="true" />
            ) : null}
            {experimentStatusLabel[experiment.status]}
          </Badge>
          {experiment.branchName ? (
            <span className="flex min-w-0 items-center gap-1 font-mono">
              <GitBranch className="size-3 shrink-0" aria-hidden="true" />
              <span className="truncate">{experiment.branchName}</span>
            </span>
          ) : null}
          <span>
            from{" "}
            <code className="font-mono">
              {parent?.branchName ?? experiment.baseBranch}
            </code>
          </span>
        </div>
      </div>

      <div className="flex flex-col gap-2 rounded-xl bg-item px-3 py-2.5 text-sm">
        <b className="text-xs font-medium tracking-wide text-subtle-foreground">
          HYPOTHESIS
        </b>
        <p className="text-foreground">
          {experiment.hypothesis.trim() || (
            <span className="text-muted-foreground">
              No hypothesis yet. Ask Dino to write one.
            </span>
          )}
        </p>
        {experiment.command.trim() ? (
          <code className="block rounded-md bg-background px-2 py-1 font-mono text-xs break-all text-foreground">
            {experiment.command}
          </code>
        ) : null}
      </div>

      {names.length > 0 ? (
        <dl className="grid grid-cols-3 gap-2" aria-label="Metrics">
          {names.slice(0, 6).map((name) => {
            const value = experiment.metrics[name];
            const delta = formatDelta(value, parent?.metrics[name]);
            return (
              <div
                key={name}
                className="flex min-w-0 flex-col gap-0.5 rounded-xl bg-item px-2.5 py-2"
              >
                <dt className="truncate text-xs text-subtle-foreground">
                  {metricLabel(name)}
                </dt>
                <dd className="font-mono text-base text-foreground tabular-nums">
                  {formatMetric(value, name === primary)}
                </dd>
                {delta ? (
                  <dd
                    className="font-mono text-xs text-muted-foreground tabular-nums"
                    aria-label={`${delta} against ${parent?.title ?? "parent"}`}
                  >
                    {delta}
                  </dd>
                ) : null}
              </div>
            );
          })}
        </dl>
      ) : null}

      <InspectorSection label={`${metricLabel(primary)} over sessions`}>
        <SeriesChart
          series={latestSeries}
          label={metricLabel(primary)}
          percent
        />
      </InspectorSection>

      <InspectorSection
        label="Runs"
        action={
          <span className="text-xs text-subtle-foreground">{runs.length}</span>
        }
      >
        {runs.length === 0 ? (
          <p className="px-3 py-2 text-sm text-muted-foreground">
            No runs recorded yet.
          </p>
        ) : (
          <table className="w-full table-fixed text-xs">
            <thead className="text-subtle-foreground">
              <tr>
                <th className="w-20 px-3 py-1.5 text-left font-normal">Run</th>
                <th className="px-1 py-1.5 text-left font-normal">Backend</th>
                <th className="px-1 py-1.5 text-left font-normal">Status</th>
                <th className="w-14 px-3 py-1.5 text-right font-normal">
                  {metricLabel(primary)}
                </th>
              </tr>
            </thead>
            <tbody className="text-foreground">
              {runs.map((run) => (
                <tr key={run.id}>
                  <td className="truncate px-3 py-1.5 font-mono">
                    {run.label}
                  </td>
                  <td className="truncate px-1 py-1.5">
                    {backendLabel(run.backend)}
                  </td>
                  <td className="px-1 py-1.5">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <StatusDot status={runDot(run.status)} size="sm" />
                      <span className="truncate">
                        {runStatusLabel[run.status]}
                      </span>
                    </span>
                  </td>
                  <td className="px-3 py-1.5 text-right font-mono tabular-nums">
                    {formatMetric(run.metrics[primary], true)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </InspectorSection>

      <InspectorSection
        label="Evidence"
        action={
          <span className="text-xs text-subtle-foreground">
            {papers.length === 1 ? "1 paper" : `${papers.length} papers`}
          </span>
        }
      >
        {papers.length === 0 ? (
          <p className="px-3 py-2 text-sm text-muted-foreground">
            No papers recorded for this experiment.
          </p>
        ) : (
          papers.map((paper) => <PaperRow key={paper.id} paper={paper} />)
        )}
      </InspectorSection>
    </div>
  );
}

export function PaperRow({ paper }: { paper: ResearchPaper }) {
  return (
    <article className="flex gap-2.5 px-3 py-2 text-sm">
      <span className="mt-0.5 h-fit shrink-0 rounded-control-sm bg-background px-1 font-mono text-xs text-subtle-foreground">
        PDF
      </span>
      <div className="flex min-w-0 flex-col gap-0.5">
        {paper.url ? (
          <a
            href={paper.url}
            target="_blank"
            rel="noreferrer noopener"
            className="font-medium text-foreground hover:underline"
          >
            {paper.title}
          </a>
        ) : (
          <b className="font-medium text-foreground">{paper.title}</b>
        )}
        {paper.source ? (
          <small className="text-xs text-subtle-foreground">
            {paper.source}
          </small>
        ) : null}
        {paper.quote ? (
          <q className="text-xs text-muted-foreground">{paper.quote}</q>
        ) : null}
      </div>
    </article>
  );
}
