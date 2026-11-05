import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
import {
  AlertCircle,
  ArrowLeft,
  ArrowRight,
  Circle,
  Pencil,
} from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { WorkflowGraph } from "../workflows/WorkflowGraph";
import { WorkflowInspector, type HubTab } from "../workflows/WorkflowInspector";
import type {
  WorkflowGraph as GraphData,
  WorkflowNode,
} from "../workflows/api";
import {
  humanize,
  nodeKindLabel,
  nodeTitle,
} from "../workflows/workflow-node-model";
import { taskKeys, tasksApi, type TaskSummary } from "../tasks/api";
import { stateLabel } from "../tasks/taskState";
import { processesApi, processKeys } from "./api";
import { ProcessActions, ProcessEditor } from "./ProcessesPage";
import {
  attentionLabel,
  plural,
  useApproveWorkflow,
} from "./workflow-definition";
import "../workflows/workflows.css";

const noStatuses = new Map();

function NodeAvatar({ node }: { node: WorkflowNode }) {
  const mark =
    node.capability === "script"
      ? "JS"
      : node.capability === "function"
        ? "ƒ"
        : nodeKindLabel(node).slice(0, 1);
  return (
    <span
      className={`wd-av${node.capability === "script" || node.capability === "function" ? " g" : ""}`}
      aria-hidden="true"
    >
      {mark}
    </span>
  );
}

