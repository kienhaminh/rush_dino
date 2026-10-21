import {
  useEffect,
  useLayoutEffect,
  useRef,
  type CSSProperties,
  type ReactNode,
} from "react";
import { AgentAvatar, LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../docs/brand/mascot/pocket-rex.lottie.json";
import { Button } from "@/components/ui/button";
import type { SequenceRow } from "./teamActivity";
import { clockTime, fullTime, messageStatus } from "./teamActivity";
import "./team-activity.css";

/**
 * Team Activity as a sequence diagram: one lane per agent, one arrow per
 * message from the sender's lane to the receiver's, oldest at the top.
 */
export function TeamSequence({
  lanes,
  rows,
  name,
  known,
  selectedAgent,
  selectAgent,
  selected,
  select,
  detail,
  older,
}: {
  lanes: string[];
  rows: SequenceRow[];
  name: (id: string) => string;
  /** Agents with a roster entry, so they have an avatar. */
  known: Set<string>;
  selectedAgent: string;
  selectAgent: (id: string) => void;
  selected: string | null;
  select: (id: string) => void;
  /** The selected message, opened under its arrow. */
  detail?: ReactNode;
  older?: { loading: boolean; load: () => void };
}) {
  const body = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const last = rows[rows.length - 1]?.message.id;
  // Open on the newest exchange, and follow new ones while the reader is there.
  useLayoutEffect(() => {
    const node = body.current;
    if (node && pinned.current) node.scrollTop = node.scrollHeight;
  }, [last]);
  // Bring an opened message into view, e.g. after following a reply.
  useEffect(() => {
    if (!selected) return;
    const node = body.current?.querySelector<HTMLElement>(
      `[data-message="${CSS.escape(selected)}"]`,
    );
    node?.scrollIntoView({
      block: "nearest",
      behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches
        ? "auto"
        : "smooth",
    });
  }, [selected]);
  const listed = rows.some((row) => row.message.id === selected);
  const opened = detail && (
    <div
      className="team-seq-detail"
      role="region"
      aria-label="Exchange details"
    >
      {detail}
    </div>
  );
  const columns = {
    "--lanes": lanes.length,
  } as CSSProperties;
  const center = (lane: number) => ((lane + 0.5) / lanes.length) * 100;
  const sent = (id: string) =>
    rows.filter((r) => r.message.from_agent === id).length;
  const received = (id: string) =>
    rows.filter((r) => r.message.to_agent === id).length;
  return (
    <section
      className="team-seq"
      style={columns}
      aria-label="Exchanges between agents"
    >
      <div className="team-seq-scroll">
        <div className="team-seq-head">
          <span />
          {lanes.map((id) => (
            <button
              key={id}
              className="team-seq-lane"
              aria-pressed={selectedAgent === id}
              title={`${name(id)} · ${sent(id)} sent · ${received(id)} received`}
              onClick={() => selectAgent(selectedAgent === id ? "" : id)}
            >
              <span className="team-seq-avatar">
                {id === "main" ? (
                  <LottieAvatar data={mascotAnimation} size={26} />
                ) : known.has(id) ? (
                  <AgentAvatar id={id} size={26} />
                ) : (
                  <span>{id === "operator" ? "You" : "?"}</span>
                )}
              </span>
              <span className="team-seq-lane-name">{name(id)}</span>
            </button>
          ))}
        </div>
        <div
          ref={body}
          className="team-seq-body"
          onScroll={(event) => {
            const node = event.currentTarget;
            pinned.current =
              node.scrollHeight - node.scrollTop - node.clientHeight < 24;
          }}
        >
          {older && (
            <div className="team-seq-older">
              <Button
                variant="ghost"
                size="xs"
                disabled={older.loading}
                onClick={older.load}
              >
                {older.loading ? "Loading…" : "Load older messages"}
              </Button>
            </div>
          )}
          {!listed && opened}
          {rows.map((row, index) => {
            const m = row.message;
            const time = clockTime(m.created_at);
            const previous = rows[index - 1];
            // Repeat the clock only when it moves, so bursts read as one.
            const showTime =
              !!row.day ||
              !previous ||
              clockTime(previous.message.created_at) !== time;
            const self = row.from === row.to;
            const left = Math.min(center(row.from), center(row.to));
            const width = self
              ? 50 / lanes.length
              : Math.abs(center(row.to) - center(row.from));
            return (
              <div key={m.id} className="team-seq-group" data-message={m.id}>
                {row.day && (
                  <div className="team-seq-day">
                    <span>{row.day}</span>
                  </div>
                )}
                <button
                  className="team-seq-row"
                  aria-pressed={selected === m.id}
                  aria-expanded={selected === m.id}
                  aria-label={`${name(m.from_agent)} to ${name(m.to_agent)}: ${m.content}`}
                  onClick={() => select(m.id)}
                >
                  <time dateTime={m.created_at} title={fullTime(m.created_at)}>
                    {showTime ? time : ""}
                  </time>
                  <span className="team-seq-track">
                    {lanes.map((id, lane) => (
                      <i
                        key={id}
                        className="team-seq-line"
                        style={{ left: `${center(lane)}%` }}
                      />
                    ))}
                    <span
                      className="team-seq-arrow"
                      data-state={m.state}
                      data-reply={row.reply || undefined}
                      data-dir={
                        self ? "self" : row.to > row.from ? "right" : "left"
                      }
                      style={{
                        left: `${self ? center(row.from) : left}%`,
                        width: `${width}%`,
                      }}
                    >
                      <span className="team-seq-label">
                        {m.state !== "processed" && (
                          <b>{messageStatus[m.state].label}</b>
                        )}
                        {m.content}
                      </span>
                    </span>
                  </span>
                </button>
                {selected === m.id && opened}
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}
