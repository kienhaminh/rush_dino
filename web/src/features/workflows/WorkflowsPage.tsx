import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronUp,
  CircleDashed,
  Clock3,
  GitBranch,
  Pause,
  Play,
  RefreshCw,
  RotateCcw,
  Square,
  Trash2,
  Workflow as WorkflowIcon,
  X,
} from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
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
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { messageOf } from "../../lib/http";
import type {
  WorkflowAttempt,
  WorkflowDetail,
  WorkflowGraph as WorkflowGraphData,
  WorkflowNode,
  WorkflowSummary,
  WorkflowTemplateDetail,
} from "./api";
import { workflowKeys, workflowsApi } from "./api";
import type { NodeStatus } from "./WorkflowGraph";
import { WorkflowGraph } from "./WorkflowGraph";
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

function jsonText(value: unknown) {
  if (typeof value === "string") return value;
  return JSON.stringify(value ?? {}, null, 2);
}

function parseOutput(value: string | null) {
  if (value == null) return null;
  try {
    return JSON.parse(value) as unknown;
  } catch {
    return value;
  }
}

function workflowTargetState(detail: WorkflowDetail) {
  const verification = latestAttempt(detail, "__verify");
  if (verification?.status === "failed") {
    return `Verification failed: ${verification.error || "the Workflow criteria were not verified."}`;
  }
  if (detail.state === "waiting_for_input") {
    const reasons: Record<string, string> = {
      paused: "This Workflow is paused.",
      budget_exhausted: "This Workflow paused after reaching its spend limit.",
      kill_switch: "This Workflow paused because the master switch is off.",
      auto_paused_failures: "This Workflow paused after repeated failures.",
    };
    return (
      reasons[detail.reason] ??
      `Waiting for input: ${detail.reason.replaceAll("_", " ")}.`
    );
  }
  if (detail.state === "failed")
    return "This Workflow failed. Review the failed step and its latest attempt below.";
  if (detail.state === "unknown")
    return "The last run may have finished without reporting its result. Check the result before retrying.";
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

function nodeStatusBadge(status: NodeStatus) {
  const label =
    status === "succeeded"
      ? "Done"
      : status === "waiting"
        ? "Waiting"
        : status.slice(0, 1).toUpperCase() + status.slice(1);
  return (
    <Badge
      variant={
        status === "failed"
          ? "destructive"
          : status === "succeeded"
            ? "secondary"
            : "outline"
      }
    >
      {label}
    </Badge>
  );
}

function NodePanel({
  detail,
  node,
  status,
  attempt,
}: {
  detail: WorkflowDetail;
  node: WorkflowNode;
  status: NodeStatus;
  attempt?: WorkflowAttempt;
}) {
  const output = parseOutput(attempt?.output ?? null);
  return (
    <div className="workflow-node-panel">
      <div className="workflow-node-panel-heading">
        <div className="min-w-0">
          <h3>{node.id.replaceAll("_", " ")}</h3>
          <p>
            {node.capability === "function"
              ? node.function || "Function"
              : node.agentId || "Agent task"}
          </p>
        </div>
        {nodeStatusBadge(status)}
      </div>
      {attempt?.error ? (
        <Alert variant="destructive" className="workflow-attempt-error">
          <AlertCircle />
          <AlertTitle>Step failed</AlertTitle>
          <AlertDescription>{attempt.error}</AlertDescription>
        </Alert>
      ) : null}
      {status === "waiting" ? (
        <Alert className="workflow-attempt-error">
          <Clock3 />
          <AlertTitle>Result needs review</AlertTitle>
          <AlertDescription>
            The executor did not confirm whether this attempt finished. Check
            the workflow result before retrying.
          </AlertDescription>
        </Alert>
      ) : null}
      <div className="workflow-node-facts">
        <div>
          <span>Attempts</span>
          <b>
            {attempt
              ? `${attempt.ordinal} of ${node.maxAttempts}`
              : `0 of ${node.maxAttempts}`}
          </b>
        </div>
        <div>
          <span>Time limit</span>
          <b>
            {node.timeoutSeconds >= 3600
              ? `${Math.round(node.timeoutSeconds / 3600)} hr`
              : node.timeoutSeconds % 60 === 0
                ? `${node.timeoutSeconds / 60} min`
                : `${node.timeoutSeconds} sec`}
          </b>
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
      {node.instructions ? (
        <section className="workflow-panel-section">
          <h4>Instructions</h4>
          <p>{node.instructions}</p>
        </section>
      ) : null}
      <section className="workflow-panel-section">
        <h4>Inputs</h4>
        {node.inputs.length ? (
          <div className="workflow-data-chips">
            {node.inputs.map((value) => (
              <code key={value}>{value}</code>
            ))}
          </div>
        ) : (
          <p className="workflow-muted">No named inputs.</p>
        )}
        {attempt ? (
          <details className="workflow-evidence">
            <summary>Attempt input</summary>
            <pre>{jsonText(attempt.input)}</pre>
          </details>
        ) : null}
      </section>
      <section className="workflow-panel-section">
        <h4>Outputs</h4>
        {node.outputs.length ? (
          <div className="workflow-data-chips">
            {node.outputs.map((value) => (
              <code key={value}>{value}</code>
            ))}
          </div>
        ) : (
          <p className="workflow-muted">No named outputs.</p>
        )}
        {attempt?.output ? (
          <details className="workflow-evidence">
            <summary>Latest output</summary>
            <pre>{jsonText(output)}</pre>
          </details>
        ) : null}
        {attempt?.outputDigest ? (
          <p className="workflow-digest">
            Output digest · <code>{attempt.outputDigest}</code>
          </p>
        ) : null}
      </section>
      <section className="workflow-panel-section">
        <h4>Attempt history</h4>
        {detail.attempts
          .filter(
            (item) =>
              item.nodeId === node.id && item.revisionId === detail.revisionId,
          )
          .map((item) => (
            <details className="workflow-evidence" key={item.attemptId}>
              <summary>
                Attempt {item.ordinal} · {item.status} ·{" "}
                {displayTime(item.startedAt)}
              </summary>
              {item.error ? (
                <p className="workflow-dialog-error">{item.error}</p>
              ) : null}
              <pre>
                {jsonText({
                  input: item.input,
                  output: parseOutput(item.output),
                  completedAt: item.completedAt,
                })}
              </pre>
            </details>
          ))}
      </section>
      <div className="workflow-attempt-footer">
        Workflow revision {detail.revisionId.slice(0, 8)} · Attempt{" "}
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

function CriteriaPanel({
  detail,
  onSelectNode,
}: {
  detail: WorkflowDetail;
  onSelectNode: (nodeId: string) => void;
}) {
  const verification = latestAttempt(detail, "__verify");
  const report = readVerificationReport(verification?.output);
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
            ? "The verification report could not be read. Inspect the raw output below."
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
              <span className="workflow-criterion-status" aria-hidden="true">
                {result ? result.passed ? <Check /> : <X /> : <CircleDashed />}
              </span>
              <div className="workflow-criterion-copy">
                <div className="workflow-criterion-heading">
                  <p>{criterion}</p>
                  <Badge
                    variant={
                      result
                        ? result.passed
                          ? "secondary"
                          : "destructive"
                        : "outline"
                    }
                  >
                    {result
                      ? result.passed
                        ? "Met"
                        : "Not met"
                      : "Not verified"}
                  </Badge>
                </div>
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
                        onClick={() => onSelectNode(source.nodeId)}
                      >
                        Open node {source.nodeId}
                      </Button>
                    ) : (
                      <span className="workflow-muted">
                        Source node unavailable: {source.nodeId}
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
          {verification.output ? (
            <details className="workflow-evidence">
              <summary>Raw verification output</summary>
              <pre>{verification.output}</pre>
            </details>
          ) : null}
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
        Completion verification: model assessment with source quotes. Open the
        source node to inspect its full output.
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
  const [templateInput, setTemplateInput] = useState("{}");
  const [templateError, setTemplateError] = useState<string | null>(null);
  const [reviseOpen, setReviseOpen] = useState(false);
  const [confirmAction, setConfirmAction] = useState<
    "cancel" | "reconcile" | "delete" | null
  >(null);
  const [revisionObjective, setRevisionObjective] = useState("");
  const [revisionCriteria, setRevisionCriteria] = useState("");
  const [revisionGraphJson, setRevisionGraphJson] = useState("");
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
      setTemplateInput(jsonText(value.graph.input ?? {}));
      setTemplateError(null);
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
  const attempt =
    effectiveNode && detail.data
      ? latestAttempt(detail.data, effectiveNode.id)
      : undefined;

  const selectWorkflow = (workflowId: string) => {
    setSelectedNodeId(null);
    setCommandError(null);
    navigate(`/workflows/${encodeURIComponent(workflowId)}`);
  };

  if (!id) {
    return (
      <main className="page workflow-list-page">
        <div className="workflow-page-heading">
          <div>
            <h1>Workflows</h1>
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
      </main>
    );
  }

  return (
    <main className="workflow-detail-page">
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
              Back to workflows
            </Button>
          </div>
        </div>
      ) : detail.data ? (
        <>
          <WorkflowGraph
            key={`${detail.data.workflowId}:${detail.data.revisionId}`}
            graph={detail.data.graph}
            statuses={statuses}
            selectedNodeId={effectiveNode?.id ?? null}
            onSelectNode={(nodeId) => {
              setSelectedNodeId(nodeId);
              setActiveTab("node");
              setHubOpen(true);
            }}
          />
          <div className="workflow-top-actions">
            <span className="workflow-revision" title={detail.data.revisionId}>
              revision-{detail.data.revisionId.slice(0, 8)}
            </span>
            {detail.data.graph.schemaVersion === 3 ? (
              <Button
                size="sm"
                variant="ghost"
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
            {detail.data.availableActions.includes("revise") ? (
              <Button
                size="sm"
                variant="outline"
                disabled={command.isPending}
                onClick={() => {
                  setRevisionObjective(detail.data?.graph.objective ?? "");
                  setRevisionCriteria(
                    detail.data?.graph.criteria.join("\n") ?? "",
                  );
                  setRevisionGraphJson(
                    jsonText(
                      detail.data?.sourceGraph ?? detail.data?.graph ?? {},
                    ),
                  );
                  setCommandError(null);
                  setReviseOpen(true);
                }}
              >
                Revise
              </Button>
            ) : null}
            {detail.data.availableActions
              .filter((action) => action !== "revise" && action !== "delete")
              .map((action) => (
                <Button
                  type="button"
                  key={action}
                  size="sm"
                  variant={
                    action === "cancel"
                      ? "ghost"
                      : action === "retry"
                        ? "default"
                        : "outline"
                  }
                  disabled={
                    command.isPending || removal.isPending || !detail.data
                  }
                  onClick={() => {
                    if (action === "cancel" || action === "reconcile")
                      setConfirmAction(action);
                    else command.mutate({ action });
                  }}
                >
                  {command.isPending && command.variables?.action === action ? (
                    <Spinner data-icon="inline-start" />
                  ) : (
                    commandIcon(action)
                  )}
                  {commandLabel(action)}
                </Button>
              ))}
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
          {workflowTargetState(detail.data) ? (
            <div
              className={`workflow-state-note${detail.data.state === "failed" || detail.data.state === "unknown" ? " danger" : ""}`}
              role="status"
            >
              <AlertCircle aria-hidden="true" />
              <span>{workflowTargetState(detail.data)}</span>
            </div>
          ) : null}
          {commandError ? (
            <div className="workflow-command-error" role="alert">
              <AlertCircle aria-hidden="true" />
              {commandError}
            </div>
          ) : null}
          <section
            className={`workflow-hub${hubOpen ? "" : " collapsed"}`}
            aria-label="Workflow details"
          >
            <div className="workflow-hub-header">
              <Tabs
                value={activeTab}
                onValueChange={(value) =>
                  value && setActiveTab(value as HubTab)
                }
              >
                <TabsList variant="line" className="workflow-hub-tabs">
                  <TabsTrigger value="workflows">
                    Workflows <span>{list.data?.items.length ?? 0}</span>
                  </TabsTrigger>
                  <TabsTrigger value="node">Node</TabsTrigger>
                  <TabsTrigger value="criteria">
                    Criteria <span>{detail.data.graph.criteria.length}</span>
                  </TabsTrigger>
                </TabsList>
              </Tabs>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={
                  hubOpen
                    ? "Collapse workflow details"
                    : "Expand workflow details"
                }
                onClick={() => setHubOpen((open) => !open)}
              >
                {hubOpen ? <ChevronDown /> : <ChevronUp />}
              </Button>
            </div>
            {hubOpen ? (
              <div className="workflow-hub-body">
                {activeTab === "workflows" ? (
                  <WorkflowsList
                    items={list.data?.items ?? []}
                    selectedId={id}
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
                      attempt={attempt}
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
              </div>
            ) : null}
          </section>
          <div className="workflow-canvas-footer">
            <span>
              <GitBranch aria-hidden="true" />
              {
                detail.data.graph.nodes.filter(
                  (node) => node.capability !== "function",
                ).length
              }{" "}
              agent{" "}
              {detail.data.graph.nodes.filter(
                (node) => node.capability !== "function",
              ).length === 1
                ? "task"
                : "tasks"}
            </span>
            <span>
              <span className="workflow-function-mark">ƒ</span>
              {
                detail.data.graph.nodes.filter(
                  (node) => node.capability === "function",
                ).length
              }{" "}
              functions
            </span>
            <span className="workflow-footer-updated">
              Updated {displayTime(detail.data.updatedAt)}
            </span>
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
                  Save a new graph revision. Existing attempts remain attached
                  to the earlier revision.
                </DialogDescription>
              </DialogHeader>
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
                <details className="workflow-revision-advanced">
                  <summary>Advanced graph contracts</summary>
                  <p>
                    Edit the full graph JSON when node instructions,
                    dependencies, or data mappings need to change.
                  </p>
                  <Textarea
                    aria-label="Advanced graph contracts JSON"
                    rows={10}
                    value={revisionGraphJson}
                    onChange={(event) =>
                      setRevisionGraphJson(event.currentTarget.value)
                    }
                  />
                </details>
              </FieldGroup>
              {commandError ? (
                <p className="workflow-dialog-error" role="alert">
                  {commandError}
                </p>
              ) : null}
              <DialogFooter>
                <Button variant="outline" onClick={() => setReviseOpen(false)}>
                  Cancel
                </Button>
                <Button
                  disabled={!revisionObjective.trim() || command.isPending}
                  onClick={() => {
                    let graph: WorkflowGraphData;
                    try {
                      graph = JSON.parse(
                        revisionGraphJson,
                      ) as WorkflowGraphData;
                      if (
                        !graph ||
                        !Array.isArray(graph.nodes) ||
                        (graph.schemaVersion === 3 &&
                          !Array.isArray(graph.edges))
                      )
                        throw new Error(
                          "The graph needs nodes and, for schema v3, edges arrays.",
                        );
                    } catch (error) {
                      setCommandError(
                        error instanceof Error
                          ? error.message
                          : "Enter valid graph JSON.",
                      );
                      return;
                    }
                    graph.objective = revisionObjective.trim();
                    graph.criteria = revisionCriteria
                      .split("\n")
                      .map((criterion) => criterion.trim())
                      .filter(Boolean);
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
                  Templates keep immutable graph versions and start a new run
                  when selected.
                </DialogDescription>
              </DialogHeader>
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
                      <Button
                        size="sm"
                        variant="outline"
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
                    <b>
                      Run {templateDetail.name} · v{templateDetail.version}
                    </b>
                    <details>
                      <summary>Input schema</summary>
                      <pre>{jsonText(templateDetail.inputSchema)}</pre>
                    </details>
                  </div>
                  <Field>
                    <FieldLabel htmlFor="workflow-template-input">
                      Run input (JSON)
                    </FieldLabel>
                    <Textarea
                      id="workflow-template-input"
                      rows={6}
                      value={templateInput}
                      onChange={(event) =>
                        setTemplateInput(event.currentTarget.value)
                      }
                    />
                  </Field>
                  <Button
                    disabled={templateCommand.isPending}
                    onClick={() => {
                      try {
                        const input = JSON.parse(templateInput) as unknown;
                        templateCommand.mutate({
                          action: "template_run",
                          templateId: templateDetail.templateId,
                          version: templateDetail.version,
                          input,
                        });
                      } catch {
                        setTemplateError(
                          "Enter valid JSON for the template input.",
                        );
                      }
                    }}
                  >
                    {templateCommand.isPending ? (
                      <Spinner data-icon="inline-start" />
                    ) : (
                      <Play data-icon="inline-start" />
                    )}
                    Run template
                  </Button>
                </FieldGroup>
              ) : null}
              {detail.data.graph.schemaVersion === 3 ? (
                <div className="workflow-save-template">
                  <h3>Save current graph as a template</h3>
                  <div className="workflow-save-template-row">
                    <Input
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
                      templateCommand.variables?.action === "template_save" ? (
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
              {templateError ? (
                <p className="workflow-dialog-error" role="alert">
                  {templateError}
                </p>
              ) : null}
              <DialogFooter>
                <Button
                  variant="outline"
                  onClick={() => setTemplatesOpen(false)}
                >
                  Done
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        </>
      ) : null}
    </main>
  );
}
