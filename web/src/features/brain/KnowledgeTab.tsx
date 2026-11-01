import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, Circle, Minus, Plus, Trash2 } from "lucide-react";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ApiError } from "@/lib/http";
import { brainKeys, factLimit, graphApi, type GraphFact } from "./api";
import {
  buildGraph,
  entityDetail,
  fitPoints,
  forceLayout,
  formatUpdated,
  type KnowledgeGraph,
} from "./brain-model";
import {
  BrainConfirm,
  BrainGroupLabel,
  BrainList,
  BrainRow,
} from "./BrainList";

/** The canvas size before it has been measured. */
const initialSize = { width: 640, height: 480 };

function matches(fact: GraphFact, query: string) {
  const needle = query.trim().toLowerCase();
  return (
    !needle ||
    fact.subject.toLowerCase().includes(needle) ||
    fact.object.toLowerCase().includes(needle) ||
    fact.predicate.toLowerCase().includes(needle)
  );
}

export function KnowledgeTab() {
  const facts = useQuery({
    queryKey: brainKeys.facts,
    queryFn: ({ signal }) => graphApi.facts(signal),
  });
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  const items = useMemo(() => facts.data?.items ?? [], [facts.data]);
  const visible = useMemo(
    () => items.filter((fact) => matches(fact, query)),
    [items, query],
  );
  const graph = useMemo(() => buildGraph(visible), [visible]);
  const selected =
    graph.entities.find((entity) => entity.name === picked)?.name ??
    graph.entities[0]?.name ??
    null;

  // The server refuses with 400 while the knowledge graph is turned off.
  if (facts.error instanceof ApiError && facts.error.status === 400)
    return (
      <div className="brain-empty">
        <EmptyState
          title="Knowledge is turned off"
          description={facts.error.message}
        />
      </div>
    );

  return (
    <AsyncContent
      pending={facts.isPending}
      error={facts.error}
      retry={facts.refetch}
      pendingTitle="Loading knowledge…"
      errorTitle="Knowledge is unavailable"
    >
      <div className="brain">
        <BrainList
          label="Knowledge"
          placeholder="Find in knowledge"
          query={query}
          onQuery={setQuery}
        >
          <BrainGroupLabel count={graph.entities.length}>
            Entities
          </BrainGroupLabel>
          {graph.entities.map((entity) => (
            <BrainRow
              key={entity.name}
              selected={entity.name === selected}
              onSelect={() => setPicked(entity.name)}
              icon={<Circle className="size-2.5" />}
              trailing={<span className="brain-count">{entity.degree}</span>}
            >
              {entity.name}
            </BrainRow>
          ))}
          {items.length === 0 ? (
            <p className="brain-list-note">Nothing learned yet.</p>
          ) : graph.entities.length === 0 ? (
            <p className="brain-list-note">No entities match.</p>
          ) : null}
          {items.length >= factLimit ? (
            <p className="brain-list-note">
              Showing the {factLimit} strongest facts.
            </p>
          ) : null}
        </BrainList>
        {graph.entities.length === 0 ? (
          <div className="brain-empty">
            <EmptyState
              title={items.length ? "No matches" : "No knowledge yet"}
              description={
                items.length
                  ? "Try another name or relation."
                  : "Dino builds a graph of people, projects and decisions from your conversations."
              }
            />
          </div>
        ) : (
          <>
            <GraphView graph={graph} selected={selected} onSelect={setPicked} />
            {selected ? (
              <EntityInspector
                name={selected}
                facts={visible}
                onSelect={setPicked}
              />
            ) : null}
          </>
        )}
      </div>
    </AsyncContent>
  );
}

