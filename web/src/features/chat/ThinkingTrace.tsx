import { useEffect, useState } from "react";
import { AlertCircle } from "lucide-react";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { cn } from "@/lib/utils";
import type { Span, Trace } from "./MessageTrace";
import type { TurnNote } from "./turnLayout";
import { traceAction } from "./traceAction";
import "./ThinkingTrace.css";

type Icon = QuietIconName;

type Step = {
  id: string;
  tool: string;
  /** When the step began; notes slot in by it. */
  startedAt: string;
  icon: Icon;
  chipIcon: Icon;
  label: string;
  detail: string | null;
  sources: string[];
  status: string;
  /** Show the detail as code, such as a command or a pattern. */
  code: boolean;
  /** A teammate Dino handed work to, and how far it has got. */
  team: Teammate | null;
};

type TeammateState =
  | "starting"
  | "working"
  | "continuing"
  | "waiting"
  | "approval"
  | "done"
  | "failed"
  | "unknown"
  | "stopped";

type Teammate = {
  agent: string;
  state: TeammateState;
  /** "Working · Calling GitHub", "Waiting for your answer", "Done · 3 steps". */
  status: string;
  steps: Step[];
  durationMs: number | null;
  startedAt: string;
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

/** The replacements of an edit call: its `edits` list, or its single oldText/newText. */
function editPairs(span: Span): { oldText?: unknown; newText?: unknown }[] {
  try {
    const input: unknown = JSON.parse(span.inputExcerpt ?? "");
    if (!input || typeof input !== "object") return [];
    const edits = (input as { edits?: unknown }).edits;
    return Array.isArray(edits) ? edits : [input];
  } catch {
    return [];
  }
}

const textLines = (value: unknown) =>
  lineCount(typeof value === "string" ? value : null);

/** "guide.md +3 −1": the file an edit touched and the lines it changed. */
const editChip = (span: Span) => {
  const file = fileName(span);
  if (!file) return null;
  const pairs = editPairs(span);
  const added = pairs.reduce((sum, pair) => sum + textLines(pair.newText), 0);
  const removed = pairs.reduce((sum, pair) => sum + textLines(pair.oldText), 0);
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
  tool_search: {
    icon: "search",
    live: () => "Finding tools",
    done: () => "Searched available tools",
  },
  cron_list: {
    icon: "schedule",
    live: () => "Checking schedules",
    done: () => "Checked schedules",
  },
  read: {
    icon: "file",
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
    icon: "web",
    chipIcon: "web",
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
    icon: "memory",
    detail: (span) => inputField(span, "query"),
    live: () => "Recalling",
    done: () => "Checked memory",
  },
  library_search: {
    icon: "book",
    detail: (span) => inputField(span, "query"),
    live: () => "Searching the Library",
    done: () => "Searched the Library",
  },
  knowledge_graph: {
    icon: "graph",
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
    icon: "fileAdd",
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
    icon: "image",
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
    live: (_, span) => `Asking ${agentOf(span)}`,
    done: (_, span) =>
      span.status === "error"
        ? `${agentOf(span)} couldn't finish`
        : `${agentOf(span)} finished`,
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
    chip: (span) =>
      inputField(span, "action") === "send" ? inputField(span, "to") : null,
    detail: (span) =>
      inputField(span, "action") === "send"
        ? inputField(span, "content")
        : null,
    live: (_, span) =>
      ({ send: "Messaging a teammate", check: "Checking the inbox" })[
        inputField(span, "action") ?? ""
      ] ?? (inputField(span, "action") === "wait" ? "Waiting on the sessions" : "Using the inbox"),
    done: (count, span) =>
      ({
        send: `Messaged ${plural(count, "teammate")}`,
        check: "Checked the inbox",
      })[inputField(span, "action") ?? ""] ?? (inputField(span, "action") === "wait" ? "Finished waiting on sessions" : "Used the inbox"),
  },
  spawn_agents: {
    icon: "agents",
    chip: (span) => inputField(span, "name"),
    detail: (span) => inputField(span, "description"),
    live: () => "Adding a teammate",
    done: (count) => `Added ${plural(count, "teammate")}`,
  },
  skill_search: {
    icon: "book",
    detail: (span) => inputField(span, "query"),
    live: () => "Searching skills",
    done: () => "Searched skills",
  },
  memory_write: {
    icon: "memory",
    live: () => "Saving memory",
    done: () => "Saved memory",
  },
  coding_agent: {
    icon: "term",
    live: () => "Running a coding agent",
    done: () => "Coding agent finished",
  },
  skill_load: {
    icon: "book",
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
    icon: "question",
    live: () => "Waiting for your answer",
    done: () => "Got your answer",
  },
};

const visibleSources = 4;

/** The teammate a `delegate` call hands work to. */
const agentOf = (span: Span) =>
  inputField(span, "agent_name") ?? inputField(span, "agent") ?? "a teammate";

function inputField(span: Span, field: string): string | null {
  try {
    const value: unknown = JSON.parse(span.inputExcerpt ?? "")?.[field];
    return typeof value === "string" ? value : null;
  } catch {
    return null;
  }
}

function elapsedTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const seconds = total % 60;
  const minutes = Math.floor(total / 60) % 60;
  const hours = Math.floor(total / 3600);
  if (hours > 0) return `${hours}h ${minutes}m ${seconds}s`;
  if (total >= 60) return `${minutes}m ${seconds}s`;
  return `${seconds}s`;
}

