import { useEffect, useState } from "react";
import { AlertCircle, Check } from "lucide-react";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { cn } from "@/lib/utils";
import type { Span, Trace } from "./MessageTrace";
import "./ThinkingTrace.css";

type Icon = QuietIconName;

type Step = {
  id: string;
  tool: string;
  icon: Icon;
  chipIcon: Icon;
  label: string;
  detail: string | null;
  sources: string[];
  status: string;
  /** A small chart that draws itself while the step runs. */
  chart: boolean;
};

/**
 * How each tool reads as a step. Tools with `chip` group when they run back
 * to back: each call adds a chip, and the labels count them.
 */
type StepKind = {
  icon: Icon;
  chipIcon?: Icon;
  chip?: (span: Span) => string | null;
  detail?: (span: Span) => string | null;
  live: (count: number, span: Span) => string;
  done: (count: number, span: Span) => string;
  chart?: (span: Span) => boolean;
};

const plural = (count: number, one: string, many = `${one}s`) =>
  `${count} ${count === 1 ? one : many}`;

const fileName = (span: Span) =>
  inputField(span, "path")?.split("/").at(-1) ?? null;

const isPanel = (span: Span) => /openui/.test(span.inputExcerpt ?? "");

const stepKinds: Record<string, StepKind> = {
  read: {
    icon: "folder",
    chip: fileName,
    live: () => "Reading",
    done: (count) => `Read ${plural(count, "file")}`,
  },
  web_search: {
    icon: "search",
    chipIcon: "search",
    chip: (span) => inputField(span, "query"),
    live: () => "Searching the web",
    done: (count) =>
      `Searched the web ${count === 1 ? "once" : `${count} times`}`,
  },
  web_fetch: {
    icon: "side",
    chipIcon: "side",
    chip: (span) => {
      const url = inputField(span, "url");
      try {
        return url ? new URL(url).hostname.replace(/^www\./, "") : null;
      } catch {
        return url;
      }
    },
    live: () => "Reading pages",
    done: (count) => `Read ${plural(count, "page")}`,
  },
  grep: {
    icon: "search",
    detail: (span) => inputField(span, "pattern"),
    live: () => "Searching the code",
    done: () => "Searched the code",
  },
  glob: {
    icon: "search",
    detail: (span) => inputField(span, "pattern"),
    live: () => "Finding files",
    done: () => "Found files",
  },
  memory_search: {
    icon: "list",
    detail: (span) => inputField(span, "query"),
    live: () => "Recalling",
    done: () => "Checked memory",
  },
  library_search: {
    icon: "list",
    detail: (span) => inputField(span, "query"),
    live: () => "Searching the Library",
    done: () => "Searched the Library",
  },
  knowledge_graph: {
    icon: "list",
    detail: (span) => inputField(span, "query"),
    live: () => "Looking up facts",
    done: () => "Looked up facts",
  },
  edit: {
    icon: "pen",
    chip: fileName,
    live: () => "Editing",
    done: (count) => `Edited ${plural(count, "file")}`,
  },
  write: {
    icon: "pen",
    chip: fileName,
    live: () => "Writing",
    done: (count) => `Wrote ${plural(count, "file")}`,
  },
  command: {
    icon: "term",
    detail: (span) => inputField(span, "command"),
    live: () => "Running",
    done: (_, span) => (span.status === "error" ? "Command failed" : "Ran"),
  },
  bash: {
    icon: "term",
    detail: (span) => inputField(span, "command"),
    live: () => "Running",
    done: (_, span) => (span.status === "error" ? "Command failed" : "Ran"),
  },
  message: {
    icon: "metrics",
    detail: (span) => inputField(span, "title"),
    live: (_, span) => (isPanel(span) ? "Visualizing" : "Writing the reply"),
    done: (_, span) => (isPanel(span) ? "Built a panel" : "Wrote the reply"),
    chart: isPanel,
  },
  studio: {
    icon: "studio",
    detail: (span) => inputField(span, "path"),
    live: () => "Building a Studio",
    done: () => "Built a Studio",
  },
  image: {
    icon: "studio",
    detail: (span) => inputField(span, "prompt"),
    live: () => "Drawing an image",
    done: () => "Drew an image",
  },
  delegate: {
    icon: "agents",
    detail: (span) => inputField(span, "task"),
    live: (_, span) => `Asking ${inputField(span, "agent") ?? "an agent"}`,
    done: (_, span) => `${inputField(span, "agent") ?? "An agent"} helped`,
  },
  spawn_agents: {
    icon: "agents",
    live: () => "Setting up agents",
    done: () => "Set up agents",
  },
  workflow: {
    icon: "workflows",
    detail: (span) => inputField(span, "name"),
    live: () => "Running a workflow",
    done: () => "Ran a workflow",
  },
  skill_load: {
    icon: "list",
    detail: (span) => inputField(span, "name"),
    live: () => "Loading a skill",
    done: () => "Loaded a skill",
  },
  request_user_input: {
    icon: "chat",
    live: () => "Waiting for your answer",
    done: () => "Got your answer",
  },
};