function StepLink({
  nodeId,
  onSelectNode,
}: {
  nodeId: string;
  onSelectNode: (id: string) => void;
}) {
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

function Checks({ items }: { items: string[] }) {
  return (
    <ul className="wd-checks">
      {items.map((item, index) => (
        <li key={`${index}-${item}`}>
          <Circle className="wd-ic" aria-hidden="true" />
          <span>{item}</span>
        </li>
      ))}
    </ul>
  );
}

/** One saved step: what it does, what it takes and gives, how it is checked. */
function StepPanel({
  graph,
  node,
  onSelectNode,
}: {
  graph: GraphData;
  node: WorkflowNode;
  onSelectNode: (id: string) => void;
}) {
  const downstream = graph.nodes.filter((item) =>
    item.dependsOn.includes(node.id),
  );
  const checks = node.validator?.criteria ?? [];
  return (
    <div className="wd-panel">
      <div className="wd-node">
        <NodeAvatar node={node} />
        <div className="wd-nm">
          <h3 title={node.id}>{nodeTitle(node)}</h3>
          <p>{nodeKindLabel(node)}</p>
        </div>
      </div>
      {node.instructions ? (
        <p className="wd-text">{node.instructions}</p>
      ) : null}
      {checks.length ? (
        <section className="wd-sec">
          <h4>
            Step criteria <b>{checks.length}</b>
          </h4>
          <Checks items={checks} />
        </section>
      ) : null}
      <section className="wd-sec">
        <h4>Data</h4>
        <ul className="wd-io">
          {node.inputs.length ? (
            node.inputs.map((input) => {
              const source = node.dependsOn.find((dependency) =>
                graph.nodes
                  .find((item) => item.id === dependency)
                  ?.outputs.includes(input),
              );
              return (
                <li key={`in-${input}`}>
                  <ArrowLeft className="wd-ic" aria-label="Takes in" />
                  <span className="wd-art">{humanize(input)}</span>
                  <span className="wd-mut">
                    {source ? (
                      <>
                        from{" "}
                        <StepLink nodeId={source} onSelectNode={onSelectNode} />
                      </>
                    ) : (
                      "from the Task"
                    )}
                  </span>
                </li>
              );
            })
          ) : (
            <li className="wd-mut">
              <ArrowLeft className="wd-ic" aria-label="Takes in" />
              {node.dependsOn.length ? "Runs after earlier steps" : "No input"}
            </li>
          )}
          {node.outputs.map((value) => {
            const consumer = downstream.find((item) =>
              item.inputs.includes(value),
            );
            return (
              <li key={`out-${value}`}>
                <ArrowRight className="wd-ic" aria-label="Produces" />
                <span className="wd-art">{humanize(value)}</span>
                <span className="wd-mut">
                  {consumer ? (
                    <>
                      to{" "}
                      <StepLink
                        nodeId={consumer.id}
                        onSelectNode={onSelectNode}
                      />
                    </>
                  ) : (
                    "Workflow result"
                  )}
                </span>
              </li>
            );
          })}
        </ul>
      </section>
    </div>
  );
}

function WorkflowTasks({
  items,
  pending,
}: {
  items: TaskSummary[];
  pending: boolean;
}) {
  if (pending)
    return (
      <p className="workflow-muted" role="status">
        Loading Tasks…
      </p>
    );
  if (!items.length)
    return <p className="workflow-muted">No Task uses this Workflow yet.</p>;
  return (
    <ul className="wd-runs" aria-label="Tasks using this Workflow">
      {items.map((task) => (
        <li key={task.id}>
          <Link to={`/tasks/${encodeURIComponent(task.id)}`}>
            <span className="wd-rt">
              <b title={task.title}>{task.title}</b>
            </span>
            <span className="wd-rm">
              <span className="wd-mut">{stateLabel(task.state)}</span>
            </span>
          </Link>
        </li>
      ))}
    </ul>
  );
}

export function WorkflowDefinitionPage() {
  const { id = "" } = useParams();
  const client = useQueryClient();
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
  });
  const process = processes.data?.items.find((item) => item.id === id);
  const tasks = useQuery({
    queryKey: taskKeys.list(""),
    queryFn: ({ signal }) => tasksApi.list("", signal),
  });
  const workflowTasks = (tasks.data?.items ?? []).filter(
    (task) => task.preferredProcessId === id || task.currentProcessId === id,
  );
  const { approve, approvingId, approvalError } = useApproveWorkflow();
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [hubOpen, setHubOpen] = useState(true);
  const [activeTab, setActiveTab] = useState<HubTab>("node");
  const [editing, setEditing] = useState(false);
  const graph = process?.graph;
  const nodes = graph?.nodes ?? [];
  const node =
    nodes.find((item) => item.id === selectedNodeId) ?? nodes[0] ?? null;
  const attention = process ? attentionLabel(process) : null;

  function selectNode(nodeId: string) {
    setSelectedNodeId(nodeId);
    setActiveTab("node");
    setHubOpen(true);
  }

  return (
    <section
      className="workflow-detail-page"
      aria-label="Workflow"
      data-details-open={hubOpen}
    >
      <h1 className="sr-only">{process?.name ?? "Workflow"}</h1>
      {processes.isPending ? (
        <div className="workflow-detail-state" role="status">
          <Spinner /> Loading workflow…
        </div>
      ) : !process || !graph ? (
        <div className="workflow-detail-error">
          <Alert appearance="inline" variant="destructive">
            <AlertCircle />
            <AlertTitle>Unable to show this Workflow</AlertTitle>
            <AlertDescription>
              {processes.error
                ? String(processes.error)
                : "It does not exist or has no saved steps."}
            </AlertDescription>
          </Alert>
          <div className="workflow-error-actions">
            <Button
              variant="ghost"
              nativeButton={false}
              render={<Link to="/workflows" />}
            >
              Back to Workflows
            </Button>
          </div>
        </div>
      ) : (
        <div className="workflow-canvas-stage" data-details-open={hubOpen}>
          <WorkflowGraph
            key={`${process.id}:${process.version}`}
            graph={graph}
            statuses={noStatuses}
            selectedNodeId={node?.id ?? null}
            onSelectNode={selectNode}
            preview
            summary={
              <span>
                {plural(nodes.length, "step")} ·{" "}
                {plural(process.completionCriteria.length, "check")}
              </span>
            }
          />
          <div className="workflow-stage-top">
            {approvalError ? (
              <div className="workflow-stage-notes">
                <div className="workflow-state-note danger" role="alert">
                  <AlertCircle aria-hidden="true" />
                  <span>{String(approvalError)}</span>
                </div>
              </div>
            ) : null}
            <div
              className="workflow-toolbar"
              role="toolbar"
              aria-label="Workflow actions"
            >
              <Button
                size="sm"
                variant="ghost"
                nativeButton={false}
                render={<Link to="/workflows" />}
              >
                <ArrowLeft data-icon="inline-start" />
                Workflows
              </Button>
              <span className="workflow-toolbar-meta">
                {attention ? (
                  <Badge variant="outline">{attention}</Badge>
                ) : null}
                Version {process.version}
              </span>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => setEditing(true)}
              >
                <Pencil data-icon="inline-start" />
                Edit
              </Button>
              <ProcessActions
                process={process}
                approving={approvingId === process.id}
                onApprove={() => void approve(process)}
              />
            </div>
          </div>
          <WorkflowInspector
            open={hubOpen}
            activeTab={activeTab}
            onTabChange={setActiveTab}
            onToggle={() => setHubOpen((open) => !open)}
            runsLabel="Tasks"
            runCount={workflowTasks.length}
            criteriaCount={String(process.completionCriteria.length)}
            summary={{
              title: process.name,
              meta: process.purpose,
              status: attention ? (
                <Badge variant="outline">{attention}</Badge>
              ) : null,
            }}
            workflows={
              <WorkflowTasks items={workflowTasks} pending={tasks.isPending} />
            }
            node={
              node ? (
                <StepPanel
                  graph={graph}
                  node={node}
                  onSelectNode={selectNode}
                />
              ) : (
                <p className="workflow-muted">This Workflow has no steps.</p>
              )
            }
            criteria={
              <div className="wd-panel">
                <section className="wd-sec">
                  <h4>Done when</h4>
                  <Checks items={process.completionCriteria} />
                </section>
                <p className="workflow-muted">
                  The Workflow validator checks these against the outputs of
                  every step when a Task runs.
                </p>
              </div>
            }
          />
        </div>
      )}
      {editing && process ? (
        <ProcessEditor
          process={process}
          onClose={() => setEditing(false)}
          onSaved={async () => {
            setEditing(false);
            await client.invalidateQueries({ queryKey: processKeys.all });
          }}
        />
      ) : null}
    </section>
  );
}
