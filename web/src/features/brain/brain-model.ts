import type { GraphFact, MemoryFile, SkillEvals, SkillRecord } from "./api";

export const brainTabs = ["memory", "knowledge", "skills"] as const;
export type BrainTab = (typeof brainTabs)[number];

export function brainTab(value: string | undefined): BrainTab | null {
  return brainTabs.find((tab) => tab === value) ?? null;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatUpdated(iso: string, timeZone?: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const day = new Intl.DateTimeFormat("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
    timeZone,
  }).format(at);
  const time = new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
    timeZone,
  }).format(at);
  return `${day}, ${time}`;
}

/** "12 lines · 377 B · Updated 1 Oct 2026, 18:04", as in the mock. */
export function fileMeta(file: MemoryFile, timeZone?: string): string {
  if (!file.exists) return "Not written yet";
  const parts = [
    `${file.lineCount} ${file.lineCount === 1 ? "line" : "lines"}`,
    formatBytes(file.sizeBytes),
  ];
  if (file.updatedAt)
    parts.push(`Updated ${formatUpdated(file.updatedAt, timeZone)}`);
  return parts.join(" · ");
}

/** The `YYYY-MM-DD` of a daily note labelled `memory/daily/<date>.md`. */
export function dailyDate(name: string): string | null {
  return /(?:^|\/)(\d{4}-\d{2}-\d{2})\.md$/.exec(name)?.[1] ?? null;
}

export type GraphEntity = { name: string; degree: number };
export type GraphEdge = { id: string; from: string; to: string; label: string };
export type KnowledgeGraph = { entities: GraphEntity[]; edges: GraphEdge[] };

/** Entities are the subjects and objects of facts, busiest first. */
export function buildGraph(facts: GraphFact[]): KnowledgeGraph {
  const degree = new Map<string, number>();
  const bump = (name: string) => degree.set(name, (degree.get(name) ?? 0) + 1);
  const edges = facts.map((fact) => {
    bump(fact.subject);
    if (fact.object !== fact.subject) bump(fact.object);
    return {
      id: fact.id,
      from: fact.subject,
      to: fact.object,
      label: fact.predicate,
    };
  });
  const entities = [...degree.entries()]
    .map(([name, count]) => ({ name, degree: count }))
    .sort((left, right) => right.degree - left.degree);
  return { entities, edges };
}

export type EntityConnection = {
  factId: string;
  label: string;
  other: string;
};

export function entityDetail(name: string, facts: GraphFact[]) {
  const own = facts.filter(
    (fact) => fact.subject === name || fact.object === name,
  );
  const connections: EntityConnection[] = own
    .filter((fact) => fact.subject !== fact.object)
    .map((fact) =>
      fact.subject === name
        ? { factId: fact.id, label: fact.predicate, other: fact.object }
        : {
            factId: fact.id,
            label: `${fact.predicate} (from)`,
            other: fact.subject,
          },
    );
  return { facts: own, connections };
}

export type Point = { x: number; y: number };

/** Lays the graph out and fits it inside a `width` × `height` box. */
export function layoutGraph(
  graph: KnowledgeGraph,
  width: number,
  height: number,
  padding = 32,
): Map<string, Point> {
  return fitPoints(forceLayout(graph), width, height, padding);
}

/**
 * A deterministic force layout in unit space: entities start on a spiral,
 * busiest in the middle, repel each other, are pulled together along their
 * connections and held near the centre so unconnected groups stay close.
 */
