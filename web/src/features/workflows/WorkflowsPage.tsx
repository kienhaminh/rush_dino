import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AlertCircle,
  Bot,
  Check,
  ChevronDown,
  ChevronUp,
  Clock3,
  GitBranch,
  Pause,
  PenLine,
  Play,
  RefreshCw,
  RotateCcw,
  Square,
  Trash2,
  Workflow as WorkflowIcon,
} from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { Textarea } from "@/components/ui/textarea";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { messageOf } from "../../lib/http";
import type {
  WorkflowAttempt,
  WorkflowDetail,
  WorkflowGraph as WorkflowGraphData,
  WorkflowNode,
  WorkflowSummary,
  WorkflowTemplateDetail,
  NodeValidationReport,
} from "./api";
import { workflowKeys, workflowsApi } from "./api";
import { TemplateInputFields } from "./TemplateInputForm";
import {
  collectTemplateInput,
  initialTemplateInput,
  setTemplateInputValue,
  templateInputForm,
} from "./template-input-model";
import type { NodeStatus } from "./WorkflowGraph";
import { NodeKindMark, NodeStatusIcon, WorkflowGraph } from "./WorkflowGraph";
import { nodeTitle, statusLabel } from "./workflow-node-model";
import { WorkflowPopup } from "./WorkflowPopup";
import { formatUsd, parseBudgetUsd } from "../../lib/budget";
import "./workflows.css";

type HubTab = "workflows" | "node" | "criteria";

function prettyStatus(state: string) {
  const labels: Record<string, string> = {
    queued: "Draft",
    executing: "Running",
    waiting_for_input: "Paused",
    completed: "Completed",
    failed: "Failed",
    cancelling: "Cancelling",
    cancelled: "Cancelled",
    unknown: "Needs attention",
  };
  return labels[state] ?? state.replaceAll("_", " ");
}

function statusVariant(
  state: string,
): "default" | "secondary" | "outline" | "destructive" {
  if (state === "completed") return "secondary";
  if (state === "failed" || state === "unknown") return "destructive";
  if (state === "executing") return "default";
  return "outline";
}

function stateTone(state: string) {
  if (state === "executing" || state === "cancelling") return "running";
  if (state === "waiting_for_input") return "waiting";
  if (state === "failed" || state === "unknown" || state === "cancelled")
    return "failed";
  if (state === "completed") return "succeeded";
  return "pending";
}