function stepKind(span: Span): StepKind {
  if (span.kind === "llm_call")
    return {
      icon: "chip",
      live: () => "Thinking",
      done: () => `Thought for ${((span.durationMs ?? 0) / 1000).toFixed(1)}s`,
    };
  if (span.kind === "delegation")
    return {
      icon: "agents",
      detail: (run) => run.inputExcerpt,
      live: () => `Asking ${span.name}`,
      done: (_, run) =>
        run.status === "error"
          ? `${span.name} couldn't finish`
          : `${span.name} finished`,
    };
  const action = traceAction(span.name, inputField(span, "action"));
  if (action) return action;
  const toolName = span.name === "shell" ? "bash" : span.name;
  const known = Object.hasOwn(stepKinds, toolName) ? stepKinds[toolName] : undefined;
  if (known) return known;
  // A connector tool is registered as `{server}__{tool}`.
  const [server, tool] = span.name.split("__");
  if (server && tool) {
    const service =
      serviceNames[server] ?? server.charAt(0).toUpperCase() + server.slice(1);
    return {
      icon: "connector",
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
    icon: "tool",
    live: () => `Using ${span.name}`,
    done: () => `Used ${span.name}`,
  };
}

/**
 * What a teammate is doing, from its delegation span: the teammate's own model
 * and tool calls hang under it. `call` is that span or the `delegate` call it
 * runs under.
 */
function teammateOf(trace: Trace, call: Span): Teammate | null {
  const run =
    call.kind === "delegation"
      ? call
      : trace.spans.find(
          (span) =>
            span.parentSpanId === call.spanId && span.kind === "delegation",
        );
  const agent =
    call.kind === "delegation"
      ? call.name
      : (inputField(call, "agent_name") ?? run?.name ?? null);
  if (!agent) return null;
  const live = call.status === "running";
  const steps = run
    ? stepsOf(trace, run.spanId, live).filter(
        (step) => step.tool !== "llm_call" || step.status === "running",
      )
    : [];
  const current = steps.filter((step) => step.status === "running").at(-1);
  const excerpt = run?.outputExcerpt ?? call.outputExcerpt ?? "";
  const unknown =
    excerpt.includes("Outcome unknown") ||
    excerpt.includes("Couldn't confirm whether this finished") ||
    excerpt.includes("This shell was in flight when RushDino stopped");
  const resumed = call.attributes?.resumed === true || run?.attributes?.resumed === true;
  const state: TeammateState =
    call.status === "cancelled"
      ? "stopped"
      : unknown
        ? "unknown"
        : excerpt.includes("max delegation depth")
          ? "failed"
          : call.status === "error"
            ? "failed"
            : !live
              ? "done"
              : current?.tool === "request_user_input"
                ? "waiting"
                : current?.tool === "bash" && excerpt.includes("Needs your OK")
                  ? "approval"
                  : current || steps.length > 0
                    ? "working"
                    : resumed
                      ? "continuing"
                      : "starting";
  const reason = excerpt.split("\n")[0];
  const status = {
    starting: "Starting",
    continuing: "Continuing",
    working: `Working · ${current?.label ?? "Thinking"}`,
    waiting: "Waiting for your answer",
    approval: "Waiting for your approval",
    done: `Done · ${plural(steps.length, "step")}`,
    failed: excerpt.includes("max delegation depth")
      ? "Not started · nested too deep"
      : `Failed${reason ? ` · ${reason}` : ""}`,
    unknown: excerpt.includes("This shell was in flight")
      ? "Interrupted · Outcome unknown"
      : "Outcome unknown",
    stopped: "Stopped",
  }[state];
  return {
    agent,
    state,
    status,
    steps,
    durationMs: run?.durationMs ?? call.durationMs,
    startedAt: (run ?? call).startedAt,
  };
}

/** One row per model call or tool call under `parentId`, in start order. */
function stepsOf(
  trace: Trace,
  parentId = trace.root?.span.spanId,
  live = trace.root?.span.status === "running",
): Step[] {
  const children = trace.spans
    .filter((span) => span.parentSpanId === parentId)
    .sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  // The server records a finished `delegate` call beside its delegation span,
  // which is already the teammate's step.
  const delegated = children
    .filter((span) => span.kind === "delegation")
    .map((span) => span.name);
  const steps: (Step & { last: Span; kind: StepKind })[] = [];
  for (const span of children) {
    // A reply's panels and formatted blocks show in the answer, not here.
    if (span.name === "message") continue;
    if (span.name === "delegate") {
      const sibling = delegated.indexOf(agentOf(span));
      if (sibling >= 0) {
        delegated.splice(sibling, 1);
        continue;
      }
    }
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
      startedAt: span.startedAt,
      icon: kind.icon,
      chipIcon: kind.chipIcon ?? kind.icon,
      label: "",
      detail: kind.detail?.(span) ?? null,
      sources: chip ? [chip] : [],
      status: span.status,
      code: kind.code ?? false,
      team:
        span.name === "delegate" || span.kind === "delegation"
          ? teammateOf(trace, span)
          : null,
      last: span,
      kind,
    });
  }
  // A run of grouped calls is one step: keep it live in the gap between two
  // calls so the label and shimmer don't flicker.
  const last = steps.at(-1);
  if (last?.kind.chip && last.status === "ok" && live) last.status = "running";
  return steps.map(({ last: span, kind, ...step }) => {
    const count = Math.max(1, step.sources.length);
    return {
      ...step,
      label:
        step.status === "running"
          ? kind.live(count, span)
          : step.status === "error" && !step.team
            ? `Failed: ${kind.live(count, span)}`
            : step.status === "cancelled"
              ? `Cancelled: ${kind.live(count, span)}`
              : kind.done(count, span),
    };
  });
}