const visibleSources = 4;
const codeDetails = new Set(["command", "bash", "grep", "glob", "studio"]);
const chartBars = [38, 62, 48, 80, 66, 92];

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

function stepKind(span: Span): StepKind {
  if (span.kind === "llm_call")
    return {
      icon: "chip",
      live: () => "Thinking",
      done: () => `Thought for ${((span.durationMs ?? 0) / 1000).toFixed(1)}s`,
    };
  return (
    stepKinds[span.name] ?? {
      icon: "settings",
      live: () => `Using ${span.name}`,
      done: () => `Used ${span.name}`,
    }
  );
}

/** One row per model call or tool call, in the order they started. */
function stepsOf(trace: Trace): Step[] {
  const rootId = trace.root?.span.spanId;
  const children = trace.spans
    .filter((span) => span.parentSpanId === rootId)
    .sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  const steps: (Step & { last: Span; kind: StepKind })[] = [];
  for (const span of children) {
    const kind = stepKind(span);
    const chip = kind.chip?.(span) ?? null;
    const previous = steps.at(-1);
    if (kind.chip && previous?.tool === span.name) {
      if (chip) previous.sources.push(chip);
      if (previous.status !== "error") previous.status = span.status;
      previous.last = span;
      continue;
    }
    steps.push({
      id: span.spanId,
      tool: span.kind === "llm_call" ? "llm_call" : span.name,
      icon: kind.icon,
      chipIcon: kind.chipIcon ?? kind.icon,
      label: "",
      detail: kind.detail?.(span) ?? null,
      sources: chip ? [chip] : [],
      status: span.status,
      chart: kind.chart?.(span) ?? false,
      last: span,
      kind,
    });
  }
  // A run of grouped calls is one step: keep it live in the gap between two
  // calls so the label and shimmer don't flicker.
  const last = steps.at(-1);
  if (
    last?.kind.chip &&
    last.status === "ok" &&
    trace.root?.span.status === "running"
  )
    last.status = "running";
  return steps.map(({ last: span, kind, ...step }) => {
    const count = Math.max(1, step.sources.length);
    return {
      ...step,
      label:
        step.status === "running"
          ? kind.live(count, span)
          : kind.done(count, span),
    };
  });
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
  thoughts = true,
}: {
  trace: Trace;
  now?: number;
  className?: string;
  /** false drops finished "Thought for …" steps and keeps the actions. */
  thoughts?: boolean;
}) {
  // Open while it works, folded once done, unless you toggled it.
  const [toggled, setToggled] = useState<boolean | null>(null);
  const [allSources, setAllSources] = useState<Set<string>>(new Set());
  const root = trace.root?.span;
  const live = !root || root.status === "running";
  const open = toggled ?? live;
  const clock = useNow(live, now);
  if (!root) return null;
  const failed = root.status === "error";
  const elapsed = live
    ? clock - Date.parse(root.startedAt)
    : (root.durationMs ?? 0);
  const steps = stepsOf(trace).filter(
    (step) => thoughts || step.tool !== "llm_call" || step.status === "running",
  );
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
        onClick={() => setToggled(!open)}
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
      <div
        className={cn("thinking-fold", open && "open")}
        inert={!open}
        aria-hidden={!open}
      >
        <div className="thinking-fold-inner">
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
                    </span>
                    {step.detail &&
                      (codeDetails.has(step.tool) ? (
                        <code className="thinking-detail">{step.detail}</code>
                      ) : (
                        <q className="thinking-detail">{step.detail}</q>
                      ))}
                    {step.chart && (
                      <span className="thinking-chart" aria-hidden="true">
                        {chartBars.map((height, index) => (
                          <i
                            key={index}
                            style={{
                              height: `${height}%`,
                              animationDelay: `${index * 90}ms`,
                            }}
                          />
                        ))}
                      </span>
                    )}
                    {step.sources.length > 0 && (
                      <span className="thinking-sources">
                        {shown.map((source, index) => (
                          <span
                            key={`${source}-${index}`}
                            className="thinking-source"
                            title={source}
                          >
                            <QuietIcon name={step.chipIcon} size={11} />
                            <span>{source}</span>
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
        </div>
      </div>
    </section>
  );
}
