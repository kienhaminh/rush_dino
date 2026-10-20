import { useEffect, useState } from "react";
import { AlertCircle } from "lucide-react";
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
  /** Show the detail as code, such as a command or a pattern. */
  code: boolean;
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
  code?: boolean;
};

const plural = (count: number, one: string, many = `${one}s`) =>
  `${count} ${count === 1 ? one : many}`;

const fileName = (span: Span) =>
  inputField(span, "path")?.split("/").at(-1) ?? null;

const lineCount = (text: string | null) => (text ? text.split("\n").length : 0);

/** "guide.md +3 −1": the file an edit touched and the lines it changed. */
const editChip = (span: Span) => {
  const file = fileName(span);
  if (!file) return null;
  const added = lineCount(inputField(span, "newText"));
  const removed = lineCount(inputField(span, "oldText"));
  return added || removed ? `${file} +${added} −${removed}` : file;
};

const hostOf = (url: string | null) => {
  try {
    return url ? new URL(url).hostname.replace(/^www\./, "") : null;
  } catch {
    return url;
  }
};

// Connector names as people write them; others are capitalized.
const serviceNames: Record<string, string> = {
  github: "GitHub",
  gitlab: "GitLab",
  google_drive: "Google Drive",
  notion: "Notion",
  linear: "Linear",
  slack: "Slack",
};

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
    chip: (span) => hostOf(inputField(span, "url")),
    live: () => "Fetching",
    done: (count) => `Fetched ${plural(count, "page")}`,
  },
  grep: {
    icon: "search",
    detail: (span) => inputField(span, "pattern"),
    code: true,
    live: () => "Searching the code",
    done: () => "Searched the code",
  },
  glob: {
    icon: "search",
    detail: (span) => inputField(span, "pattern"),
    code: true,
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
    chip: editChip,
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
    code: true,
    live: () => "Running",
    done: (_, span) => (span.status === "error" ? "Command failed" : "Ran"),
  },
  bash: {
    icon: "term",
    detail: (span) => inputField(span, "command"),
    code: true,
    live: () => "Running",
    done: (_, span) => (span.status === "error" ? "Command failed" : "Ran"),
  },
  studio: {
    icon: "studio",
    detail: (span) => inputField(span, "path"),
    code: true,
    live: () => "Building a Studio",
    done: () => "Built a Studio",
  },
  image: {
    icon: "studio",
    detail: (span) => inputField(span, "prompt"),
    chip: (span) => {
      const name = inputField(span, "filename");
      return name && `${name}.png`;
    },
    live: () => "Creating an image",
    done: (count) =>
      `Created ${count === 1 ? "an image" : plural(count, "image")}`,
  },
  delegate: {
    icon: "agents",
    detail: (span) => inputField(span, "task"),
    live: (_, span) => `Asking ${inputField(span, "agent") ?? "an agent"}`,
    done: (_, span) => `${inputField(span, "agent") ?? "An agent"} helped`,
  },
  session_manage: {
    icon: "agents",
    chip: (span) =>
      inputField(span, "action") === "create"
        ? inputField(span, "title")
        : null,
    live: (_, span) =>
      inputField(span, "action") === "get"
        ? "Checking the sessions"
        : "Starting a session",
    done: (count, span) =>
      inputField(span, "action") === "get"
        ? "Checked the sessions"
        : `Started ${plural(count, "session")}`,
  },
  session_send: {
    icon: "chat",
    chip: (span) => inputField(span, "session"),
    detail: (span) => inputField(span, "message"),
    live: () => "Messaging a session",
    done: () => "Messaged a session",
  },
  agent_inbox: {
    icon: "agents",
    live: () => "Waiting on the sessions",
    done: () => "Heard back from a session",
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
  // A message you sent while Dino worked, read at its next step.
  user_message: {
    icon: "chat",
    detail: (span) => inputField(span, "text"),
    live: () => "Reading your message",
    done: () => "Read your message",
  },
  request_user_input: {
    icon: "chat",
    live: () => "Waiting for your answer",
    done: () => "Got your answer",
  },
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

function stepKind(span: Span): StepKind {
  if (span.kind === "llm_call")
    return {
      icon: "chip",
      live: () => "Thinking",
      done: () => `Thought for ${((span.durationMs ?? 0) / 1000).toFixed(1)}s`,
    };
  const known = stepKinds[span.name];
  if (known) return known;
  // A connector tool is registered as `{server}__{tool}`.
  const [server, tool] = span.name.split("__");
  if (server && tool) {
    const service =
      serviceNames[server] ?? server.charAt(0).toUpperCase() + server.slice(1);
    return {
      icon: "agents",
      detail: () => tool,
      code: true,
      live: () => `Calling ${service}`,
      done: (_, call) =>
        call.status === "error"
          ? `${service} call failed`
          : `Called ${service}`,
    };
  }
  return {
    icon: "settings",
    live: () => `Using ${span.name}`,
    done: () => `Used ${span.name}`,
  };
}

/** One row per model call or tool call, in the order they started. */
function stepsOf(trace: Trace): Step[] {
  const rootId = trace.root?.span.spanId;
  const children = trace.spans
    .filter((span) => span.parentSpanId === rootId)
    .sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  const steps: (Step & { last: Span; kind: StepKind })[] = [];
  for (const span of children) {
    // A reply's panels and formatted blocks show in the answer, not here.
    if (span.name === "message") continue;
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
      code: kind.code ?? false,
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
    ? "Working"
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
                      (step.code ? (
                        <code className="thinking-detail">{step.detail}</code>
                      ) : (
                        <q className="thinking-detail">{step.detail}</q>
                      ))}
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
            {/* Only a failed run ends with a step: the reason it stopped. */}
            {failed && (
              <li className="thinking-step done failed">
                <span className="thinking-node" aria-hidden="true">
                  <AlertCircle size={13} />
                </span>
                <div className="thinking-body">
                  <span className="thinking-label">
                    {`Stopped: ${root.outputExcerpt?.replace(/^Stopped:\s*/, "") ?? "the request failed"}`}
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