/** Steps in order, each note just before the first step that began after it. */
function interleave(
  steps: Step[],
  notes: TurnNote[],
): ({ step: Step } | { note: TurnNote })[] {
  const pending = [...notes].sort(
    (a, b) => Date.parse(a.at) - Date.parse(b.at),
  );
  const timeline: ({ step: Step } | { note: TurnNote })[] = [];
  for (const step of steps) {
    let next = pending[0];
    while (next && Date.parse(next.at) <= Date.parse(step.startedAt)) {
      timeline.push({ note: next });
      pending.shift();
      next = pending[0];
    }
    timeline.push({ step });
  }
  return timeline.concat(pending.map((note) => ({ note })));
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

/**
 * The teammate a step hands work to: its name, what it is doing now, and
 * its own steps while it works. Once it is done the steps fold into a count.
 */
function TeammateCard({ team, now }: { team: Teammate; now: number }) {
  const [toggled, setToggled] = useState<boolean | null>(null);
  const settled =
    team.state === "done" ||
    team.state === "failed" ||
    team.state === "unknown" ||
    team.state === "stopped";
  const open = toggled ?? !settled;
  const elapsed = settled
    ? (team.durationMs ?? 0)
    : now - Date.parse(team.startedAt);
  return (
    <div
      className={cn("thinking-team", team.state)}
      aria-label={`${team.agent}'s steps`}
    >
      <button
        type="button"
        className="thinking-team-head"
        aria-expanded={open}
        disabled={team.steps.length === 0}
        onClick={() => setToggled(!open)}
      >
        <span className="thinking-team-avatar" aria-hidden="true">
          {team.agent.charAt(0).toUpperCase()}
        </span>
        <b>{team.agent}</b>
        <span
          className={cn(
            "thinking-team-status",
            team.state === "working" && "thinking-shimmer",
          )}
        >
          {team.status}
        </span>
        <span className="thinking-timer">{elapsedTime(elapsed)}</span>
        {team.steps.length > 0 && (
          <QuietIcon
            name="chevD"
            size={12}
            className={cn("thinking-chevron", !open && "closed")}
          />
        )}
      </button>
      {open && team.steps.length > 0 && (
        <ol className="thinking-team-steps">
          {team.steps.map((step) => (
            <li
              key={step.id}
              className={cn(
                step.status === "running" && "running",
                step.status === "error" && "failed",
              )}
            >
              <QuietIcon name={step.icon} size={12} aria-hidden="true" />
              <span>{step.label}</span>
              {(step.detail ?? step.sources[0]) && (
                <code>{step.detail ?? step.sources.join(", ")}</code>
              )}
            </li>
          ))}
        </ol>
      )}
    </div>
  );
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
  notes = [],
}: {
  trace: Trace;
  now?: number;
  className?: string;
  /** false drops finished "Thought for …" steps and keeps the actions. */
  thoughts?: boolean;
  /** What Dino said before its tool calls, placed among the steps by time. */
  notes?: TurnNote[];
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
  const cancelled = root.status === "cancelled";
  const hasActions = trace.spans.some(
    (span) => span.kind === "delegation" ||
      (span.kind === "tool_call" && span.name !== "message" && span.name !== "user_message"),
  );
  // Inline chat hides successful answer-only runs; the diagnostic view keeps model calls.
  if (!thoughts && root.status === "ok" && !hasActions) return null;
  const elapsed = live
    ? clock - Date.parse(root.startedAt)
    : (root.durationMs ?? 0);
  const steps = stepsOf(trace).filter(
    (step) => thoughts || step.tool !== "llm_call" || step.status === "running",
  );
  const timeline = interleave(steps, notes);
  const title = live
    ? "Working"
    : failed || cancelled
      ? `Stopped after ${elapsedTime(elapsed)}`
      : `Worked for ${elapsedTime(elapsed)}`;

  return (
    <section
      className={cn("thinking-trace", className)}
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
            size={16}
            aria-hidden="true"
          />
        ) : (
          <QuietIcon name="history" size={16} className="thinking-end-icon" />
        )}
        <span className={cn(live && "thinking-shimmer")}>{title}</span>
        {live && <span className="thinking-timer">{elapsedTime(elapsed)}</span>}
        <QuietIcon
          name="chevD"
          size={16}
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
            {timeline.map((item) => {
              if ("note" in item)
                return (
                  <li key={item.note.id} className="thinking-step note">
                    <p className="thinking-note">{item.note.text}</p>
                  </li>
                );
              const { step } = item;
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
                    <QuietIcon name={step.icon} size={12} />
                  </span>
                  <div className="thinking-body">
                    <span
                      className={cn(
                        "thinking-label",
                        running && "thinking-shimmer",
                      )}
                    >
                      <span key={step.label} className="chat-state-label">
                        {step.label}
                      </span>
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
                            <QuietIcon name={step.chipIcon} size={12} />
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
                    {step.team && <TeammateCard team={step.team} now={clock} />}
                  </div>
                </li>
              );
            })}
            {/* Only a failed run ends with a step: the reason it stopped. */}
            {failed && (
              <li className="thinking-step done failed">
                <span className="thinking-node" aria-hidden="true">
                  <AlertCircle size={12} />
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