function formatDuration(milliseconds: number) {
  const seconds = Math.max(0, Math.round(milliseconds / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

function nodeDurations(detail: WorkflowDetail) {
  const durations = new Map<string, string>();
  for (const node of detail.graph.nodes) {
    const attempt = latestAttempt(detail, node.id);
    if (!attempt) continue;
    const started = Date.parse(attempt.startedAt);
    const finished = attempt.completedAt
      ? Date.parse(attempt.completedAt)
      : Date.now();
    if (!Number.isNaN(started) && !Number.isNaN(finished))
      durations.set(node.id, formatDuration(finished - started));
  }
  return durations;
}

function commandIcon(action: string) {
  if (action === "start" || action === "resume")
    return <Play data-icon="inline-start" />;
  if (action === "pause") return <Pause data-icon="inline-start" />;
  if (action === "cancel") return <Square data-icon="inline-start" />;
  if (action === "retry") return <RotateCcw data-icon="inline-start" />;
  return <RefreshCw data-icon="inline-start" />;
}

function commandLabel(action: string) {
  return (
    (
      {
        start: "Start",
        pause: "Pause",
        resume: "Resume",
        retry: "Retry",
        cancel: "Cancel",
        reconcile: "Discard lost result",
      } as Record<string, string>
    )[action] ?? action
  );
}

function nodeStatuses(detail: WorkflowDetail) {
  const statuses = new Map<string, NodeStatus>();
  for (const node of detail.graph.nodes) {
    const attempts = detail.attempts
      .filter(
        (attempt) =>
          attempt.nodeId === node.id &&
          attempt.revisionId === detail.revisionId,
      )
      .sort((left, right) => left.ordinal - right.ordinal);
    const successful = attempts.some(
      (attempt) => attempt.status === "succeeded",
    );
    const latest = attempts.at(-1);
    const status: NodeStatus = successful
      ? "succeeded"
      : latest?.status === "running"
        ? "running"
        : latest?.status === "failed"
          ? "failed"
          : latest?.status === "unknown"
            ? "waiting"
            : "pending";
    statuses.set(node.id, status);
  }
  return statuses;
}

function latestAttempt(detail: WorkflowDetail, nodeId: string) {
  return detail.attempts
    .filter(
      (attempt) =>
        attempt.nodeId === nodeId && attempt.revisionId === detail.revisionId,
    )
    .sort((left, right) => right.ordinal - left.ordinal)[0];
}

function displayTime(value?: string | null) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? value : date.toLocaleString();
}

function parseOutput(value: string | null) {
  if (value == null) return null;
  try {
    return JSON.parse(value) as unknown;
  } catch {
    return value;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === "object" && !Array.isArray(value));
}

function humanizeKey(value: string) {
  return value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll(/[_.-]+/g, " ")
    .replace(/^\s+|\s+$/g, "")
    .replace(/^\w/, (character) => character.toUpperCase());
}

function StructuredValue({
  value,
  emptyLabel = "No data was provided.",
}: {
  value: unknown;
  emptyLabel?: string;
}) {
  if (isRecord(value)) {
    const fields = Object.entries(value);
    return fields.length ? (
      <dl className="workflow-data-fields">
        {fields.map(([key, fieldValue]) => (
          <div className="workflow-data-field" key={key}>
            <dt>{humanizeKey(key)}</dt>
            <dd>
              <StructuredValue value={fieldValue} />
            </dd>
          </div>
        ))}
      </dl>
    ) : (
      <p className="workflow-muted">{emptyLabel}</p>
    );
  }
  if (Array.isArray(value)) {
    return value.length ? (
      <ul className="workflow-data-list">
        {value.map((item, index) => (
          <li key={index}>
            <StructuredValue value={item} />
          </li>
        ))}
      </ul>
    ) : (
      <p className="workflow-muted">No items.</p>
    );
  }
  if (value === null || value === undefined)
    return <span className="workflow-data-null">No value</span>;
  if (typeof value === "boolean") return <span>{value ? "Yes" : "No"}</span>;
  return <span className="workflow-data-text">{String(value)}</span>;
}

function workflowTargetState(
  detail: WorkflowDetail,
): { text: string; tone: "warn" | "danger" } | null {
  const verification = latestAttempt(detail, "__verify");
  if (verification?.status === "failed") {
    return {
      text: `Verification failed: ${verification.error || "the Workflow criteria were not verified."}`,
      tone: "danger",
    };
  }
  if (detail.state === "waiting_for_input") {
    const reasons: Record<string, string> = {
      paused: "This Workflow is paused.",
      budget_exhausted:
        "Paused: a daily spend cap or this Workflow's budget was reached. Resume after the cap resets or is raised.",
      kill_switch:
        "Paused by the master switch. Turning it on resumes this Workflow.",
      auto_paused_failures: "Paused after repeated failures.",
    };
    return {
      text:
        reasons[detail.reason] ??
        `Waiting for input: ${detail.reason.replaceAll("_", " ")}.`,
      tone: "warn",
    };
  }
  if (detail.state === "failed")
    return {
      text: "This Workflow failed. Review the failed step and its latest attempt.",
      tone: "danger",
    };
  if (detail.state === "unknown")
    return {
      text: "The last run may have finished without reporting its result. Check the result before retrying.",
      tone: "danger",
    };
  return null;
}

function WorkflowsList({
  items,
  selectedId,
  onSelect,
  pending,
  error,
  onRetry,
  compact = false,
  progress,
}: {
  items: WorkflowSummary[];
  selectedId?: string;
  onSelect: (id: string) => void;
  pending: boolean;
  error: unknown;
  onRetry: () => void;
  compact?: boolean;
  progress?: string;
}) {
  if (pending) {
    return (
      <div className="workflow-list-state" role="status">
        <Spinner /> Loading workflows…
      </div>
    );
  }
  if (error) {
    return (
      <div className="workflow-list-state workflow-list-error">
        <Alert variant="destructive">
          <AlertCircle />
          <AlertTitle>Unable to load workflows</AlertTitle>
          <AlertDescription>{messageOf(error)}</AlertDescription>
        </Alert>
        <Button variant="outline" size="sm" onClick={onRetry}>
          Try again
        </Button>
      </div>
    );
  }
  if (!items.length) {
    return (
      <Empty className="workflow-empty">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <WorkflowIcon />
          </EmptyMedia>
          <EmptyTitle>No workflows yet</EmptyTitle>
          <EmptyDescription>
            Workflows created in chat will appear here with their execution
            graph and history.
          </EmptyDescription>
        </EmptyHeader>
      </Empty>
    );
  }
  if (compact) {
    return (
      <div className="workflow-list compact" aria-label="Workflows">
        {items.map((item) => {
          const current = selectedId === item.workflowId;
          return (
            <button
              type="button"
              className={`workflow-list-item${current ? " current" : ""}`}
              key={item.workflowId}
              aria-current={current || undefined}
              onClick={() => onSelect(item.workflowId)}
            >
              <i className={`workflow-state-dot ${stateTone(item.state)}`} />
              <span className="workflow-list-copy">
                <span className="workflow-list-title">{item.objective}</span>
                <span className="workflow-list-meta">
                  {prettyStatus(item.state)}
                  {current && progress ? ` · ${progress}` : ""}
                </span>
              </span>
            </button>
          );
        })}
      </div>
    );
  }
  return (
    <div className="workflow-list" aria-label="Workflows">
      {items.map((item) => (
        <button
          type="button"
          className={`workflow-list-item${selectedId === item.workflowId ? " current" : ""}`}
          key={item.workflowId}
          onClick={() => onSelect(item.workflowId)}
        >
          <span className="workflow-list-icon">
            <WorkflowIcon aria-hidden="true" />
          </span>
          <span className="workflow-list-copy">
            <span className="workflow-list-title">{item.objective}</span>
            <span className="workflow-list-meta">
              Updated {displayTime(item.updatedAt)}
            </span>
          </span>
          <Badge variant={statusVariant(item.state)}>
            {prettyStatus(item.state)}
          </Badge>
        </button>
      ))}
    </div>
  );
}

function attemptStatusLabel(status: string) {
  if (status === "succeeded") return "Done";
  if (status === "unknown") return "Needs review";
  return prettyStatus(status);
}

function NodeChip({
  detail,
  nodeId,
  statuses,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  nodeId: string;
  statuses: Map<string, NodeStatus>;
  onSelectNode: (nodeId: string) => void;
}) {
  const known = detail.graph.nodes.some((node) => node.id === nodeId);
  if (!known)
    return <span className="workflow-chip">{humanizeKey(nodeId)}</span>;
  return (
    <button
      type="button"
      className="workflow-chip"
      title={nodeTitle({ id: nodeId })}
      onClick={() => onSelectNode(nodeId)}
    >
      <i
        className={`workflow-status-dot ${statuses.get(nodeId) ?? "pending"}`}
      />
      <span>{nodeTitle({ id: nodeId })}</span>
    </button>
  );
}

function NodePanel({
  detail,
  node,
  status,
  statuses,
  durations,
  attempt,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  node: WorkflowNode;
  status: NodeStatus;
  statuses: Map<string, NodeStatus>;
  durations: Map<string, string>;
  attempt?: WorkflowAttempt;
  onSelectNode: (nodeId: string) => void;
}) {
  const output = parseOutput(attempt?.output ?? null);
  const history = detail.attempts
    .filter(
      (item) =>
        item.nodeId === node.id && item.revisionId === detail.revisionId,
    )
    .sort((left, right) => left.ordinal - right.ordinal);
  const downstream = detail.graph.nodes.filter((item) =>
    item.dependsOn.includes(node.id),
  );
  const duration = durations.get(node.id);
  const timeLimit =
    node.timeoutSeconds >= 3600
      ? `${Math.round(node.timeoutSeconds / 3600)} hr`
      : node.timeoutSeconds % 60 === 0
        ? `${node.timeoutSeconds / 60} min`
        : `${node.timeoutSeconds} sec`;
  const assignmentState =
    status === "running"
      ? `Working${duration ? ` · ${duration}` : ""}`
      : status === "succeeded"
        ? `Completed${duration ? ` · ${duration}` : ""}`
        : statusLabel(status);
  return (
    <div className="workflow-node-panel">
      <div className="workflow-node-panel-heading">
        <NodeStatusIcon status={status} />
        <h3 title={node.id}>{nodeTitle(node)}</h3>
        <span className={`workflow-pill ${status}`}>{statusLabel(status)}</span>
        <span
          className="workflow-node-attempt"
          title={`Time limit: up to ${timeLimit}`}
        >
          Attempt {attempt?.ordinal ?? 0} of {node.maxAttempts}
        </span>
      </div>
      <div className="workflow-node-assignment">
        <NodeKindMark node={node} />
        <div>
          <b>
            {node.capability === "function"
              ? "Function"
              : node.capability === "script"
                ? "Script"
                : node.agentId
                  ? `${node.capability === "agent_session" ? "Agent session" : "Agent task"} · ${humanizeKey(node.agentId)}`
                  : node.capability === "agent_session"
                    ? "Agent session"
                    : "Agent task"}
          </b>
          <span>
            {node.capability === "function"
              ? `Runs locally, no agent · ${node.function || "function"}`
              : node.capability === "script"
                ? "Runs the pinned script"
                : "Assigned to this step"}
          </span>
        </div>
        <span
          className={`workflow-node-assignment-state${status === "running" ? " active" : ""}`}
        >
          {assignmentState}
        </span>
      </div>
      {attempt?.error ? (
        <Alert variant="destructive" className="workflow-attempt-error">
          <AlertCircle />
          <AlertTitle>Step failed</AlertTitle>
          <AlertDescription>{attempt.error}</AlertDescription>
        </Alert>
      ) : null}
      {status === "waiting" ? (
        <div className="workflow-askbox" role="status">
          <Clock3 aria-hidden="true" />
          <span>
            The executor did not confirm whether this attempt finished. Check
            the workflow result before retrying.
          </span>
        </div>
      ) : null}
      {node.instructions ? (
        <p className="workflow-node-instructions">{node.instructions}</p>
      ) : null}
      {node.covers.length ? (
        <div className="workflow-chip-row">
          <span className="workflow-chip-label">Covers</span>
          {node.covers.map((cover) => (
            <span className="workflow-chip" key={cover} title={cover}>
              <span>{cover}</span>
            </span>
          ))}
        </div>
      ) : null}
      <section className="workflow-node-io">
        <h4>Takes in</h4>
        {node.inputs.length ? (
          node.inputs.map((input) => {
            const source = node.dependsOn.find((dependency) =>
              detail.graph.nodes
                .find((item) => item.id === dependency)
                ?.outputs.includes(input),
            );
            return (
              <div className="workflow-io-row" key={input}>
                <span className="workflow-io-arrow">←</span>
                <span className="workflow-io-name">{humanizeKey(input)}</span>
                {source ? (
                  <>
                    <span className="workflow-io-from">from</span>
                    <NodeChip
                      detail={detail}
                      nodeId={source}
                      statuses={statuses}
                      onSelectNode={onSelectNode}
                    />
                  </>
                ) : null}
              </div>
            );
          })
        ) : node.dependsOn.length ? (
          <div className="workflow-io-row">
            <span className="workflow-io-arrow">←</span>
            <span className="workflow-io-from">after</span>
            {node.dependsOn.map((dependency) => (
              <NodeChip
                key={dependency}
                detail={detail}
                nodeId={dependency}
                statuses={statuses}
                onSelectNode={onSelectNode}
              />
            ))}
          </div>
        ) : (
          <div className="workflow-io-row workflow-muted">
            Nothing · this step starts the Workflow
          </div>
        )}
        <h4>Produces</h4>
        {node.outputs.length ? (
          node.outputs.map((value) => {
            const consumers = downstream.filter((item) =>
              item.inputs.includes(value),
            );
            return (
              <div className="workflow-io-row" key={value}>
                <span className="workflow-io-arrow">→</span>
                <span className="workflow-io-name">{humanizeKey(value)}</span>
                {consumers.length ? (
                  <>
                    <span className="workflow-io-from">for</span>
                    {consumers.map((consumer) => (
                      <NodeChip
                        key={consumer.id}
                        detail={detail}
                        nodeId={consumer.id}
                        statuses={statuses}
                        onSelectNode={onSelectNode}
                      />
                    ))}
                  </>
                ) : (
                  <span className="workflow-io-from">· final result</span>
                )}
              </div>
            );
          })
        ) : (
          <div className="workflow-io-row workflow-muted">
            No named outputs.
          </div>
        )}
      </section>
      {attempt?.output ? (
        <section
          className="workflow-attempt-data workflow-latest-result"
          aria-label="Latest result"
        >
          <h4 className="workflow-data-caption">Latest result</h4>
          <StructuredValue value={output} />
        </section>
      ) : null}
      {attempt ? (
        <div className="workflow-attempt-data">
          <span className="workflow-data-caption">Latest input</span>
          <StructuredValue value={attempt.input} />
        </div>
      ) : null}
      <div className="workflow-node-facts">
        <div>
          <span>Attempts</span>
          <b>
            {attempt?.ordinal ?? 0} of {node.maxAttempts}
          </b>
        </div>
        <div>
          <span>Time limit</span>
          <b>{timeLimit}</b>
        </div>
        <div>
          <span>Started</span>
          <b>{displayTime(attempt?.startedAt)}</b>
        </div>
        <div>
          <span>Finished</span>
          <b>{displayTime(attempt?.completedAt)}</b>
        </div>
      </div>
      {node.capability === "script" && node.script?.source ? (
        <details className="workflow-panel-section">
          <summary className="cursor-pointer font-medium">
            Script source
          </summary>
          <pre className="mt-2 max-h-80 overflow-auto whitespace-pre-wrap rounded-md bg-muted/40 p-3 font-mono text-xs">
            {node.script.source}
          </pre>
        </details>
      ) : null}
      {node.validator?.criteria.length ? (
        <section className="workflow-panel-section">
          <h4>Step validation criteria</h4>
          <ul className="list-disc space-y-1 pl-5 text-sm">
            {node.validator.criteria.map((criterion) => (
              <li key={criterion}>{criterion}</li>
            ))}
          </ul>
        </section>
      ) : null}
      {attempt?.nodeValidation ? (
        <NodeValidationReportPanel report={attempt.nodeValidation} />
      ) : null}
      {attempt?.scriptExecutions?.length || attempt?.scriptExecutionId ? (
        <details className="workflow-panel-section">
          <summary className="cursor-pointer font-medium">
            Child script executions ({attempt.scriptExecutions?.length ?? 1})
          </summary>
          <div className="mt-2 space-y-2">
            {(attempt.scriptExecutions?.length
              ? attempt.scriptExecutions
              : [
                  {
                    stage: "script",
                    executionId: attempt.scriptExecutionId ?? "",
                    state: attempt.status,
                  },
                ]
            ).map((execution) => (
              <div
                key={`${execution.stage}-${execution.executionId}`}
                className="workflow-attempt-card"
              >
                <b>{humanizeKey(execution.stage)}</b>
                <p className="workflow-muted">
                  {prettyStatus(execution.state ?? "unknown")}
                </p>
                <code>{execution.executionId}</code>
              </div>
            ))}
          </div>
        </details>
      ) : null}
      <section className="workflow-panel-section">
        <h4>Attempt history</h4>
        {history.length ? (
          history.map((item) => (
            <article className="workflow-attempt-card" key={item.attemptId}>
              <div className="workflow-attempt-card-heading">
                <span
                  className={`workflow-pill ${
                    item.status === "succeeded"
                      ? "succeeded"
                      : item.status === "failed"
                        ? "failed"
                        : item.status === "running"
                          ? "running"
                          : item.status === "unknown"
                            ? "waiting"
                            : "pending"
                  }`}
                >
                  {attemptStatusLabel(item.status)}
                </span>
                <b>Attempt {item.ordinal}</b>
                <span className="workflow-attempt-time">
                  {displayTime(item.startedAt)}
                </span>
              </div>
              {item.error ? (
                <p className="workflow-attempt-card-error">
                  <AlertCircle aria-hidden="true" />
                  <span>{item.error}</span>
                </p>
              ) : null}
              <details>
                <summary>Input</summary>
                <StructuredValue value={item.input} />
              </details>
              {item.output !== null ? (
                <details>
                  <summary>Result</summary>
                  <StructuredValue value={parseOutput(item.output)} />
                </details>
              ) : null}
              {item.nodeValidation ? (
                <NodeValidationReportPanel report={item.nodeValidation} />
              ) : null}
              {item.scriptExecutions?.length ? (
                <div className="workflow-attempt-data">
                  <span className="workflow-data-caption">
                    Child script executions
                  </span>
                  {item.scriptExecutions.map((execution) => (
                    <p
                      key={`${execution.stage}-${execution.executionId}`}
                      className="workflow-muted"
                    >
                      {humanizeKey(execution.stage)} ·{" "}
                      {prettyStatus(execution.state ?? "unknown")} ·{" "}
                      <code>{execution.executionId}</code>
                    </p>
                  ))}
                </div>
              ) : null}
              {item.completedAt ? (
                <p className="workflow-muted">
                  Finished {displayTime(item.completedAt)}
                </p>
              ) : null}
            </article>
          ))
        ) : (
          <p className="workflow-muted">No attempts yet.</p>
        )}
      </section>
      <div className="workflow-attempt-footer">
        Workflow version {detail.workflowVersion} · Attempt{" "}
        {attempt?.ordinal ?? 0}
      </div>
    </div>
  );
}

type VerificationReport = {
  passed: boolean;
  summary: string;
  criteria: {
    criterion: string;
    passed: boolean;
    evidence: { nodeId: string; quote: string }[];
  }[];
};

function readVerificationReport(
  output: string | null | undefined,
): VerificationReport | null {
  if (!output) return null;
  try {
    const value = JSON.parse(output);
    if (
      typeof value?.passed !== "boolean" ||
      typeof value.summary !== "string" ||
      !Array.isArray(value.criteria) ||
      !value.criteria.every(
        (item: VerificationReport["criteria"][number]) =>
          item &&
          typeof item.criterion === "string" &&
          typeof item.passed === "boolean" &&
          Array.isArray(item.evidence) &&
          item.evidence.every(
            (source) =>
              source &&
              typeof source.nodeId === "string" &&
              typeof source.quote === "string",
          ),
      )
    )
      return null;
    return value;
  } catch {
    return null;
  }
}

function NodeValidationReportPanel({
  report,
}: {
  report: NodeValidationReport;
}) {
  return (
    <section
      className="workflow-panel-section"
      aria-label="Node validation report"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h4>Validation report</h4>
        <Badge variant={report.passed ? "secondary" : "destructive"}>
          {report.passed ? "Passed" : "Failed"}
        </Badge>
      </div>
      <p>{report.summary}</p>
      {report.criteria.length ? (
        <ul className="mt-2 space-y-2">
          {report.criteria.map((item, index) => (
            <li
              key={`${index}-${item.criterion}`}
              className="rounded-md bg-muted/30 p-2"
            >
              <p className="text-sm">
                {item.passed ? "✓" : "×"} {item.criterion}
              </p>
              {item.evidence.length ? (
                <ul className="mt-1 space-y-1 pl-4 text-xs text-muted-foreground">
                  {item.evidence.map((evidence, evidenceIndex) => (
                    <li key={`${evidence.nodeId}-${evidenceIndex}`}>
                      {humanizeKey(evidence.nodeId)}: <q>{evidence.quote}</q>
                    </li>
                  ))}
                </ul>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

function CriteriaPanel({
  detail,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  onSelectNode: (nodeId: string) => void;
}) {
  const verification = latestAttempt(detail, "__verify");
  const report =
    readVerificationReport(verification?.output) ??
    verification?.nodeValidation ??
    null;
  const verificationFailed = verification?.status === "failed";
  return (
    <div className="workflow-criteria-panel">
      {verificationFailed ? (
        <Alert variant="destructive" className="workflow-verification-error">
          <AlertCircle />
          <AlertTitle>Completion verification failed</AlertTitle>
          <AlertDescription>
            {verification.error || "The Workflow criteria were not verified."}
          </AlertDescription>
        </Alert>
      ) : detail.state === "completed" ? (
        <Alert className="workflow-verification-success">
          <Check />
          <AlertTitle>Workflow completed</AlertTitle>
          <AlertDescription>
            All steps and completion verification succeeded.
          </AlertDescription>
        </Alert>
      ) : null}
      {report ? (
        <section
          className="workflow-verification-summary"
          aria-label="Verification summary"
        >
          <h4>Verification summary</h4>
          <p>{report.summary}</p>
        </section>
      ) : (
        <p className="workflow-muted">
          {verification?.output
            ? "The completion check could not be read, so its criteria remain unverified."
            : "No verification report is available yet."}
        </p>
      )}
      {detail.graph.criteria.length ? (
        detail.graph.criteria.map((criterion, index) => {
          const matches =
            report?.criteria.filter((item) => item.criterion === criterion) ??
            [];
          const result = matches.length === 1 ? matches[0] : undefined;
          return (
            <article
              className="workflow-criterion"
              key={`${index}-${criterion}`}
            >
              <NodeStatusIcon
                status={
                  result ? (result.passed ? "succeeded" : "failed") : "pending"
                }
              />
              <div className="workflow-criterion-copy">
                <p className="workflow-criterion-title">{criterion}</p>
                <p
                  className={`workflow-criterion-result${result ? (result.passed ? " met" : " unmet") : ""}`}
                >
                  {result
                    ? result.passed
                      ? "Met"
                      : "Not met"
                    : "Not verified"}
                </p>
                {result?.evidence.map((source, sourceIndex) => (
                  <div
                    className="workflow-criterion-evidence"
                    key={sourceIndex}
                  >
                    <blockquote>{source.quote}</blockquote>
                    {detail.graph.nodes.some(
                      (node) => node.id === source.nodeId,
                    ) ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="xs"
                        aria-label={`Open node ${source.nodeId}`}
                        onClick={() => onSelectNode(source.nodeId)}
                      >
                        Open {humanizeKey(source.nodeId)}
                      </Button>
                    ) : (
                      <span className="workflow-muted">
                        Source step unavailable
                      </span>
                    )}
                  </div>
                ))}
                {result && !result.evidence.length ? (
                  <p className="workflow-muted">No evidence was supplied.</p>
                ) : null}
              </div>
            </article>
          );
        })
      ) : (
        <p className="workflow-muted">
          No acceptance criteria were attached to this revision.
        </p>
      )}
      {verification ? (
        <section className="workflow-verification-attempt">
          <p className="workflow-muted">
            Verification attempt {verification.ordinal} ·{" "}
            {prettyStatus(verification.status)}
            {verification.completedAt
              ? ` · ${displayTime(verification.completedAt)}`
              : ""}
          </p>
        </section>
      ) : null}
      {detail.graph.specs?.length ? (
        <section className="workflow-spec-links">
          <h4>Linked Specs</h4>
          {detail.graph.specs.map((spec) => (
            <div
              className="workflow-spec-row"
              key={`${spec.slug}-${spec.revision}`}
            >
              <GitBranch aria-hidden="true" />
              <span>{spec.slug}</span>
              <Badge variant="outline">rev {spec.revision}</Badge>
            </div>
          ))}
        </section>
      ) : null}
      <p className="workflow-verification-note">
        {detail.graph.validator
          ? "Completion verification: the pinned script checks every Workflow criterion against accepted outputs. Open a source node to inspect its evidence."
          : "Completion verification: model assessment with source quotes. Open the source node to inspect its full output."}
      </p>
    </div>
  );
}

export function WorkflowsPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState<HubTab>("node");
  const [hubOpen, setHubOpen] = useState(true);
  const [commandError, setCommandError] = useState<string | null>(null);
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [templateName, setTemplateName] = useState("");
  const [templateDetail, setTemplateDetail] =
    useState<WorkflowTemplateDetail | null>(null);
  const [templateInput, setTemplateInput] = useState<Record<string, unknown>>(
    {},
  );
  const [templateBudget, setTemplateBudget] = useState("");
  const [templateError, setTemplateError] = useState<string | null>(null);
  const [templateInvalidControlId, setTemplateInvalidControlId] = useState<
    string | null
  >(null);
  const [reviseOpen, setReviseOpen] = useState(false);
  const [confirmAction, setConfirmAction] = useState<
    "cancel" | "reconcile" | "delete" | null
  >(null);
  const [revisionObjective, setRevisionObjective] = useState("");
  const [revisionCriteria, setRevisionCriteria] = useState("");
  const [revisionNodeInstructions, setRevisionNodeInstructions] = useState<
    Record<string, string>
  >({});
  const list = useQuery({
    queryKey: workflowKeys.all,
    queryFn: ({ signal }) => workflowsApi.list(signal),
    refetchOnMount: "always",
    refetchInterval: 5000,
  });
  const detail = useQuery({
    queryKey: workflowKeys.detail(id ?? ""),
    queryFn: ({ signal }) => workflowsApi.get(id ?? "", signal),
    enabled: Boolean(id),
    refetchInterval: (query) => {
      const state = query.state.data?.state;
      return state === "queued" ||
        state === "executing" ||
        state === "cancelling"
        ? 2000
        : false;
    },
  });
  const templates = useQuery({
    queryKey: ["workflow-templates", detail.data?.projectId ?? "operator"],
    staleTime: 0,
    queryFn: ({ signal }) =>
      workflowsApi.templatesList(detail.data?.projectId ?? undefined, signal),
    enabled: templatesOpen && Boolean(id) && Boolean(detail.data),
  });
  const command = useMutation({
    mutationFn: ({
      action,
      graph,
    }: {
      action: string;
      graph?: WorkflowGraphData;
    }) => {
      if (!id || !detail.data)
        throw new Error("Workflow details are unavailable.");
      return workflowsApi.command(id, {
        action,
        commandId:
          globalThis.crypto?.randomUUID?.() ??
          `workflow-${Date.now()}-${Math.random().toString(36).slice(2)}`,
        expectedVersion: detail.data.workflowVersion,
        ...(graph ? { graph } : {}),
      });
    },
    onMutate: () => setCommandError(null),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: workflowKeys.all }),
        id
          ? client.invalidateQueries({ queryKey: workflowKeys.detail(id) })
          : Promise.resolve(),
      ]);
    },
    onError: async (error) => {
      setCommandError(messageOf(error));
      await Promise.all([
        client.invalidateQueries({ queryKey: workflowKeys.all }),
        id
          ? client.invalidateQueries({ queryKey: workflowKeys.detail(id) })
          : Promise.resolve(),
      ]);
    },
  });
  const removal = useMutation({
    mutationFn: ({
      workflowId,
      version,
    }: {
      workflowId: string;
      version: number;
    }) => workflowsApi.remove(workflowId, version),
    onMutate: () => setCommandError(null),
    onSuccess: async (_result, { workflowId }) => {
      await client.cancelQueries({ queryKey: workflowKeys.detail(workflowId) });
      client.removeQueries({ queryKey: workflowKeys.detail(workflowId) });
      setConfirmAction(null);
      if (id === workflowId) navigate("/executions", { replace: true });
      await Promise.all([
        client.invalidateQueries({ queryKey: workflowKeys.all }),
        client.invalidateQueries({ queryKey: ["projects"] }),
      ]);
    },
    onError: async (error, { workflowId }) => {
      setCommandError(messageOf(error));
      await client.invalidateQueries({
        queryKey: workflowKeys.detail(workflowId),
      });
    },
  });
  const templateCommand = useMutation({
    mutationFn: (body: Record<string, unknown>) =>
      workflowsApi.templateCommand({
        ...body,
        commandId:
          globalThis.crypto?.randomUUID?.() ??
          `template-${Date.now()}-${Math.random().toString(36).slice(2)}`,
        ...(detail.data?.projectId ? { projectId: detail.data.projectId } : {}),
      }),
    onMutate: () => setTemplateError(null),
    onError: (error) => setTemplateError(messageOf(error)),
    onSuccess: async (result, variables) => {
      if (variables.action === "template_save") {
        setTemplateName("");
        await client.invalidateQueries({ queryKey: ["workflow-templates"] });
      }
      if (
        variables.action === "template_run" &&
        typeof result.workflowId === "string"
      ) {
        setTemplatesOpen(false);
        setTemplateDetail(null);
        navigate(`/workflows/${encodeURIComponent(result.workflowId)}`);
      }
    },
  });
  const templateGet = useMutation({
    mutationFn: ({
      templateId,
      version,
    }: {
      templateId: string;
      version: number;
    }) =>
      workflowsApi.templateCommand({
        action: "template_get",
        templateId,
        version,
        commandId:
          globalThis.crypto?.randomUUID?.() ??
          `template-get-${Date.now()}-${Math.random().toString(36).slice(2)}`,
        ...(detail.data?.projectId ? { projectId: detail.data.projectId } : {}),
      }),
    onSuccess: (result) => {
      const value = result as unknown as WorkflowTemplateDetail;
      setTemplateDetail(value);
      setTemplateInput(
        initialTemplateInput(
          value.graph.input,
          templateInputForm(value.inputSchema),
        ),
      );
      setTemplateError(null);
      setTemplateInvalidControlId(null);
    },
    onError: (error) => setTemplateError(messageOf(error)),
  });
  const statuses = useMemo(
    () =>
      detail.data ? nodeStatuses(detail.data) : new Map<string, NodeStatus>(),
    [detail.data],
  );
  const selectedNode =
    detail.data?.graph.nodes.find((node) => node.id === selectedNodeId) ?? null;
  const effectiveNode =
    selectedNode ??
    detail.data?.graph.nodes.find(
      (node) =>
        statuses.get(node.id) === "failed" ||
        statuses.get(node.id) === "running" ||
        statuses.get(node.id) === "waiting",
    ) ??
    detail.data?.graph.nodes[0] ??
    null;
  const durations = useMemo(
    () =>
      detail.data ? nodeDurations(detail.data) : new Map<string, string>(),
    [detail.data],
  );
  const targetState = detail.data ? workflowTargetState(detail.data) : null;
  const graphNodes = detail.data?.graph.nodes ?? [];
  const agentCount = graphNodes.filter(
    (node) =>
      node.capability === "agent" || node.capability === "agent_session",
  ).length;
  const scriptCount = graphNodes.filter(
    (node) => node.capability === "script",
  ).length;
  const functionCount = graphNodes.filter(
    (node) => node.capability === "function",
  ).length;
  const doneCount = graphNodes.filter(
    (node) => statuses.get(node.id) === "succeeded",
  ).length;
  const selectNode = (nodeId: string) => {
    setSelectedNodeId(nodeId);
    setActiveTab("node");
    setHubOpen(true);
  };
  const attempt =
    effectiveNode && detail.data
      ? latestAttempt(detail.data, effectiveNode.id)
      : undefined;
  const templateForm = templateDetail
    ? templateInputForm(templateDetail.inputSchema)
    : null;
  const runTemplate = () => {
    if (!templateDetail || !templateForm) return;
    const collected = collectTemplateInput(templateForm, templateInput);
    if (collected.error) {
      setTemplateError(collected.error);
      setTemplateInvalidControlId(collected.focusId ?? null);
      if (collected.focusId) {
        window.requestAnimationFrame(() => {
          document.getElementById(collected.focusId!)?.focus();
        });
      }
      return;
    }
    const budgetUsd = parseBudgetUsd(templateBudget);
    if (budgetUsd === undefined) {
      setTemplateError("Budget must be a positive USD amount.");
      setTemplateInvalidControlId("workflow-template-budget");
      return;
    }
    setTemplateInvalidControlId(null);
    templateCommand.mutate({
      action: "template_run",
      templateId: templateDetail.templateId,
      version: templateDetail.version,
      input: collected.input ?? {},
      ...(budgetUsd === null ? {} : { budgetUsd }),
    });
  };

  const selectWorkflow = (workflowId: string) => {
    setSelectedNodeId(null);
    setCommandError(null);
    navigate(`/workflows/${encodeURIComponent(workflowId)}`);
  };

  if (!id) {
    return (
      <ScrollArea
        className="min-h-0 flex-1 overflow-hidden"
        viewportProps={{
          className: "page workflow-list-page",
          render: <main />,
        }}
      >
        <div className="workflow-page-heading">
          <div>
            <h1>Execution history</h1>
            <p>Track runs, inspect each step, and review execution evidence.</p>
          </div>
          <Button
            variant="outline"
            onClick={() => void list.refetch()}
            disabled={list.isFetching}
          >
            {list.isFetching ? (
              <Spinner data-icon="inline-start" />
            ) : (
              <RefreshCw data-icon="inline-start" />
            )}
            Refresh
          </Button>
        </div>
        <WorkflowsList
          items={list.data?.items ?? []}
          onSelect={selectWorkflow}
          pending={list.isPending}
          error={list.error}
          onRetry={() => void list.refetch()}
        />
      </ScrollArea>
    );
  }

  return (
    <main className="workflow-detail-page" data-details-open={hubOpen}>
      {detail.isPending ? (
        <div className="workflow-detail-state" role="status">
          <Spinner /> Loading workflow…
        </div>
      ) : detail.isError ? (
        <div className="workflow-detail-error">
          <Alert variant="destructive">
            <AlertCircle />
            <AlertTitle>Unable to load this workflow</AlertTitle>
            <AlertDescription>{messageOf(detail.error)}</AlertDescription>
          </Alert>
          <div className="workflow-error-actions">
            <Button
              variant="outline"
              onClick={() => void detail.refetch()}
              disabled={detail.isFetching}
            >
              Try again
            </Button>
            <Button
              variant="ghost"
              nativeButton={false}
              render={<Link to="/executions" />}
            >
              Back to execution history
            </Button>
          </div>
        </div>
      ) : detail.data ? (
        <>
          <div className="workflow-canvas-stage" data-details-open={hubOpen}>
            <WorkflowGraph
              key={`${detail.data.workflowId}:${detail.data.revisionId}`}
              graph={detail.data.graph}
              statuses={statuses}
              durations={durations}
              selectedNodeId={effectiveNode?.id ?? null}
              onSelectNode={selectNode}
              summary={
                <>
                  <span>
                    <Bot aria-hidden="true" />
                    {agentCount} agent {agentCount === 1 ? "task" : "tasks"}
                  </span>
                  {scriptCount ? (
                    <span>
                      <span className="workflow-kind-mark script">JS</span>
                      {scriptCount} {scriptCount === 1 ? "script" : "scripts"}
                    </span>
                  ) : null}
                  <span>
                    <span className="workflow-kind-mark function">ƒ</span>
                    {functionCount}{" "}
                    {functionCount === 1 ? "function" : "functions"}
                  </span>
                </>
              }
            />
            <div className="workflow-stage-top">
              {targetState || commandError ? (
                <div className="workflow-stage-notes">
                  {targetState ? (
                    <div
                      className={`workflow-state-note ${targetState.tone}`}
                      role="status"
                    >
                      <AlertCircle aria-hidden="true" />
                      <span>{targetState.text}</span>
                    </div>
                  ) : null}
                  {commandError ? (
                    <div
                      className="workflow-state-note danger workflow-command-error"
                      role="alert"
                    >
                      <AlertCircle aria-hidden="true" />
                      <span>{commandError}</span>
                    </div>
                  ) : null}
                </div>
              ) : null}
              <div
                className="workflow-toolbar"
                role="toolbar"
                aria-label="Workflow actions"
              >
                <span
                  className="workflow-toolbar-meta"
                  title={`Execution audit · ${prettyStatus(detail.data.state)}`}
                >
                  <i
                    className={`workflow-state-dot ${stateTone(detail.data.state)}`}
                  />
                  {prettyStatus(detail.data.state)}
                  <span className="workflow-toolbar-sep">·</span>
                  Version {detail.data.workflowVersion}
                  {detail.data.budgetUsd ? (
                    <>
                      <span className="workflow-toolbar-sep">·</span>
                      Budget {formatUsd(detail.data.budgetUsd)}
                    </>
                  ) : null}
                </span>
                {detail.data.graph.schemaVersion === 3 ? (
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label="Graph templates"
                    onClick={() => {
                      setTemplatesOpen(true);
                      setTemplateDetail(null);
                      setTemplateError(null);
                    }}
                  >
                    <WorkflowIcon data-icon="inline-start" />
                    Templates
                  </Button>
                ) : null}
                {detail.data.availableActions
                  .filter(
                    (action) => action !== "revise" && action !== "delete",
                  )
                  .map((action) => (
                    <Button
                      type="button"
                      key={action}
                      size="sm"
                      variant="ghost"
                      disabled={
                        command.isPending || removal.isPending || !detail.data
                      }
                      onClick={() => {
                        if (action === "cancel" || action === "reconcile")
                          setConfirmAction(action);
                        else command.mutate({ action });
                      }}
                    >
                      {command.isPending &&
                      command.variables?.action === action ? (
                        <Spinner data-icon="inline-start" />
                      ) : (
                        commandIcon(action)
                      )}
                      {commandLabel(action)}
                    </Button>
                  ))}
                {detail.data.availableActions.includes("revise") &&
                detail.data.graph.schemaVersion < 4 ? (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={command.isPending}
                    onClick={() => {
                      setRevisionObjective(detail.data?.graph.objective ?? "");
                      setRevisionCriteria(
                        detail.data?.graph.criteria.join("\n") ?? "",
                      );
                      setRevisionNodeInstructions(
                        Object.fromEntries(
                          (detail.data?.graph.nodes ?? []).map((node) => [
                            node.id,
                            node.instructions,
                          ]),
                        ),
                      );
                      setCommandError(null);
                      setReviseOpen(true);
                    }}
                  >
                    <PenLine data-icon="inline-start" />
                    Revise
                  </Button>
                ) : null}
                {detail.data.availableActions.includes("delete") ? (
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label="Delete Workflow"
                    title="Delete Workflow"
                    disabled={command.isPending || removal.isPending}
                    onClick={() => {
                      setCommandError(null);
                      setConfirmAction("delete");
                    }}
                  >
                    <Trash2 />
                  </Button>
                ) : null}
              </div>
            </div>
            <WorkflowPopup
              open={hubOpen}
              header={
                <>
                  <Tabs
                    value={activeTab}
                    onValueChange={(value) =>
                      value && setActiveTab(value as HubTab)
                    }
                  >
                    <TabsList className="workflow-hub-tabs">
                      <TabsTrigger value="workflows">
                        Executions <span>{list.data?.items.length ?? 0}</span>
                      </TabsTrigger>
                      <TabsTrigger value="node">Node</TabsTrigger>
                      <TabsTrigger value="criteria">
                        Criteria{" "}
                        <span>{detail.data.graph.criteria.length}</span>
                      </TabsTrigger>
                    </TabsList>
                  </Tabs>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="workflow-hub-toggle"
                    aria-label={
                      hubOpen
                        ? "Collapse workflow details"
                        : "Expand workflow details"
                    }
                    onClick={() => setHubOpen((open) => !open)}
                  >
                    {hubOpen ? <ChevronDown /> : <ChevronUp />}
                  </Button>
                </>
              }
            >
              {hubOpen ? (
                <ScrollArea
                  className="workflow-hub-body"
                  viewportProps={{ className: "workflow-hub-viewport" }}
                >
                  {activeTab === "workflows" ? (
                    <WorkflowsList
                      compact
                      items={list.data?.items ?? []}
                      selectedId={id}
                      progress={`${doneCount} of ${detail.data.graph.nodes.length} done`}
                      onSelect={selectWorkflow}
                      pending={list.isPending}
                      error={list.error}
                      onRetry={() => void list.refetch()}
                    />
                  ) : activeTab === "node" ? (
                    effectiveNode ? (
                      <NodePanel
                        detail={detail.data}
                        node={effectiveNode}
                        status={statuses.get(effectiveNode.id) ?? "pending"}
                        statuses={statuses}
                        durations={durations}
                        attempt={attempt}
                        onSelectNode={selectNode}
                      />
                    ) : (
                      <p className="workflow-muted">
                        This revision has no steps.
                      </p>
                    )
                  ) : (
                    <CriteriaPanel
                      detail={detail.data}
                      onSelectNode={(nodeId) => {
                        setSelectedNodeId(nodeId);
                        setActiveTab("node");
                      }}
                    />
                  )}
                </ScrollArea>
              ) : null}
            </WorkflowPopup>
          </div>
          <Dialog
            open={Boolean(confirmAction)}
            onOpenChange={(open) => {
              if (!open && !removal.isPending) setConfirmAction(null);
            }}
          >
            <DialogContent>
              <DialogHeader>
                <DialogTitle>
                  {confirmAction === "delete"
                    ? "Delete this Workflow?"
                    : confirmAction === "reconcile"
                      ? "Discard unavailable results?"
                      : "Cancel this Workflow?"}
                </DialogTitle>
                <DialogDescription>
                  {confirmAction === "delete"
                    ? "This removes the Workflow from the workspace. Files created by its steps and chat messages are retained. This cannot be undone."
                    : confirmAction === "reconcile"
                      ? "Confirm that you have checked the effects of interrupted attempts. Their unavailable output will be discarded; unknown usage remains reserved."
                      : "This stops further steps. Effects of steps already executed are retained."}
                </DialogDescription>
              </DialogHeader>
              {commandError ? (
                <p role="alert" className="workflow-dialog-error">
                  {commandError}
                </p>
              ) : null}
              <DialogFooter>
                <Button
                  variant="outline"
                  disabled={removal.isPending}
                  onClick={() => setConfirmAction(null)}
                >
                  Keep Workflow
                </Button>
                <Button
                  variant="destructive"
                  disabled={command.isPending || removal.isPending}
                  onClick={() => {
                    if (confirmAction === "delete" && id && detail.data)
                      removal.mutate({
                        workflowId: id,
                        version: detail.data.workflowVersion,
                      });
                    else if (confirmAction && confirmAction !== "delete")
                      command.mutate(
                        { action: confirmAction },
                        { onSuccess: () => setConfirmAction(null) },
                      );
                  }}
                >
                  {removal.isPending ? (
                    <Spinner data-icon="inline-start" />
                  ) : null}
                  {confirmAction === "delete"
                    ? "Delete Workflow"
                    : confirmAction === "reconcile"
                      ? "Discard lost result"
                      : "Cancel Workflow"}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <Dialog open={reviseOpen} onOpenChange={setReviseOpen}>
            <DialogContent className="workflow-dialog">
              <DialogHeader>
                <DialogTitle>Revise Workflow</DialogTitle>
                <DialogDescription>
                  Update the objective, acceptance criteria, or step
                  instructions. Existing attempts stay with the earlier version,
                  and the step connections remain in place.
                </DialogDescription>
              </DialogHeader>
              <ScrollArea
                className="workflow-dialog-scroll"
                viewportProps={{ className: "workflow-dialog-scroll-viewport" }}
              >
                <div className="workflow-dialog-scroll-content">
                  <FieldGroup>
                    <Field>
                      <FieldLabel htmlFor="workflow-revision-objective">
                        Objective
                      </FieldLabel>
                      <Input
                        id="workflow-revision-objective"
                        value={revisionObjective}
                        onChange={(event) =>
                          setRevisionObjective(event.currentTarget.value)
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="workflow-revision-criteria">
                        Acceptance criteria, one per line
                      </FieldLabel>
                      <Textarea
                        id="workflow-revision-criteria"
                        rows={5}
                        value={revisionCriteria}
                        onChange={(event) =>
                          setRevisionCriteria(event.currentTarget.value)
                        }
                      />
                    </Field>
                    {detail.data.graph.nodes.map((node) => (
                      <Field key={node.id}>
                        <FieldLabel
                          htmlFor={`workflow-revision-step-${node.id}`}
                        >
                          {humanizeKey(node.id)} instructions
                        </FieldLabel>
                        {node.capability === "function" ? (
                          <p className="workflow-muted">
                            This function step is configured by the Workflow.
                          </p>
                        ) : (
                          <Textarea
                            id={`workflow-revision-step-${node.id}`}
                            rows={4}
                            value={revisionNodeInstructions[node.id] ?? ""}
                            onChange={(event) => {
                              const instructions = event.currentTarget.value;
                              setRevisionNodeInstructions((current) => ({
                                ...current,
                                [node.id]: instructions,
                              }));
                            }}
                          />
                        )}
                      </Field>
                    ))}
                  </FieldGroup>
                  {commandError ? (
                    <p className="workflow-dialog-error" role="alert">
                      {commandError}
                    </p>
                  ) : null}
                </div>
              </ScrollArea>
              <DialogFooter>
                <Button variant="outline" onClick={() => setReviseOpen(false)}>
                  Cancel
                </Button>
                <Button
                  disabled={!revisionObjective.trim() || command.isPending}
                  onClick={() => {
                    if (!detail.data) return;
                    const graph = structuredClone(
                      detail.data.sourceGraph ?? detail.data.graph,
                    ) as WorkflowGraphData;
                    graph.objective = revisionObjective.trim();
                    graph.criteria = revisionCriteria
                      .split("\n")
                      .map((criterion) => criterion.trim())
                      .filter(Boolean);
                    graph.nodes = graph.nodes.map((node) =>
                      node.capability === "function"
                        ? node
                        : {
                            ...node,
                            instructions:
                              revisionNodeInstructions[node.id] ??
                              node.instructions,
                          },
                    );
                    command.mutate(
                      { action: "revise", graph },
                      { onSuccess: () => setReviseOpen(false) },
                    );
                  }}
                >
                  {command.isPending &&
                  command.variables?.action === "revise" ? (
                    <Spinner data-icon="inline-start" />
                  ) : null}
                  Save revision
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <Dialog
            open={templatesOpen}
            onOpenChange={(open) => {
              setTemplatesOpen(open);
              if (!open) {
                setTemplateDetail(null);
                setTemplateError(null);
                setTemplateInvalidControlId(null);
              }
            }}
          >
            <DialogContent className="workflow-dialog workflow-template-dialog">
              <DialogHeader>
                <DialogTitle>Workflow templates</DialogTitle>
                <DialogDescription>
                  {detail.data.projectId
                    ? "Saved in this Project."
                    : "Saved for the operator."}{" "}
                  Choose a template, review its inputs, then start a new run.
                </DialogDescription>
              </DialogHeader>
              <ScrollArea
                className="workflow-dialog-scroll"
                viewportProps={{ className: "workflow-dialog-scroll-viewport" }}
              >
                <div className="workflow-dialog-scroll-content">
                  <h3 className="workflow-dialog-section-title">
                    Saved templates
                  </h3>
                  {templates.isPending ? (
                    <div className="workflow-template-loading">
                      <Spinner /> Loading templates…
                    </div>
                  ) : templates.isError ? (
                    <Alert variant="destructive">
                      <AlertCircle />
                      <AlertTitle>Unable to load templates</AlertTitle>
                      <AlertDescription>
                        {messageOf(templates.error)}
                      </AlertDescription>
                    </Alert>
                  ) : (templates.data?.items.length ?? 0) ? (
                    <div className="workflow-template-list">
                      {(templates.data?.items ?? []).map((template) => (
                        <div
                          className="workflow-template-row"
                          key={template.templateId}
                          data-selected={
                            templateDetail?.templateId === template.templateId
                          }
                        >
                          <div className="min-w-0">
                            <b>{template.name}</b>
                            <span>
                              Version {template.version} · Updated{" "}
                              {displayTime(template.updatedAt)}
                            </span>
                          </div>
                          <Button
                            size="sm"
                            variant="outline"
                            aria-pressed={
                              templateDetail?.templateId === template.templateId
                            }
                            disabled={
                              templateGet.isPending || templateCommand.isPending
                            }
                            onClick={() =>
                              templateGet.mutate({
                                templateId: template.templateId,
                                version: template.version,
                              })
                            }
                          >
                            {templateDetail?.templateId ===
                            template.templateId ? (
                              <Check
                                data-icon="inline-start"
                                aria-hidden="true"
                              />
                            ) : null}
                            Select
                          </Button>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="workflow-muted">
                      No templates saved in this scope yet.
                    </p>
                  )}
                  {templateDetail ? (
                    <FieldGroup>
                      <div className="workflow-template-selected">
                        <h3>Run {templateDetail.name}</h3>
                        <Badge variant="secondary">
                          Version {templateDetail.version}
                        </Badge>
                      </div>
                      {templateForm?.unsupported ? (
                        <p
                          className="workflow-template-unsupported"
                          role="alert"
                        >
                          This template needs a structured input that this form
                          cannot collect. Choose another template or update its
                          input definition.
                        </p>
                      ) : null}
                      {templateForm &&
                      (templateForm.fields.length > 0 ||
                        !templateForm.unsupported) ? (
                        <TemplateInputFields
                          form={templateForm}
                          values={templateInput}
                          invalidControlId={templateInvalidControlId}
                          onChange={(path, value) => {
                            setTemplateError(null);
                            setTemplateInvalidControlId(null);
                            setTemplateInput((current) =>
                              setTemplateInputValue(current, path, value),
                            );
                          }}
                        />
                      ) : null}
                      <Field
                        data-invalid={
                          templateInvalidControlId ===
                            "workflow-template-budget" || undefined
                        }
                      >
                        <FieldLabel htmlFor="workflow-template-budget">
                          Budget (USD, optional)
                        </FieldLabel>
                        <Input
                          id="workflow-template-budget"
                          inputMode="decimal"
                          placeholder="No budget"
                          value={templateBudget}
                          aria-invalid={
                            templateInvalidControlId ===
                              "workflow-template-budget" || undefined
                          }
                          onChange={(event) => {
                            setTemplateError(null);
                            setTemplateInvalidControlId(null);
                            setTemplateBudget(event.target.value);
                          }}
                        />
                        <FieldDescription>
                          Stops priced model calls once this run has spent the
                          amount. Daily spend caps still apply.
                        </FieldDescription>
                      </Field>
                    </FieldGroup>
                  ) : null}
                  {detail.data.graph.schemaVersion === 3 ? (
                    <div className="workflow-save-template">
                      <h3>Save current graph as a template</h3>
                      <label htmlFor="workflow-save-template-name">
                        Template name
                      </label>
                      <div className="workflow-save-template-row">
                        <Input
                          id="workflow-save-template-name"
                          aria-label="Template name"
                          placeholder="Template name"
                          value={templateName}
                          onChange={(event) =>
                            setTemplateName(event.currentTarget.value)
                          }
                        />
                        <Button
                          variant="outline"
                          disabled={
                            !templateName.trim() || templateCommand.isPending
                          }
                          onClick={() => {
                            const graph = structuredClone(
                              detail.data!.sourceGraph ?? detail.data!.graph,
                            );
                            const inputSchema =
                              graph.inputSchema &&
                              typeof graph.inputSchema === "object"
                                ? graph.inputSchema
                                : { type: "object" };
                            graph.inputSchema = inputSchema;
                            templateCommand.mutate({
                              action: "template_save",
                              name: templateName.trim(),
                              expectedVersion: 0,
                              graph,
                              inputSchema,
                            });
                          }}
                        >
                          {templateCommand.isPending &&
                          templateCommand.variables?.action ===
                            "template_save" ? (
                            <Spinner data-icon="inline-start" />
                          ) : null}
                          Save template
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <p className="workflow-muted">
                      Templates require graph schema version 3.
                    </p>
                  )}
                </div>
              </ScrollArea>
              <DialogFooter className="workflow-template-footer">
                {templateError ? (
                  <p
                    id="workflow-template-input-error"
                    className="workflow-dialog-error"
                    role="alert"
                  >
                    {templateError}
                  </p>
                ) : null}
                <div className="workflow-template-footer-actions">
                  {templateDetail ? (
                    <Button
                      disabled={
                        templateCommand.isPending ||
                        Boolean(templateForm?.unsupported)
                      }
                      onClick={runTemplate}
                    >
                      {templateCommand.isPending ? (
                        <Spinner data-icon="inline-start" />
                      ) : (
                        <Play data-icon="inline-start" />
                      )}
                      Run template
                    </Button>
                  ) : null}
                  <Button
                    variant="outline"
                    onClick={() => setTemplatesOpen(false)}
                  >
                    Done
                  </Button>
                </div>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        </>
      ) : null}
    </main>
  );
}
