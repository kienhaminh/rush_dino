import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  CircleDashed,
  CircleHelp,
  CircleX,
  LoaderCircle,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import type { WorkflowGraph as WorkflowGraphData } from "./api";
import "./WorkflowGraph.css";

export type NodeStatus =
  "succeeded" | "running" | "waiting" | "failed" | "pending";

type PositionedNode = {
  id: string;
  title: string;
  capability: string;
  status: NodeStatus;
  x: number;
  y: number;
};

const nodeSize = { width: 202, height: 96 };
const graphPadding = 24;
const zoomControlsClearance = 60;
const maximumZoom = 1.5;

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
  const positioned = new Map<string, PositionedNode>();
  for (const [column, nodes] of columns) {
    const offset = (nodes.length - 1) / 2;
    nodes.forEach((node, row) => {
      positioned.set(node.id, {
        id: node.id,
        title: node.id.replace(/[_-]/g, " "),
        capability:
          node.capability === "script"
            ? "Script"
            : node.capability === "function"
              ? "Function"
              : node.capability === "agent_session"
                ? "Agent session"
                : "Agent task",
        status: statuses.get(node.id) ?? "pending",
        x: column * 270,
        y: (row - offset) * 142,
      });
    });
  }
  const values = [...positioned.values()];
  if (values.length === 0) {
    return { nodes: values, byId: positioned, width: 320, height: 320 };
  }

  const minX = Math.min(...values.map((node) => node.x));
  const minY = Math.min(...values.map((node) => node.y));
  const maxX = Math.max(...values.map((node) => node.x + nodeSize.width));
  const maxY = Math.max(...values.map((node) => node.y + nodeSize.height));
  const width = maxX - minX;
  const height = maxY - minY;
  values.forEach((node) => {
    node.x -= minX;
    node.y -= minY;
  });
  return {
    nodes: values,
    byId: positioned,
    width,
    height,
  };
}

function statusLabel(status: NodeStatus) {
  if (status === "succeeded") return "Done";
  if (status === "running") return "Running";
  if (status === "waiting") return "Waiting";
  if (status === "failed") return "Failed";
  return "Pending";
}

function StatusIcon({ status }: { status: NodeStatus }) {
  if (status === "succeeded") return <Check aria-hidden="true" />;
  if (status === "running")
    return <LoaderCircle className="workflow-spin" aria-hidden="true" />;
  if (status === "failed") return <CircleX aria-hidden="true" />;
  if (status === "waiting") return <CircleHelp aria-hidden="true" />;
  return <CircleDashed aria-hidden="true" />;
}

export function WorkflowGraph({
  graph,
  statuses,
  selectedNodeId,
  onSelectNode,
}: {
  graph: WorkflowGraphData;
  statuses: Map<string, NodeStatus>;
  selectedNodeId: string | null;
  onSelectNode: (nodeId: string) => void;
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
  const availableWidth = Math.max(1, viewport.width - graphPadding * 2);
  const availableHeight = Math.max(
    1,
    viewport.height - graphPadding * 2 - zoomControlsClearance,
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
  const minimumZoom = Math.min(0.45, fit);
  const scale = zoom ?? fit;
  const worldLeft = viewport.width
    ? graphPadding + (availableWidth - world.width * scale) / 2
    : graphPadding;
  const worldTop = viewport.height
    ? graphPadding + (availableHeight - world.height * scale) / 2
    : graphPadding;

  useEffect(() => {
    const element = canvasRef.current;
    if (!element) return;
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry)
        setViewport({
          width: entry.contentRect.width,
          height: entry.contentRect.height,
        });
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

  return (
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
            left: worldLeft,
            top: worldTop,
          }}
        >
          <svg
            className="workflow-edges"
            width={world.width}
            height={world.height}
            aria-hidden="true"
          >
            <defs>
              <marker
                id="workflow-arrow"
                markerWidth="8"
                markerHeight="8"
                refX="6"
                refY="4"
                orient="auto"
              >
                <path
                  d="M1 1 6 4 1 7"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.3"
                />
              </marker>
            </defs>
            {graph.edges.map((edge, index) => {
              const from = world.byId.get(edge.from);
              const to = world.byId.get(edge.to);
              if (!from || !to) return null;
              const x1 = from.x + nodeSize.width;
              const y1 = from.y + nodeSize.height / 2;
              const x2 = to.x;
              const y2 = to.y + nodeSize.height / 2;
              const reach = Math.max(28, (x2 - x1) / 2);
              const complete =
                from.status === "succeeded" && to.status === "succeeded";
              const active =
                from.status === "running" || to.status === "running";
              return (
                <path
                  key={`${edge.from}-${edge.to}-${index}`}
                  className={complete ? "complete" : active ? "active" : "idle"}
                  d={`M ${x1} ${y1} C ${x1 + reach} ${y1}, ${x2 - reach} ${y2}, ${x2 - 8} ${y2}`}
                  markerEnd="url(#workflow-arrow)"
                />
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
              aria-label={`${node.title}, ${node.capability}, ${statusLabel(node.status)}. Select to inspect details.`}
              onPointerDown={(event) => event.stopPropagation()}
              onClick={() => onSelectNode(node.id)}
            >
              <span className="workflow-node-title">{node.title}</span>
              <span className="workflow-node-kind">{node.capability}</span>
              <span className="workflow-node-state">
                <StatusIcon status={node.status} />
                <span>{statusLabel(node.status)}</span>
              </span>
            </button>
          ))}
        </div>
      ) : (
        <div className="workflow-graph-empty">This revision has no steps.</div>
      )}
      <div
        className="workflow-zoom-controls"
        role="group"
        aria-label="Graph zoom controls"
      >
        <Button
          type="button"
          aria-label="Zoom out"
          variant="ghost"
          size="icon-sm"
          onClick={() => setZoom(Math.max(minimumZoom, scale * 0.85))}
        >
          <ZoomOut aria-hidden="true" />
        </Button>
        <output
          className="workflow-zoom-value"
          aria-label="Graph zoom"
          aria-live="polite"
        >
          {Math.round(scale * 100)}%
        </output>
        <Button
          type="button"
          aria-label="Zoom in"
          variant="ghost"
          size="icon-sm"
          onClick={() => setZoom(Math.min(maximumZoom, scale * 1.15))}
        >
          <ZoomIn aria-hidden="true" />
        </Button>
        <Button
          type="button"
          aria-label="Fit graph"
          variant="ghost"
          size="sm"
          onClick={() => {
            setZoom(null);
            setPan({ x: 0, y: 0 });
          }}
        >
          Fit
        </Button>
      </div>
    </div>
  );
}