function GraphView({
  graph,
  selected,
  onSelect,
}: {
  graph: KnowledgeGraph;
  selected: string | null;
  onSelect: (name: string) => void;
}) {
  const [zoom, setZoom] = useState(1);
  const canvas = useRef<SVGSVGElement>(null);
  const [{ width, height }, setSize] = useState(initialSize);
  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    // Laying out at the canvas's own size keeps labels at their real type size.
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const { width, height } = entry.contentRect;
      if (width > 0 && height > 0)
        setSize({ width: Math.round(width), height: Math.round(height) });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const layout = useMemo(() => forceLayout(graph), [graph]);
  const positions = useMemo(
    () => fitPoints(layout, width, height),
    [layout, width, height],
  );
  const focus = (selected && positions.get(selected)) || {
    x: width / 2,
    y: height / 2,
  };
  const viewWidth = width / zoom;
  const viewHeight = height / zoom;
  const viewX = Math.min(
    Math.max(focus.x - viewWidth / 2, 0),
    width - viewWidth,
  );
  const viewY = Math.min(
    Math.max(focus.y - viewHeight / 2, 0),
    height - viewHeight,
  );
  const neighbours = new Set(
    graph.edges
      .filter((edge) => edge.from === selected || edge.to === selected)
      .flatMap((edge) => [edge.from, edge.to]),
  );

  return (
    <section className="brain-graph" aria-label="Knowledge graph">
      <div className="flex items-center justify-end gap-1 px-4 py-3">
        <Button
          type="button"
          variant="ghost"
          size="icon"
          aria-label="Zoom out"
          disabled={zoom <= 1}
          onClick={() => setZoom((value) => Math.max(1, value / 1.5))}
        >
          <Minus />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          aria-label="Zoom in"
          disabled={zoom >= 4}
          onClick={() => setZoom((value) => Math.min(4, value * 1.5))}
        >
          <Plus />
        </Button>
      </div>
      <svg
        ref={canvas}
        className="brain-graph-canvas"
        viewBox={`${viewX} ${viewY} ${viewWidth} ${viewHeight}`}
        preserveAspectRatio="xMidYMid meet"
        role="group"
        aria-label={`${graph.entities.length} entities`}
      >
        {graph.edges.map((edge, index) => {
          const from = positions.get(edge.from);
          const to = positions.get(edge.to);
          if (!from || !to || edge.from === edge.to) return null;
          return (
            <line
              key={`${edge.id}-${index}`}
              className="brain-graph-edge"
              data-active={
                edge.from === selected || edge.to === selected ? "" : undefined
              }
              x1={from.x}
              y1={from.y}
              x2={to.x}
              y2={to.y}
            />
          );
        })}
        {graph.entities.map((entity) => {
          const point = positions.get(entity.name);
          if (!point) return null;
          const isSelected = entity.name === selected;
          const radius = 4 + Math.min(entity.degree, 6);
          return (
            <g
              key={entity.name}
              className="brain-graph-node"
              data-selected={isSelected ? "" : undefined}
              transform={`translate(${point.x} ${point.y})`}
              role="button"
              tabIndex={0}
              aria-label={entity.name}
              aria-pressed={isSelected}
              onClick={() => onSelect(entity.name)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onSelect(entity.name);
                }
              }}
            >
              <circle r={radius}>
                <title>{entity.name}</title>
              </circle>
              {/* Only the selection and its neighbours are labelled; the rest name themselves on hover. */}
              {isSelected ? (
                <text y={-radius - 6} textAnchor="middle">
                  {entity.name}
                </text>
              ) : neighbours.has(entity.name) ? (
                // Neighbour labels point away from the selection so they fan out.
                point.x < focus.x ? (
                  <text x={-radius - 4} y={4} textAnchor="end">
                    {entity.name}
                  </text>
                ) : (
                  <text x={radius + 4} y={4}>
                    {entity.name}
                  </text>
                )
              ) : null}
            </g>
          );
        })}
      </svg>
      <p className="brain-graph-foot">
        {graph.entities.length}{" "}
        {graph.entities.length === 1 ? "entity" : "entities"} ·{" "}
        {graph.edges.length}{" "}
        {graph.edges.length === 1 ? "connection" : "connections"}
      </p>
    </section>
  );
}

function EntityInspector({
  name,
  facts,
  onSelect,
}: {
  name: string;
  facts: GraphFact[];
  onSelect: (name: string) => void;
}) {
  const client = useQueryClient();
  const detail = entityDetail(name, facts);
  const [forgetting, setForgetting] = useState<GraphFact | null>(null);
  const remove = useMutation({
    mutationFn: (id: string) => graphApi.deleteFact(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: brainKeys.facts });
      setForgetting(null);
    },
  });
  const latest = detail.facts
    .map((fact) => fact.last_seen_at)
    .sort()
    .at(-1);

  return (
    <aside className="brain-inspector" aria-label={name}>
      <ScrollArea className="min-h-0 flex-1">
        <div className="brain-inspector-body">
          <div className="flex min-w-0 items-center gap-2">
            <h1 className="brain-title">{name}</h1>
            <Badge variant="outline">Entity</Badge>
          </div>
          <p className="brain-meta">
            {detail.facts.length} {detail.facts.length === 1 ? "fact" : "facts"}
            {latest ? ` · Updated ${formatUpdated(latest)}` : ""}
          </p>
          <h2>
            Facts<span className="brain-count">{detail.facts.length}</span>
          </h2>
          <ul className="brain-facts">
            {detail.facts.map((fact) => (
              <li key={fact.id}>
                <div className="brain-fact-copy">
                  {fact.subject} {fact.predicate} {fact.object}
                  {fact.evidence.map((source, index) => (
                    <small key={index} className="brain-fact-source">
                      {source}
                    </small>
                  ))}
                </div>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`Forget “${fact.subject} ${fact.predicate} ${fact.object}”`}
                  onClick={() => {
                    remove.reset();
                    setForgetting(fact);
                  }}
                >
                  <Trash2 />
                </Button>
              </li>
            ))}
          </ul>
          <h2>
            Connections
            <span className="brain-count">{detail.connections.length}</span>
          </h2>
          <ul className="brain-connections">
            {detail.connections.map((connection) => (
              <li key={`${connection.factId}-${connection.other}`}>
                <span className="brain-connection-label">
                  {connection.label}
                </span>
                <ArrowRight
                  className="brain-row-icon size-3.5"
                  aria-hidden="true"
                />
                <Button
                  type="button"
                  variant="link"
                  size="xs"
                  className="min-w-0"
                  onClick={() => onSelect(connection.other)}
                >
                  <span className="truncate">{connection.other}</span>
                </Button>
              </li>
            ))}
          </ul>
        </div>
      </ScrollArea>
      {forgetting ? (
        <BrainConfirm
          title="Forget this fact?"
          description={`Dino stops knowing that ${forgetting.subject} ${forgetting.predicate} ${forgetting.object}. This cannot be undone.`}
          action="Forget"
          busy={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(forgetting.id)}
          onClose={() => setForgetting(null)}
        />
      ) : null}
    </aside>
  );
}
