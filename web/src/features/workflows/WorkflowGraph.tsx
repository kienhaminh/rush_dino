import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Maximize2, Minus, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { WorkflowGraph as WorkflowGraphData, WorkflowNode } from "./api";
import {
  humanize,
  nodeKindLabel,
  nodeTitle,
  statusLabel,
  type NodeStatus,
} from "./workflow-node-model";
import "./WorkflowGraph.css";

export type { NodeStatus } from "./workflow-node-model";

type PositionedNode = {
  id: string;
  title: string;
  node: WorkflowNode;
  status: NodeStatus;
  x: number;
  y: number;
};

const nodeSize = { width: 190, height: 76 };
const columnGap = 40;
const rowGap = 18;
const graphPadding = { left: 24, top: 64, right: 24, bottom: 24 };
const minimumZoomLimit = 0.4;
const maximumZoom = 2;

const statusCountLabels: [NodeStatus, string][] = [
  ["succeeded", "succeeded"],
  ["running", "running"],
  ["waiting", "waiting"],
  ["failed", "failed"],
  ["pending", "pending"],
];

function layout(graph: WorkflowGraphData, statuses: Map<string, NodeStatus>) {
  const rank = new Map<string, number>();
  const byId = new Map(graph.nodes.map((node) => [node.id, node]));
  const visiting = new Set<string>();
  const getRank = (id: string): number => {
    const cached = rank.get(id);
    if (cached !== undefined) return cached;
    const node = byId.get(id);
    if (!node || visiting.has(id)) return 0;
    visiting.add(id);
    const value = node.dependsOn.length
      ? Math.max(...node.dependsOn.map((dependency) => getRank(dependency) + 1))
      : 0;
    visiting.delete(id);
    rank.set(id, value);
    return value;
  };
  graph.nodes.forEach((node) => getRank(node.id));
  const columns = new Map<number, typeof graph.nodes>();
  for (const node of graph.nodes) {
    const column = rank.get(node.id) ?? 0;
    columns.set(column, [...(columns.get(column) ?? []), node]);
  }
  const tallest = Math.max(0, ...[...columns.values()].map((n) => n.length));
  const positioned = new Map<string, PositionedNode>();
  for (const [column, nodes] of columns) {
    const offset = (tallest - nodes.length) / 2;
    nodes.forEach((node, row) => {
      positioned.set(node.id, {
        id: node.id,
        title: nodeTitle(node),
        node,
        status: statuses.get(node.id) ?? "pending",
        x: column * (nodeSize.width + columnGap),
        y: (row + offset) * (nodeSize.height + rowGap),
      });
    });
  }
  const values = [...positioned.values()];
  if (values.length === 0) {
    return { nodes: values, byId: positioned, width: 320, height: 320 };
  }
  const width = Math.max(...values.map((node) => node.x + nodeSize.width));
  const height = Math.max(...values.map((node) => node.y + nodeSize.height));
  return { nodes: values, byId: positioned, width, height };
}

export function NodeStatusIcon({ status }: { status: NodeStatus }) {
  return (
    <svg
      className={`workflow-status-icon ${status}`}
      viewBox="0 0 16 16"
      aria-hidden="true"
    >
      {status === "succeeded" ? (
        <>
          <circle cx="8" cy="8" r="6.25" />
          <path d="m5.3 8.2 1.9 1.9 3.6-3.9" />
        </>
      ) : status === "running" ? (
        <>
          <circle className="track" cx="8" cy="8" r="6.25" />
          <path d="M8 1.75a6.25 6.25 0 0 1 6.25 6.25" />
        </>
      ) : status === "waiting" ? (
        <>
          <circle cx="8" cy="8" r="6.25" />
          <path d="M8 4.8v3.6M8 10.7v.1" />
        </>
      ) : status === "failed" ? (
        <>
          <circle cx="8" cy="8" r="6.25" />
          <path d="m5.7 5.7 4.6 4.6M10.3 5.7l-4.6 4.6" />
        </>
      ) : (
        <circle cx="8" cy="8" r="6.25" strokeDasharray="2.3 2.7" />
      )}
    </svg>
  );
}

export function NodeKindMark({ node }: { node: WorkflowNode }) {
  if (node.capability === "function")
    return <span className="workflow-kind-mark function">ƒ</span>;
  if (node.capability === "script")
    return <span className="workflow-kind-mark script">JS</span>;
  return (
    <span className="workflow-kind-mark agent">
      {nodeKindLabel(node).slice(0, 1)}
    </span>
  );
}

function nodeStatusText(
  node: PositionedNode,
  statuses: Map<string, NodeStatus>,
  durations: Map<string, string>,
) {
  const duration = durations.get(node.id);
  if (node.status === "succeeded")
    return duration ? `Done · ${duration}` : "Done";
  if (node.status === "running")
    return duration ? `Running · ${duration}` : "Running";
  if (node.status === "waiting") return "Needs review";
  if (node.status === "failed") return "Failed";
  const blocking = node.node.dependsOn.filter(
    (dependency) => statuses.get(dependency) !== "succeeded",
  ).length;
  return blocking
    ? `Waiting for ${blocking} ${blocking === 1 ? "step" : "steps"}`
    : "Queued";
}

