import { Fragment, useMemo, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AlertCircle,
  ArrowLeft,
  ArrowRight,
  Bot,
  Circle,
  CircleCheck,
  CircleX,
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
import { Spinner } from "@/components/ui/spinner";
import { Textarea } from "@/components/ui/textarea";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { messageOf, readableError } from "../../lib/http";
import type {
  WorkflowDetail,
  WorkflowGraph as WorkflowGraphData,
  WorkflowNode,
  WorkflowSummary,
} from "./api";
import { workflowKeys, workflowsApi } from "./api";
import type { NodeStatus } from "./WorkflowGraph";
import { WorkflowGraph } from "./WorkflowGraph";
import { nodeKindLabel, nodeTitle, statusLabel } from "./workflow-node-model";
import { WorkflowInspector, type HubTab } from "./WorkflowInspector";
import { formatUsd } from "../../lib/usd";
import "./workflows.css";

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
  if (minutes < 60)
    return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

function formatLimit(seconds: number) {
  if (seconds >= 3600 && seconds % 3600 === 0) return `${seconds / 3600}h`;
  if (seconds % 60 === 0) return `${seconds / 60}m`;
  return `${seconds}s`;
}

function elapsed(start: string, end?: string | null) {
  const started = Date.parse(start);
  const finished = end ? Date.parse(end) : Date.now();
  return Number.isNaN(started) || Number.isNaN(finished)
    ? undefined
    : formatDuration(finished - started);
}

function pastLimit(start: string, seconds: number) {
  return Date.now() - Date.parse(start) > seconds * 1000;
}

const LIVE_STATES = new Set([
  "queued",
  "executing",
  "cancelling",
  "waiting_for_input",
]);

function runElapsed(item: WorkflowSummary) {
  return elapsed(
    item.createdAt,
    LIVE_STATES.has(item.state) ? null : item.updatedAt,
  );
}

type StatusTone = "run" | "need" | "done" | "fail" | "queue" | "off";

function StatusTag({
  tone,
  children,
}: {
  tone: StatusTone;
  children: ReactNode;
}) {
  return (
    <span className={`wd-st ${tone}`}>
      <i aria-hidden="true" />
      {children}
    </span>
  );
}

function nodeTone(status: NodeStatus): StatusTone {
  if (status === "succeeded") return "done";
  if (status === "running") return "run";
  if (status === "waiting") return "need";
  if (status === "failed") return "fail";
  return "queue";
}

function workflowTone(state: string): StatusTone {
  if (state === "executing" || state === "cancelling") return "run";
  if (state === "waiting_for_input") return "need";
  if (state === "failed" || state === "unknown") return "fail";
  if (state === "completed") return "done";
  if (state === "cancelled") return "off";
  return "queue";
}

function nodeDurations(detail: WorkflowDetail) {
  const durations = new Map<string, string>();
  for (const node of detail.graph.nodes) {
    const attempt = latestAttempt(detail, node.id);
    const duration = attempt && elapsed(attempt.startedAt, attempt.completedAt);
    if (duration) durations.set(node.id, duration);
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
        "Paused by a daily spend cap from an earlier version. Spend caps no longer apply; resume to continue.",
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
  if (
    detail.state === "unknown" &&
    detail.attempts.some(
      (attempt) =>
        attempt.status === "unknown" &&
        attempt.revisionId === detail.revisionId &&
        attempt.error?.startsWith("budget_exceeded:"),
    )
  )
    return {
      text: "A step stopped at a daily spend cap from an earlier version. Spend caps no longer apply; check its partial result before retrying.",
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
}: {
  items: WorkflowSummary[];
  selectedId?: string;
  onSelect: (id: string) => void;
  pending: boolean;
  error: unknown;
  onRetry: () => void;
}) {
  if (pending) {
    return (
      <div className="workflow-list-state" role="status">
        <Spinner /> Loading runs…
      </div>
    );
  }
  if (error) {
    return (
      <div className="workflow-list-state workflow-list-error">
        <Alert variant="destructive">
          <AlertCircle />
          <AlertTitle>Unable to load runs</AlertTitle>
          <AlertDescription>{messageOf(error)}</AlertDescription>
        </Alert>
        <Button variant="outline" size="sm" onClick={onRetry}>
          Try again
        </Button>
      </div>
    );
  }
  return (
    <ul className="wd-runs" aria-label="Workflow runs">
      {items.map((item) => {
        const current = selectedId === item.workflowId;
        const agents = item.agentIds ?? [];
        const steps = item.nodeCount ?? 0;
        return (
          <li key={item.workflowId}>
            <button
              type="button"
              className={current ? "cur" : undefined}
              aria-current={current || undefined}
              onClick={() => onSelect(item.workflowId)}
            >
              <span className="wd-rt">
                <b title={item.objective}>{item.objective}</b>
                <span className="wd-tm">{runElapsed(item)}</span>
              </span>
              <span className="wd-rm">
                <StatusTag tone={workflowTone(item.state)}>
                  {prettyStatus(item.state)}
                </StatusTag>
                <span className="wd-mut">
                  {steps} {steps === 1 ? "step" : "steps"}
                </span>
                {agents.length ? (
                  <span
                    className="wd-avs"
                    aria-label={`Agents: ${agents.map(humanizeKey).join(", ")}`}
                  >
                    {agents.slice(0, 4).map((agent) => (
                      <span className="wd-av" key={agent} aria-hidden="true">
                        {humanizeKey(agent).slice(0, 1)}
                      </span>
                    ))}
                  </span>
                ) : null}
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

function attemptStatusLabel(status: string) {
  if (status === "succeeded") return "Done";
  if (status === "unknown") return "Needs review";
  return prettyStatus(status);
}

function attemptTone(status: string): StatusTone {
  if (status === "succeeded") return "done";
  if (status === "failed") return "fail";
  if (status === "running") return "run";
  if (status === "unknown") return "need";
  return "queue";
}

function NodeAvatar({ node }: { node: WorkflowNode }) {
  if (node.capability === "script")
    return (
      <span className="wd-av g" aria-hidden="true">
        JS
      </span>
    );
  if (node.capability === "function")
    return (
      <span className="wd-av g" aria-hidden="true">
        ƒ
      </span>
    );
  return (
    <span className="wd-av" aria-hidden="true">
      {nodeKindLabel(node).slice(0, 1)}
    </span>
  );
}

function NodeLink({
  detail,
  nodeId,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  nodeId: string;
  onSelectNode: (nodeId: string) => void;
}) {
  if (!detail.graph.nodes.some((node) => node.id === nodeId))
    return <span>{humanizeKey(nodeId)}</span>;
  return (
    <button
      type="button"
      className="wd-link"
      onClick={() => onSelectNode(nodeId)}
    >
      {nodeTitle({ id: nodeId })}
    </button>
  );
}

function NodeLinks({
  detail,
  nodeIds,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  nodeIds: string[];
  onSelectNode: (nodeId: string) => void;
}) {
  return nodeIds.map((nodeId, index) => (
    <Fragment key={nodeId}>
      {index === 0 ? "" : index === nodeIds.length - 1 ? " and " : ", "}
      <NodeLink detail={detail} nodeId={nodeId} onSelectNode={onSelectNode} />
    </Fragment>
  ));
}

type Check = { text: string; state: "ok" | "no" | "wait"; note?: ReactNode };

function CheckList({ items }: { items: Check[] }) {
  return (
    <ul className="wd-checks">
      {items.map((item, index) => (
        <li className={item.state} key={`${index}-${item.text}`}>
          {item.state === "ok" ? (
            <CircleCheck className="wd-ic" aria-label="Met" />
          ) : item.state === "no" ? (
            <CircleX className="wd-ic" aria-label="Not met" />
          ) : (
            <Circle className="wd-ic" aria-label="Not verified" />
          )}
          <span>{item.text}</span>
          {item.note ? <em>{item.note}</em> : null}
        </li>
      ))}
    </ul>
  );
}

function checkState(result?: { passed: boolean }): Check["state"] {
  return result ? (result.passed ? "ok" : "no") : "wait";
}

function NodePanel({
  detail,
  node,
  status,
  statuses,
  durations,
  report,
  onSelectNode,
  onRetry,
}: {
  detail: WorkflowDetail;
  node: WorkflowNode;
  status: NodeStatus;
  statuses: Map<string, NodeStatus>;
  durations: Map<string, string>;
  report: VerificationReport | null;
  onSelectNode: (nodeId: string) => void;
  onRetry?: () => void;
}) {
  const history = detail.attempts
    .filter(
      (item) =>
        item.nodeId === node.id && item.revisionId === detail.revisionId,
    )
    .sort((left, right) => left.ordinal - right.ordinal);
  const latest = history.at(-1);
  const downstream = detail.graph.nodes.filter((item) =>
    item.dependsOn.includes(node.id),
  );
  const blockers = node.dependsOn.filter(
    (dependency) => statuses.get(dependency) !== "succeeded",
  );
  const output =
    status === "succeeded"
      ? history.filter((item) => item.status === "succeeded").at(-1)?.output
      : null;
  const who =
    node.capability === "script"
      ? "Script"
      : node.capability === "function"
        ? "Function"
        : node.agentId
          ? humanizeKey(node.agentId)
          : "Agent";
  const limit = formatLimit(node.timeoutSeconds);
  const duration = durations.get(node.id);
  const stepChecks = node.validator?.criteria ?? [];
  const stepResults = stepChecks.map((criterion) =>
    latest?.nodeValidation?.criteria.find(
      (item) => item.criterion === criterion,
    ),
  );
  return (
    <div className="wd-panel">
      <div className="wd-node">
        <NodeAvatar node={node} />
        <div className="wd-nm">
          <h3 title={node.id}>{nodeTitle(node)}</h3>
          <p>
            {node.capability === "function" ? (
              <>
                Function · <code>{node.function || "function"}</code>
              </>
            ) : node.capability === "script" ? (
              "Script · runs the pinned script"
            ) : (
              `${who} · ${node.capability === "agent_session" ? "Agent session" : "Agent task"}`
            )}
          </p>
        </div>
        <div className="wd-right">
          <StatusTag tone={nodeTone(status)}>{statusLabel(status)}</StatusTag>
          {duration ? <span className="wd-tm">{duration}</span> : null}
        </div>
      </div>
      {status === "pending" && blockers.length ? (
        <p className="wd-waits">
          Waits for{" "}
          <NodeLinks
            detail={detail}
            nodeIds={blockers}
            onSelectNode={onSelectNode}
          />
        </p>
      ) : null}
      {status === "waiting" ? (
        <div className="wd-ask" role="status">
          <h5>Result not confirmed</h5>
          <p>
            This try ended without confirming its result. Check the result
            before retrying.
          </p>
        </div>
      ) : null}
      {node.instructions ? (
        <NodeInstructions
          key={`${node.id}:instructions`}
          text={node.instructions}
        />
      ) : null}
      {output != null ? (
        <LatestOutput key={`${node.id}:output`} output={output} />
      ) : null}
      {history.length ? (
        <section className="wd-sec" aria-label="Tries">
          <h4>Tries</h4>
          <ul className="wd-tries">
            {history.map((item) => {
              const over =
                item.status === "running" &&
                pastLimit(item.startedAt, node.timeoutSeconds);
              return (
                <li key={item.attemptId}>
                  <span className="wd-try">
                    Try {item.ordinal}/{node.maxAttempts}
                  </span>
                  <StatusTag tone={attemptTone(item.status)}>
                    {attemptStatusLabel(item.status)}
                  </StatusTag>
                  <span
                    className="wd-why"
                    title={item.error ? readableError(item.error) : undefined}
                  >
                    {who}
                    {item.error ? (
                      ` · ${readableError(item.error)}`
                    ) : over ? (
                      <>
                        {" · "}
                        <span className="wd-warn">over the {limit} limit</span>
                      </>
                    ) : null}
                  </span>
                  <span
                    className="wd-tm"
                    title={`Started ${displayTime(item.startedAt)}${
                      item.completedAt
                        ? ` · finished ${displayTime(item.completedAt)}`
                        : ""
                    }`}
                  >
                    {elapsed(item.startedAt, item.completedAt)}
                  </span>
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}
      {status === "failed" && latest?.error ? (
        <div className="wd-err">
          <pre>{readableError(latest.error)}</pre>
          {onRetry ? (
            <div className="wd-actions">
              <Button type="button" size="xs" onClick={onRetry}>
                <RotateCcw data-icon="inline-start" />
                Retry
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
      {stepChecks.length ? (
        <section className="wd-sec">
          <h4>
            Step criteria{" "}
            <b>
              {stepResults.filter((item) => item?.passed).length}/
              {stepChecks.length}
            </b>
          </h4>
          <CheckList
            items={stepChecks.map((criterion, index) => ({
              text: criterion,
              state: checkState(stepResults[index]),
            }))}
          />
        </section>
      ) : null}
      <section className="wd-sec">
        <h4>Data</h4>
        <ul className="wd-io">
          {node.inputs.length ? (
            node.inputs.map((input) => {
              const source = node.dependsOn.find((dependency) =>
                detail.graph.nodes
                  .find((item) => item.id === dependency)
                  ?.outputs.includes(input),
              );
              return (
                <li key={`in-${input}`}>
                  <ArrowLeft className="wd-ic" aria-label="Takes in" />
                  <span className="wd-art">{humanizeKey(input)}</span>
                  {source ? (
                    <span className="wd-mut">
                      from{" "}
                      <NodeLink
                        detail={detail}
                        nodeId={source}
                        onSelectNode={onSelectNode}
                      />
                    </span>
                  ) : null}
                </li>
              );
            })
          ) : node.dependsOn.length ? (
            <li>
              <ArrowLeft className="wd-ic" aria-label="Takes in" />
              <span className="wd-mut">
                After{" "}
                <NodeLinks
                  detail={detail}
                  nodeIds={node.dependsOn}
                  onSelectNode={onSelectNode}
                />
              </span>
            </li>
          ) : (
            <li className="wd-mut">
              <ArrowLeft className="wd-ic" aria-label="Takes in" />
              Workflow input
            </li>
          )}
          {node.outputs.map((value) => {
            const consumers = downstream
              .filter((item) => item.inputs.includes(value))
              .map((item) => item.id);
            return (
              <li key={`out-${value}`}>
                <ArrowRight className="wd-ic" aria-label="Produces" />
                <span className="wd-art">{humanizeKey(value)}</span>
                <span className="wd-mut">
                  {consumers.length ? (
                    <>
                      to{" "}
                      <NodeLinks
                        detail={detail}
                        nodeIds={consumers}
                        onSelectNode={onSelectNode}
                      />
                    </>
                  ) : (
                    "final result"
                  )}
                </span>
              </li>
            );
          })}
        </ul>
      </section>
      {node.covers.length ? (
        <section className="wd-sec">
          <h4>
            Covers <b>{node.covers.length}</b>
          </h4>
          <CheckList
            items={node.covers.map((cover) => ({
              text: cover,
              state: checkState(
                report?.criteria.find((item) => item.criterion === cover),
              ),
            }))}
          />
        </section>
      ) : null}
      {latest || (node.capability === "script" && node.script?.source) ? (
        <section className="wd-sec wd-more">
          {latest ? (
            <details>
              <summary>Latest try input</summary>
              <StructuredValue value={latest.input} />
            </details>
          ) : null}
          {node.capability === "script" && node.script?.source ? (
            <details>
              <summary>Script source</summary>
              <pre>{node.script.source}</pre>
            </details>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

function LatestOutput({ output }: { output: string }) {
  const [expanded, setExpanded] = useState(false);
  const long = output.length > 240;
  return (
    <div className="wd-result">
      <h4>Latest output</h4>
      <div data-clamped={long && !expanded ? "" : undefined}>
        <StructuredValue value={parseOutput(output)} />
      </div>
      {long ? (
        <button
          type="button"
          className="wd-link"
          aria-expanded={expanded}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? "Show less" : "Show full output"}
        </button>
      ) : null}
    </div>
  );
}

function NodeInstructions({ text }: { text: string }) {
  const [expanded, setExpanded] = useState(false);
  const long = text.length > 160 || text.split("\n").length > 2;
  return (
    <div className="wd-instructions">
      <p className={`wd-text${long && !expanded ? " clamp" : ""}`}>{text}</p>
      {long ? (
        <button
          type="button"
          className="wd-link"
          aria-expanded={expanded}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? "Show less" : "Show full instructions"}
        </button>
      ) : null}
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

function workflowReport(detail: WorkflowDetail) {
  const verification = latestAttempt(detail, "__verify");
  return (
    readVerificationReport(verification?.output) ??
    verification?.nodeValidation ??
    null
  );
}

function criteriaResults(
  detail: WorkflowDetail,
  report: VerificationReport | null,
) {
  return detail.graph.criteria.map((criterion) => {
    const matches =
      report?.criteria.filter((item) => item.criterion === criterion) ?? [];
    return matches.length === 1 ? matches[0] : undefined;
  });
}

function CriteriaPanel({
  detail,
  report,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  report: VerificationReport | null;
  onSelectNode: (nodeId: string) => void;
}) {
  const verification = latestAttempt(detail, "__verify");
  const criteria = detail.graph.criteria;
  const results = criteriaResults(detail, report);
  const met = results.filter((result) => result?.passed).length;
  return (
    <div className="wd-panel">
      {verification?.status === "failed" ? (
        <div className="wd-err" role="status">
          <h4>Completion verification failed</h4>
          <p>
            {verification.error || "The Workflow criteria were not verified."}
          </p>
        </div>
      ) : null}
      {criteria.length ? (
        <div className="wd-criteria">
          <div
            className="wd-prog"
            role="progressbar"
            aria-label="Criteria verified"
            aria-valuemin={0}
            aria-valuemax={criteria.length}
            aria-valuenow={met}
          >
            <span style={{ width: `${(met / criteria.length) * 100}%` }} />
          </div>
          <p className="wd-mut wd-small">
            {met} of {criteria.length} verified ·{" "}
            {detail.graph.validator
              ? "checked by the pinned script"
              : "from node output quotes"}
          </p>
          <CheckList
            items={criteria.map((criterion, index) => {
              const result = results[index];
              const source =
                result?.evidence[0]?.nodeId ??
                detail.graph.nodes.find((node) =>
                  node.covers.includes(criterion),
                )?.id;
              return {
                text: criterion,
                state: checkState(result),
                note: source ? (
                  <NodeLink
                    detail={detail}
                    nodeId={source}
                    onSelectNode={onSelectNode}
                  />
                ) : undefined,
              };
            })}
          />
        </div>
      ) : (
        <p className="wd-mut">
          No acceptance criteria were attached to this revision.
        </p>
      )}
      {report ? (
        <div className="wd-result">
          <h4>Verification summary</h4>
          <p>{report.summary}</p>
        </div>
      ) : (
        <p className="wd-mut wd-small">
          {verification?.output
            ? "The completion check could not be read, so its criteria remain unverified."
            : "No verification report is available yet."}
        </p>
      )}
      {detail.graph.specs?.length ? (
        <section className="wd-sec">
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
      client.setQueryData<{ items: WorkflowSummary[] }>(
        workflowKeys.all,
        (current) =>
          current && {
            items: current.items.filter(
              (item) => item.workflowId !== workflowId,
            ),
          },
      );
      if (id === workflowId) navigate("/workflows", { replace: true });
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
  const report = detail.data ? workflowReport(detail.data) : null;
  const criteriaTotal = detail.data?.graph.criteria.length ?? 0;
  const criteriaMet = detail.data
    ? criteriaResults(detail.data, report).filter((result) => result?.passed)
        .length
    : 0;
  const retry =
    detail.data?.availableActions.includes("retry") && !command.isPending
      ? () => command.mutate({ action: "retry" })
      : undefined;
  const selectNode = (nodeId: string) => {
    setSelectedNodeId(nodeId);
    setActiveTab("node");
    setHubOpen(true);
  };
  const selectWorkflow = (workflowId: string) => {
    setSelectedNodeId(null);
    setCommandError(null);
    navigate(`/workflows/${encodeURIComponent(workflowId)}`);
  };

  return (
    <section
      className="workflow-detail-page"
      aria-label="Workflow details"
      data-details-open={hubOpen}
    >
      <h1 className="sr-only">
        {detail.data?.objective ?? "Workflow details"}
      </h1>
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
              render={<Link to="/workflows" />}
            >
              Back to Workflows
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
                    <span className="workflow-kind-mark">ƒ</span>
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
                    <div className="workflow-state-note danger" role="alert">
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
                  {detail.data.spentUsd !== undefined ? (
                    <>
                      <span className="workflow-toolbar-sep">·</span>
                      Cost {formatUsd(detail.data.spentUsd)}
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
            <WorkflowInspector
              open={hubOpen}
              activeTab={activeTab}
              onTabChange={setActiveTab}
              onToggle={() => setHubOpen((open) => !open)}
              runCount={list.data?.items.length ?? 0}
              criteriaCount={
                report ? `${criteriaMet}/${criteriaTotal}` : `${criteriaTotal}`
              }
              summary={{
                title: detail.data.objective,
                meta: `${doneCount} of ${graphNodes.length} done`,
                status: (
                  <StatusTag tone={workflowTone(detail.data.state)}>
                    {prettyStatus(detail.data.state)}
                  </StatusTag>
                ),
                timer: runElapsed(detail.data),
              }}
              workflows={
                <WorkflowsList
                  items={list.data?.items ?? []}
                  selectedId={id}
                  onSelect={selectWorkflow}
                  pending={list.isPending}
                  error={list.error}
                  onRetry={() => void list.refetch()}
                />
              }
              node={
                effectiveNode ? (
                  <NodePanel
                    detail={detail.data}
                    node={effectiveNode}
                    status={statuses.get(effectiveNode.id) ?? "pending"}
                    statuses={statuses}
                    durations={durations}
                    report={report}
                    onSelectNode={selectNode}
                    onRetry={retry}
                  />
                ) : (
                  <p className="workflow-muted">This revision has no steps.</p>
                )
              }
              criteria={
                <CriteriaPanel
                  detail={detail.data}
                  report={report}
                  onSelectNode={(nodeId) => {
                    setSelectedNodeId(nodeId);
                    setActiveTab("node");
                  }}
                />
              }
            />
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
            <DialogContent className="flex max-h-[min(86dvh,820px)] flex-col overflow-hidden sm:max-w-[min(620px,calc(100vw-28px))]">
              <DialogHeader>
                <DialogTitle>Revise Workflow</DialogTitle>
                <DialogDescription>
                  Update the objective, acceptance criteria, or step
                  instructions. Existing attempts stay with the earlier version,
                  and the step connections remain in place.
                </DialogDescription>
              </DialogHeader>
              <ScrollArea
                className="-m-1 min-h-0 w-[calc(100%+8px)] flex-1 overflow-hidden"
                viewportProps={{
                  className: "max-h-[max(0px,calc(min(86dvh,820px)-15rem))]",
                }}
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
          <Dialog open={templatesOpen} onOpenChange={setTemplatesOpen}>
            <DialogContent className="flex max-h-[min(86dvh,820px)] flex-col overflow-hidden sm:max-w-[min(660px,calc(100vw-28px))]">
              <DialogHeader>
                <DialogTitle>Workflow templates</DialogTitle>
                <DialogDescription>
                  {detail.data.projectId
                    ? "Saved in this Project."
                    : "Saved for the operator."}{" "}
                  Browse previously saved templates.
                </DialogDescription>
              </DialogHeader>
              <ScrollArea
                className="-m-1 min-h-0 w-[calc(100%+8px)] flex-1 overflow-hidden"
                viewportProps={{
                  className: "max-h-[max(0px,calc(min(86dvh,820px)-15rem))]",
                }}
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
                        >
                          <div className="min-w-0">
                            <b>{template.name}</b>
                            <span>
                              Version {template.version} · Updated{" "}
                              {displayTime(template.updatedAt)}
                            </span>
                          </div>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="workflow-muted">
                      No templates saved in this scope yet.
                    </p>
                  )}
                </div>
              </ScrollArea>
              <DialogFooter className="items-stretch flex-col sm:items-center sm:flex-row">
                <div className="workflow-template-footer-actions">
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
    </section>
  );
}