export function forceLayout(graph: KnowledgeGraph): Map<string, Point> {
  const count = graph.entities.length;
  // The simulation runs in a unit square; fitting scales it afterwards.
  const k = 1 / Math.sqrt(Math.max(count, 1));
  type Node = Point & { name: string; dx: number; dy: number };
  const goldenAngle = Math.PI * (3 - Math.sqrt(5));
  const nodes: Node[] = graph.entities.map((entity, index) => {
    const radius = 0.5 * Math.sqrt((index + 0.5) / Math.max(count, 1));
    return {
      name: entity.name,
      x: radius * Math.cos(index * goldenAngle),
      y: radius * Math.sin(index * goldenAngle),
      dx: 0,
      dy: 0,
    };
  });
  const byName = new Map(nodes.map((node) => [node.name, node]));
  const links = graph.edges.flatMap((edge) => {
    const from = byName.get(edge.from);
    const to = byName.get(edge.to);
    return from && to && from !== to ? [[from, to] as const] : [];
  });
  const iterations = count > 1 ? 300 : 0;
  // Pushes `a` away from `b` by `force(distance)`, and `b` the other way.
  const push = (a: Node, b: Node, force: (distance: number) => number) => {
    const dx = a.x - b.x;
    const dy = a.y - b.y;
    const distance = Math.max(Math.hypot(dx, dy), 0.01);
    const fx = (dx / distance) * force(distance);
    const fy = (dy / distance) * force(distance);
    a.dx += fx;
    a.dy += fy;
    b.dx -= fx;
    b.dy -= fy;
  };
  for (let step = 0; step < iterations; step++) {
    const temperature = 0.1 * (1 - step / iterations);
    nodes.forEach((node, index) => {
      for (let other = index + 1; other < nodes.length; other++)
        push(node, nodes[other]!, (distance) => (k * k) / distance);
    });
    for (const [from, to] of links)
      push(from, to, (distance) => -(distance * distance) / k);
    for (const node of nodes) {
      // Gravity keeps unconnected groups from drifting apart.
      node.dx -= 2 * node.x;
      node.dy -= 2 * node.y;
      const length = Math.max(Math.hypot(node.dx, node.dy), 0.0001);
      const move = Math.min(length, temperature);
      node.x += (node.dx / length) * move;
      node.y += (node.dy / length) * move;
      node.dx = 0;
      node.dy = 0;
    }
  }
  return new Map(nodes.map((node) => [node.name, { x: node.x, y: node.y }]));
}

/** Scales and centres points into the box, keeping their proportions. */
export function fitPoints(
  points: Map<string, Point>,
  width: number,
  height: number,
  padding = 32,
): Map<string, Point> {
  const xs = [...points.values()].map((point) => point.x);
  const ys = [...points.values()].map((point) => point.y);
  const minX = Math.min(...xs);
  const minY = Math.min(...ys);
  const spanX = Math.max(...xs) - minX;
  const spanY = Math.max(...ys) - minY;
  const scale = Math.min(
    spanX > 0 ? (width - 2 * padding) / spanX : Infinity,
    spanY > 0 ? (height - 2 * padding) / spanY : Infinity,
  );
  const fit = Number.isFinite(scale) ? scale : 0;
  const offsetX = (width - spanX * fit) / 2;
  const offsetY = (height - spanY * fit) / 2;
  return new Map(
    [...points].map(([name, point]) => [
      name,
      {
        x: offsetX + (point.x - minX) * fit,
        y: offsetY + (point.y - minY) * fit,
      },
    ]),
  );
}

export function groupSkills(items: SkillRecord[]) {
  const sorted = [...items].sort((left, right) =>
    left.name.localeCompare(right.name),
  );
  return {
    yours: sorted.filter((skill) => !skill.isBuiltIn),
    builtIn: sorted.filter((skill) => skill.isBuiltIn),
  };
}

/** Mirrors the server's rule: 1-64 lowercase letters, digits and single hyphens. */
export function validSkillName(name: string): boolean {
  return name.length <= 64 && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name);
}

export type EvalStatus = "none" | "not-run" | "passed" | "failed" | "running";

export function evalStatus(evals: SkillEvals | null): EvalStatus {
  if (!evals) return "none";
  const status = evals.lastRun?.status;
  if (status === "passed" || status === "failed" || status === "running")
    return status;
  return "not-run";
}

export const evalLabel: Record<EvalStatus, string> = {
  none: "No evals",
  "not-run": "Not run yet",
  passed: "Evals passed",
  failed: "Evals failing",
  running: "Evals running",
};
