import { useId } from "react";
import { AgentAvatar, LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../docs/brand/mascot/pocket-rex.lottie.json";
import { agentRoleTags, type Agent } from "../agents/api";
import type { TeamMessage } from "./api";
import "./team-activity.css";

export type CommunicationFlow = {
  from: string;
  to: string;
  count: number;
  working: number;
  processing: number;
  failed: number;
  latest: string;
};

export function TeamNetwork({
  agents,
  messages,
  flows,
  selectedAgent,
  selectAgent,
  selectExchange,
}: {
  agents: Agent[];
  messages: TeamMessage[];
  flows: CommunicationFlow[];
  selectedAgent: string;
  selectAgent: (id: string) => void;
  selectExchange: (id: string) => void;
}) {
  const marker = useId().replaceAll(":", "");
  const participants = [
    { id: "main", name: "Dino", role: "Main" },
    ...agents.map((a) => ({
      id: a.id,
      name: a.name,
      role: agentRoleTags(a).join(" · ") || "Teammate",
    })),
    ...Array.from(new Set(messages.flatMap((m) => [m.from_agent, m.to_agent])))
      .filter((id) => id !== "main" && !agents.some((a) => a.id === id))
      .map((id) => ({
        id,
        name: id === "operator" ? "You" : id,
        role: id === "operator" ? "Operator" : "Historical agent",
      })),
  ];
  const nodes = participants.map((p, i) => {
    const angle =
      -Math.PI / 2 +
      ((i - 1) * Math.PI * 2) / Math.max(participants.length - 1, 1);
    return {
      ...p,
      x: i ? 450 + Math.sin(angle) * 300 : 450,
      y: i ? 230 - Math.cos(angle) * 165 : 230,
    };
  });
  const points = new Map(nodes.map((n) => [n.id, n]));
  const working = messages.filter((m) => m.state === "processing").length;
  const queued = messages.filter((m) => m.state === "pending").length;
  return (
    <section className="team-network" aria-label="Team communication map">
      <div className="team-network-heading">
        <div>
          <h2 className="text-sm font-semibold">The team, connected</h2>
          <p className="mt-1 text-xs text-muted-foreground">
            Select a teammate to follow their exchanges.
          </p>
        </div>
        <div className="flex flex-wrap gap-3 text-xs text-muted-foreground">
          <span>
            <i className="team-dot team-dot-live" />
            {working} processing
          </span>
          <span>
            <i className="team-dot team-dot-queued" />
            {queued} queued
          </span>
        </div>
      </div>
      <div className="team-network-canvas">
        <svg
          className="team-network-lines"
          viewBox="0 0 900 460"
          preserveAspectRatio="none"
          aria-hidden="true"
        >
          <defs>
            <marker
              id={marker}
              markerWidth="8"
              markerHeight="8"
              refX="6"
              refY="4"
              orient="auto"
            >
              <path
                d="M1 1 L6 4 L1 7"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
              />
            </marker>
          </defs>
          {flows.map((flow) => {
            const a = points.get(flow.from),
              b = points.get(flow.to);
            if (!a || !b || a.id === b.id) return null;
            const dx = b.x - a.x,
              dy = b.y - a.y,
              distance = Math.hypot(dx, dy);
            const x1 = a.x + (dx / distance) * 78,
              y1 = a.y + (dy / distance) * 52;
            const x2 = b.x - (dx / distance) * 78,
              y2 = b.y - (dy / distance) * 52;
            const d = `M${x1},${y1} Q${(x1 + x2) / 2 - dy * 0.08},${(y1 + y2) / 2 + dx * 0.08} ${x2},${y2}`;
            return (
              <g
                key={`${flow.from}:${flow.to}`}
                className={`team-network-edge ${flow.processing ? "is-working" : flow.failed ? "is-failed" : ""} ${selectedAgent && flow.from !== selectedAgent && flow.to !== selectedAgent ? "is-dimmed" : ""}`}
              >
                <path d={d} markerEnd={`url(#${marker})`} />
                {flow.processing > 0 && (
                  <path className="team-network-travel" d={d} />
                )}
              </g>
            );
          })}
        </svg>
        {nodes.map((node) => {
          const relevant = messages.filter(
            (m) => m.from_agent === node.id || m.to_agent === node.id,
          );
          const active = relevant.some((m) => m.state === "processing");
          const pending = relevant.some((m) => m.state === "pending");
          const failed = relevant.some((m) => m.state === "failed");
          return (
            <button
              key={node.id}
              className={`team-network-node ${selectedAgent === node.id ? "is-selected" : ""} ${active ? "is-working" : ""}`}
              style={{ left: `${node.x / 9}%`, top: `${node.y / 4.6}%` }}
              onClick={() =>
                selectAgent(selectedAgent === node.id ? "" : node.id)
              }
              aria-pressed={selectedAgent === node.id}
            >
              <span className="team-network-avatar">
                {node.id === "main" ? (
                  <LottieAvatar data={mascotAnimation} size={40} />
                ) : agents.some((a) => a.id === node.id) ? (
                  <AgentAvatar id={node.id} size={40} />
                ) : (
                  <span className="text-lg">
                    {node.id === "operator" ? "You" : "?"}
                  </span>
                )}
                <i
                  className={`team-node-status ${active ? "is-working" : pending ? "is-queued" : failed ? "is-failed" : ""}`}
                />
              </span>
              <span className="min-w-0 text-left">
                <strong className="block truncate text-sm font-semibold">
                  {node.name}
                </strong>
                <span className="block truncate text-[11px] text-muted-foreground">
                  {node.role}
                </span>
                <span className="mt-1 block text-[10px] text-muted-foreground">
                  {active
                    ? "Processing"
                    : pending
                      ? "Queued"
                      : failed
                        ? "Failed"
                        : relevant.length
                          ? `${relevant.length} ${relevant.length === 1 ? "exchange" : "exchanges"}`
                          : "No exchanges"}
                </span>
              </span>
            </button>
          );
        })}
      </div>
      <div className="team-network-footer">
        <span className="text-xs text-muted-foreground">
          {messages.length
            ? "Connections reflect loaded inbox exchanges. Arrows show who sent the message."
            : "No exchanges yet. The team is ready for its next handoff."}
        </span>
        <span className="text-[11px] text-muted-foreground">
          Inbox activity · live
        </span>
      </div>
      {flows.length > 0 && (
        <div className="team-flow-strip" aria-label="Directed exchanges">
          {flows.map((flow) => (
            <button
              key={`${flow.from}:${flow.to}`}
              onClick={() => selectExchange(flow.latest)}
              className="team-flow-link"
            >
              <span
                className={`team-dot ${flow.processing ? "team-dot-live" : flow.working ? "team-dot-queued" : flow.failed ? "team-dot-failed" : ""}`}
              />
              {points.get(flow.from)?.name ?? flow.from}
              <span className="text-muted-foreground">→</span>
              {points.get(flow.to)?.name ?? flow.to}
              <span className="text-muted-foreground">{flow.count}</span>
            </button>
          ))}
        </div>
      )}
    </section>
  );
}
