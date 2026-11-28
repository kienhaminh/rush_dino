import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { AgentAvatar, LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../assets/mascot/head.lottie.json";
import { Button } from "@/components/ui/button";
import { QuietIcon } from "@/components/QuietIcon";
import type { SequenceRow } from "./teamActivity";
import { bursts, clockTime, fullTime, messageStatus } from "./teamActivity";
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
  const wide = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const toggle = (id: string) =>
    setExpanded((now) => {
      const next = new Set(now);
      if (!next.delete(id)) next.add(id);
      return next;
    });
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
    const scroller = body.current;
    if (!node || !scroller) return;
    const behavior = window.matchMedia("(prefers-reduced-motion: reduce)")
      .matches
      ? "auto"
      : "smooth";
    // A reader who slid the diagram sideways would find the panel cut off;
    // bring its left edge back into view.
    const panel = scroller.querySelector(".team-seq-detail");
    const across = wide.current;
    if (
      panel &&
      across &&
      panel.getBoundingClientRect().left < across.getBoundingClientRect().left
    ) {
      across.scrollTo({ left: 0, behavior });
    }
    // Scroll the list only vertically: scrollIntoView would also slide the
    // wide diagram sideways on a phone and push the panel off-screen.
    const box = scroller.getBoundingClientRect();
    const row = node.getBoundingClientRect();
    const delta =
      row.top < box.top
        ? row.top - box.top
        : row.bottom > box.bottom
          ? Math.min(row.bottom - box.bottom, row.top - box.top)
          : 0;
    if (delta) scroller.scrollBy({ top: delta, behavior });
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
  const lines = lanes.map((id, lane) => (
    <i
      key={id}
      className="team-seq-line"
      style={{ left: `${center(lane)}%` }}
    />
  ));
  // Repeat the clock only when it moves, so a run of rows reads as one.
  const stamp = (row: SequenceRow, previous?: SequenceRow) => {
    const time = clockTime(row.message.created_at);
    return row.day ||
      !previous ||
      clockTime(previous.message.created_at) !== time
      ? time
      : "";
  };
  const message = (row: SequenceRow, previous?: SequenceRow) => {
    const m = row.message;
    const self = row.from === row.to;
    const left = Math.min(center(row.from), center(row.to));
    const width = self
      ? 50 / lanes.length
      : Math.abs(center(row.to) - center(row.from));
    return (
      <div key={m.id} data-message={m.id}>
        {row.day && <Day day={row.day} />}
        <button
          className="team-seq-row"
          aria-pressed={selected === m.id}
          aria-expanded={selected === m.id}
          aria-label={`${name(m.from_agent)} to ${name(m.to_agent)}: ${m.content}`}
          onClick={() => select(m.id)}
        >
          <time dateTime={m.created_at} title={fullTime(m.created_at)}>
            {stamp(row, previous)}
          </time>
          <span className="team-seq-track">
            {lines}
            <span
              className="team-seq-arrow"
              data-state={m.state}
              data-reply={row.reply || undefined}
              data-dir={self ? "self" : row.to > row.from ? "right" : "left"}
              // A self-message label in the right half reads leftward, so the
              // far-right lane does not clip it.
              data-flip={
                self && lanes.length > 1 && row.from >= lanes.length / 2
                  ? "true"
                  : undefined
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
  };
  return (
    <section
      className="team-seq"
      style={columns}
      aria-label="Exchanges between agents"
    >
      <div ref={wide} className="team-seq-scroll">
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
              <span className="team-seq-avatar grid size-[26px] place-items-center rounded-full text-xs text-muted-foreground">
                {id === "main" ? (
                  <LottieAvatar data={mascotAnimation} size={26} />
                ) : known.has(id) ? (
                  <AgentAvatar id={id} name={name(id)} size={26} />
                ) : (
                  <span>{id === "operator" ? "You" : "?"}</span>
                )}
              </span>
              <span className="max-w-full truncate text-sm font-medium">
                {name(id)}
              </span>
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
            <div className="flex justify-center pb-1">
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
          {bursts(rows).map((item, index, items) => {
            const before = items[index - 1];
            const previous =
              before?.kind === "burst"
                ? before.rows[before.rows.length - 1]
                : before?.row;
            if (item.kind === "row") return message(item.row, previous);
            const first = item.rows[0]!;
            const last = item.rows[item.rows.length - 1]!;
            const open =
              expanded.has(item.id) ||
              item.rows.some((r) => r.message.id === selected);
            const seconds = Math.round(
              (Date.parse(last.message.created_at) -
                Date.parse(first.message.created_at)) /
                1000,
            );
            const between = `${name(lanes[item.from]!)} and ${name(lanes[item.to]!)}`;
            return (
              <div key={`burst:${item.id}`}>
                {first.day && <Day day={first.day} />}
                <button
                  className="team-seq-row team-seq-burst"
                  aria-expanded={open}
                  aria-label={`${item.rows.length} messages between ${between} in ${seconds} seconds${item.flagged.map((f) => `, ${f.count} ${messageStatus[f.state].label.toLowerCase()}`).join("")}`}
                  onClick={() => toggle(item.id)}
                >
                  <time
                    dateTime={first.message.created_at}
                    title={fullTime(first.message.created_at)}
                  >
                    {stamp(first, previous)}
                  </time>
                  <span className="team-seq-track">
                    {lines}
                    <span
                      className="team-seq-arrow"
                      data-state={item.state}
                      data-dir="both"
                      style={{
                        left: `${center(item.from)}%`,
                        width: `${center(item.to) - center(item.from)}%`,
                      }}
                    >
                      <span className="team-seq-label">
                        {item.rows.length} messages · {seconds}s
                        {item.flagged.map((f) => (
                          <b
                            key={f.state}
                            className="team-seq-flag"
                            data-state={f.state}
                          >
                            {f.count}{" "}
                            {messageStatus[f.state].label.toLowerCase()}
                          </b>
                        ))}
                        <QuietIcon
                          name="chevD"
                          className="team-seq-burst-chev"
                          aria-hidden="true"
                        />
                      </span>
                    </span>
                  </span>
                </button>
                {open && (
                  <div className="team-seq-burst-rows">
                    {item.rows.map((row, index) =>
                      message({ ...row, day: undefined }, item.rows[index - 1]),
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}

function Day({ day }: { day: string }) {
  return (
    <div className="team-seq-day">
      <span>{day}</span>
    </div>
  );
}
