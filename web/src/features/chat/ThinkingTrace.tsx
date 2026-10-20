import { useEffect, useState } from "react";
import { AlertCircle, Check } from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { cn } from "@/lib/utils";
import type { Span, Trace } from "./MessageTrace";
import "./ThinkingTrace.css";

type Step = {
  id: string;
  icon: "chip" | "folder" | "term" | "settings";
  label: string;
  detail: string | null;
  sources: string[];
  status: string;
};

const visibleSources = 4;

function inputField(span: Span, field: string): string | null {
  try {
    const value: unknown = JSON.parse(span.inputExcerpt ?? "")?.[field];
    return typeof value === "string" ? value : null;
  } catch {
    return null;
  }
}

function seconds(ms: number): string {
  return `${Math.max(0, Math.floor(ms / 1000))}s`;
}

/** One row per model call, command or other tool; consecutive file reads
 *  share a row so their files show up as source chips. */
function stepsOf(trace: Trace): Step[] {
  const rootId = trace.root?.span.spanId;
  const children = trace.spans
    .filter((span) => span.parentSpanId === rootId)
    .sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  const steps: Step[] = [];
  for (const span of children) {
    const running = span.status === "running";
    const failed = span.status === "error";
    if (span.kind === "tool_call" && span.name === "file_read") {
      const path = inputField(span, "path") ?? span.name;
      const last = steps.at(-1);
      if (last?.icon === "folder") {
        last.sources.push(path);
        if (last.status !== "error") last.status = span.status;
      } else {
        steps.push({
          id: span.spanId,
          icon: "folder",
          label: "",
          detail: null,
          sources: [path],
          status: span.status,
        });
      }
      continue;
    }
    if (span.kind === "llm_call") {
      steps.push({
        id: span.spanId,
        icon: "chip",
        label: running
          ? "Thinking"
          : `Thought for ${((span.durationMs ?? 0) / 1000).toFixed(1)}s`,
        detail: null,
        sources: [],
        status: span.status,
      });
      continue;
    }
    if (span.kind === "tool_call" && span.name === "command") {
      steps.push({
        id: span.spanId,
        icon: "term",
        label: running ? "Running" : failed ? "Command failed" : "Ran",
        detail: inputField(span, "command"),
        sources: [],
        status: span.status,
      });
      continue;
    }
    steps.push({
      id: span.spanId,
      icon: "settings",
      label: running ? `Using ${span.name}` : `Used ${span.name}`,
      detail: null,
      sources: [],
      status: span.status,
    });
  }
  // A run of reads is one step: keep it live in the gap between two reads
  // so the label and shimmer don't flicker.
  const last = steps.at(-1);
  if (
    last?.icon === "folder" &&
    last.status === "ok" &&
    trace.root?.span.status === "running"
  )
    last.status = "running";
  for (const step of steps)
    if (step.icon === "folder") {
      const count = step.sources.length;
      step.label =
        step.status === "running"
          ? "Reading"
          : `Read ${count} ${count === 1 ? "file" : "files"}`;
    }
  return steps;
}

function useNow(live: boolean, now: number | undefined): number {
  const [clock, setClock] = useState(() => Date.now());
  useEffect(() => {
    if (!live || now != null) return;
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [live, now]);
  return now ?? clock;
}

function PixelMark() {
  return (
    <span className="thinking-pixels" aria-hidden="true">
      {Array.from({ length: 9 }, (_, index) => (
        <i key={index} />
      ))}
    </span>
  );
}

/**
 * What the agent is doing while it answers, built from its trace: a live
 * timer, then each model call, file read and command as it starts.
 * `now` drives the timer in replays; live use ticks on its own.
 */
export function ThinkingTrace({
  trace,
  now,
  className,
}: {
  trace: Trace;
  now?: number;
  className?: string;
}) {
  const [open, setOpen] = useState(true);
  const [allSources, setAllSources] = useState<Set<string>>(new Set());
  const root = trace.root?.span;
  const live = !root || root.status === "running";
  const clock = useNow(live, now);
  if (!root) return null;
  const failed = root.status === "error";
  const elapsed = live
    ? clock - Date.parse(root.startedAt)
    : (root.durationMs ?? 0);
  const steps = stepsOf(trace);
  const title = live
    ? "Thinking"
    : failed
      ? `Stopped after ${seconds(elapsed)}`
      : `Worked for ${seconds(elapsed)}`;

  return (
    <section
      className={cn("thinking-trace", live && "live", className)}
      aria-label="RushDino's steps"
    >
      <button
        type="button"
        className="thinking-header"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {live ? (
          <PixelMark />
        ) : failed ? (
          <AlertCircle
            className="thinking-end-icon failed"
            size={14}
            aria-hidden="true"
          />
        ) : (
          <QuietIcon name="trace" size={14} className="thinking-end-icon" />
        )}
        <span className={cn("thinking-title", live && "thinking-shimmer")}>
          {title}
        </span>
        {live && <span className="thinking-timer">{seconds(elapsed)}</span>}
        <QuietIcon
          name="chevD"
          size={14}
          className={cn("thinking-chevron", !open && "closed")}
        />
      </button>
      {open && (
        <ol className="thinking-steps" aria-live="polite">
          {steps.map((step) => {
            const running = step.status === "running";
            const expanded = allSources.has(step.id);
            const shown = expanded
              ? step.sources
              : step.sources.slice(0, visibleSources);
            const hidden = step.sources.length - shown.length;
            return (
              <li
                key={step.id}
                className={cn(
                  "thinking-step",
                  running && "running",
                  step.status === "error" && "failed",
                )}
              >
                <span className="thinking-node" aria-hidden="true">
                  <QuietIcon name={step.icon} size={13} />
                </span>
                <div className="thinking-body">
                  <span
                    className={cn(
                      "thinking-label",
                      running && "thinking-shimmer",
                    )}
                  >
                    {step.label}
                    {step.detail && <code>{step.detail}</code>}
                  </span>
                  {step.sources.length > 0 && (
                    <span className="thinking-sources">
                      {shown.map((source, index) => (
                        <span
                          key={`${source}-${index}`}
                          className="thinking-source"
                          title={source}
                        >
                          <QuietIcon name="folder" size={11} />
                          {source.split("/").at(-1)}
                        </span>
                      ))}
                      {hidden > 0 && (
                        <button
                          type="button"
                          className="thinking-source more"
                          onClick={() =>
                            setAllSources(new Set(allSources).add(step.id))
                          }
                        >
                          +{hidden} more
                        </button>
                      )}
                    </span>
                  )}
                </div>
              </li>
            );
          })}
          {!live && (
            <li className={cn("thinking-step done", failed && "failed")}>
              <span className="thinking-node" aria-hidden="true">
                {failed ? (
                  <AlertCircle size={13} />
                ) : (
                  <Check size={13} className="thinking-tick" />
                )}
              </span>
              <div className="thinking-body">
                <span className="thinking-label">
                  {failed
                    ? `Stopped: ${root.outputExcerpt?.replace(/^Stopped:\s*/, "") ?? "the request failed"}`
                    : "Finished thinking"}
                </span>
              </div>
            </li>
          )}
        </ol>
      )}
    </section>
  );
}