export function WorkflowGraph({
  graph,
  statuses,
  durations = new Map(),
  selectedNodeId,
  onSelectNode,
  summary,
}: {
  graph: WorkflowGraphData;
  statuses: Map<string, NodeStatus>;
  durations?: Map<string, string>;
  selectedNodeId: string | null;
  onSelectNode: (nodeId: string) => void;
  summary?: ReactNode;
}) {
  const canvasRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{
    x: number;
    y: number;
    panX: number;
    panY: number;
  } | null>(null);
  const world = useMemo(() => layout(graph, statuses), [graph, statuses]);
  const [viewport, setViewport] = useState({ width: 0, height: 0 });
  const [zoom, setZoom] = useState<number | null>(null);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const availableWidth = Math.max(
    1,
    viewport.width - graphPadding.left - graphPadding.right,
  );
  const availableHeight = Math.max(
    1,
    viewport.height - graphPadding.top - graphPadding.bottom,
  );
  const fit = useMemo(() => {
    if (!viewport.width || !viewport.height) return 1;
    return Math.min(
      1,
      availableWidth / world.width,
      availableHeight / world.height,
    );
  }, [
    availableHeight,
    availableWidth,
    viewport.height,
    viewport.width,
    world.height,
    world.width,
  ]);
  const minimumZoom = Math.min(minimumZoomLimit, fit);
  const scale = zoom ?? fit;
  const worldOffsetX = (availableWidth - world.width * scale) / 2;
  const worldOffsetY = (availableHeight - world.height * scale) / 2;
  const counts = useMemo(() => {
    const result = new Map<NodeStatus, number>();
    for (const node of world.nodes)
      result.set(node.status, (result.get(node.status) ?? 0) + 1);
    return result;
  }, [world.nodes]);

  useEffect(() => {
    const element = canvasRef.current;
    if (!element) return;
    let lastWidth = 0;
    let lastHeight = 0;
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const { width, height } = entry.contentRect;
      if (width === lastWidth && height === lastHeight) return;
      lastWidth = width;
      lastHeight = height;
      setViewport({ width, height });
      setZoom(null);
      setPan({ x: 0, y: 0 });
      dragRef.current = null;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const pointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if ((event.target as HTMLElement).closest("button")) return;
    dragRef.current = {
      x: event.clientX,
      y: event.clientY,
      panX: pan.x,
      panY: pan.y,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const pointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const start = dragRef.current;
    if (!start) return;
    setPan({
      x: start.panX + event.clientX - start.x,
      y: start.panY + event.clientY - start.y,
    });
  };
  const pointerUp = () => (dragRef.current = null);
  const wheel = (event: React.WheelEvent<HTMLDivElement>) => {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    setZoom((current) =>
      Math.max(
        minimumZoom,
        Math.min(
          maximumZoom,
          (current ?? fit) * (event.deltaY < 0 ? 1.08 : 0.92),
        ),
      ),
    );
  };

  const edges = graph.edges.flatMap((edge, index) => {
    const from = world.byId.get(edge.from);
    const to = world.byId.get(edge.to);
    if (!from || !to) return [];
    const x1 = from.x + nodeSize.width;
    const y1 = from.y + nodeSize.height / 2;
    const x2 = to.x;
    const y2 = to.y + nodeSize.height / 2;
    const reach = Math.max(28, (x2 - x1) / 2);
    const highlighted =
      selectedNodeId === edge.from || selectedNodeId === edge.to;
    const kind = highlighted
      ? "highlight"
      : to.status === "running"
        ? "active"
        : to.status === "succeeded"
          ? "complete"
          : "idle";
    const label = humanize(
      from.node.outputs.find((output) => to.node.inputs.includes(output)) ?? "",
    );
    return [
      {
        key: `${edge.from}-${edge.to}-${index}`,
        kind,
        highlighted,
        label,
        x1,
        y1,
        x2,
        y2,
        d: `M ${x1} ${y1} C ${x1 + reach} ${y1}, ${x2 - reach} ${y2}, ${x2 - 1} ${y2}`,
        title: `${from.title} → ${to.title}`,
      },
    ];
  });
  const ordered = [
    ...edges.filter((edge) => !edge.highlighted),
    ...edges.filter((edge) => edge.highlighted),
  ];

  return (
    <>
      <div
        ref={canvasRef}
        className="workflow-canvas"
        onPointerDown={pointerDown}
        onPointerMove={pointerMove}
        onPointerUp={pointerUp}
        onPointerCancel={pointerUp}
        onWheel={wheel}
        aria-label="Workflow graph. Hold and drag to pan; use Control or Command with the wheel to zoom."
      >
        {world.nodes.length ? (
          <div
            className="workflow-world"
            style={{
              width: world.width,
              height: world.height,
              transform: `translate(${pan.x}px, ${pan.y}px) scale(${scale})`,
              left: graphPadding.left + worldOffsetX,
              top: graphPadding.top + worldOffsetY,
            }}
          >
            <svg
              className="workflow-edges"
              width={world.width}
              height={world.height}
              aria-hidden="true"
            >
              <defs>
                {["complete", "idle", "active", "highlight"].map((kind) => (
                  <marker
                    key={kind}
                    id={`workflow-arrow-${kind}`}
                    viewBox="0 0 8 8"
                    refX="7"
                    refY="4"
                    markerWidth="8"
                    markerHeight="8"
                    markerUnits="userSpaceOnUse"
                    orient="auto"
                  >
                    <path
                      className={`workflow-edge-marker ${kind}`}
                      d="M1.5 1.2 6.5 4 1.5 6.8"
                    />
                  </marker>
                ))}
              </defs>
              {ordered.map((edge) => (
                <path
                  key={edge.key}
                  className={edge.kind}
                  d={edge.d}
                  markerEnd={`url(#workflow-arrow-${edge.kind})`}
                >
                  <title>{edge.title}</title>
                </path>
              ))}
              {ordered
                .filter(
                  (edge) =>
                    edge.highlighted &&
                    edge.label &&
                    edge.x2 - edge.x1 >= edge.label.length * 6.3 + 28,
                )
                .map((edge) => {
                  const width = edge.label.length * 6.3 + 16;
                  const x = (edge.x1 + edge.x2) / 2;
                  const y = (edge.y1 + edge.y2) / 2;
                  return (
                    <g className="workflow-edge-label" key={`${edge.key}-l`}>
                      <rect
                        x={x - width / 2}
                        y={y - 9}
                        width={width}
                        height={18}
                        rx={9}
                      />
                      <text x={x} y={y + 3.6} textAnchor="middle">
                        {edge.label}
                      </text>
                    </g>
                  );
                })}
            </svg>
            {world.nodes.map((node) => (
              <button
                key={node.id}
                type="button"
                className={`workflow-node workflow-node-${node.status}${selectedNodeId === node.id ? " selected" : ""}`}
                title={node.title}
                style={{
                  left: node.x,
                  top: node.y,
                  width: nodeSize.width,
                  height: nodeSize.height,
                }}
                aria-pressed={selectedNodeId === node.id}
                aria-label={`${node.title}, ${nodeKindLabel(node.node)}, ${statusLabel(node.status)}. Select to inspect details.`}
                onPointerDown={(event) => event.stopPropagation()}
                onClick={() => onSelectNode(node.id)}
              >
                <span className="workflow-node-title-row">
                  <NodeStatusIcon status={node.status} />
                  <span className="workflow-node-title">{node.title}</span>
                </span>
                <span className="workflow-node-kind">
                  <NodeKindMark node={node.node} />
                  <span>{nodeKindLabel(node.node)}</span>
                </span>
                <span className="workflow-node-state">
                  {nodeStatusText(node, statuses, durations)}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="workflow-graph-empty">
            This revision has no steps.
          </div>
        )}
      </div>
      <div className="workflow-graph-bar">
        {summary ? (
          <div className="workflow-graph-legend">{summary}</div>
        ) : null}
        <div className="workflow-graph-bar-row">
          <div className="workflow-graph-legend workflow-status-legend">
            {statusCountLabels
              .filter(([status]) => counts.get(status))
              .map(([status, label]) => (
                <span key={status}>
                  <i className={`workflow-status-dot ${status}`} />
                  {counts.get(status)} {label}
                </span>
              ))}
          </div>
          <div
            className="workflow-zoom-controls"
            role="group"
            aria-label="Graph zoom controls"
          >
            <Button
              variant="ghost"
              size="icon-sm"
              className="rounded-full"
              aria-label="Zoom out"
              title="Zoom out"
              onClick={() => setZoom(Math.max(minimumZoom, scale / 1.2))}
            >
              <Minus aria-hidden="true" />
            </Button>
            <output
              className="workflow-zoom-value"
              aria-label="Graph zoom"
              aria-live="polite"
            >
              {Math.round(scale * 100)}%
            </output>
            <Button
              variant="ghost"
              size="icon-sm"
              className="rounded-full"
              aria-label="Zoom in"
              title="Zoom in"
              onClick={() => setZoom(Math.min(maximumZoom, scale * 1.2))}
            >
              <Plus aria-hidden="true" />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className="rounded-full"
              aria-label="Fit graph"
              title="Fit graph"
              onClick={() => {
                setZoom(null);
                setPan({ x: 0, y: 0 });
              }}
            >
              <Maximize2 aria-hidden="true" />
            </Button>
          </div>
        </div>
      </div>
    </>
  );
}
