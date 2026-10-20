import { useEffect, useRef, useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";
import { AlertCircle, MoreHorizontal } from "lucide-react";
import { PageHeading, DetailRow } from "@/components/PageHeading";
import { QuietIcon } from "@/components/QuietIcon";
import type { QuietIconName } from "@/components/QuietIcon";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import {
  Field,
  FieldDescription,
  FieldLabel,
  FieldGroup,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { Marker, MarkerContent } from "@/components/ui/marker";
import { Message, MessageContent } from "@/components/ui/message";
import {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverHeader,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { Progress } from "@/components/ui/progress";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@/components/ui/sheet";
import { Skeleton } from "@/components/ui/skeleton";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { Toggle } from "@/components/ui/toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { ContentLoading } from "@/components/AsyncContent";
import {
  SpanDetails,
  TraceHistoryRow,
  TraceStatus,
  TraceView,
  type Span,
  type SpanFilter,
  type Trace,
  type TraceNode,
} from "../chat/MessageTrace";
import type { InputRequest, Message as ChatMessage } from "../chat/api";
import { dinoStatus, type DinoTone } from "../chat/dinoStatus";
import { QuestionCard } from "../chat/QuestionForm";
import { ThinkingTrace } from "../chat/ThinkingTrace";
import { StreamingAnswer, type AnswerSource } from "../chat/StreamingAnswer";
import { answerLength } from "../chat/answerText";
import {
  AgentTurn,
  FailureBubble,
  UserTurn,
  WorkingBubble,
} from "../chat/TurnView";
import { PanelShell, PanelUnavailable } from "../intelligent-ui/PanelShell";
import {
  initialPanelState,
  isRecord,
  sha256Hex,
  type PanelDocument,
  type PanelMount,
} from "../intelligent-ui/types";
import { MascotAvatar } from "../chat/MascotAvatar";
import { MetricChart, Sparkline } from "../metrics/MetricChart";
import { color } from "../metrics/format";
import "../metrics/metrics.css";
import type { WorkflowGraph as WorkflowGraphData } from "../workflows/api";
import {
  NodeKindMark,
  NodeStatusIcon,
  WorkflowGraph,
  type NodeStatus,
} from "../workflows/WorkflowGraph";
import { nodeKindLabel, statusLabel } from "../workflows/workflow-node-model";
import "../workflows/workflows.css";
import "./ui-kit.css";

const sections = [
  ["colors", "Colors"],
  ["typography", "Typography"],
  ["icons", "Icons"],
  ["buttons", "Buttons"],
  ["icon-buttons", "Icon buttons"],
  ["menu-bar", "Menu bar"],
  ["overlays", "Menus and overlays"],
  ["tabs", "Tabs and toggles"],
  ["forms", "Forms"],
  ["badges", "Badges and status"],
  ["cards", "Cards"],
  ["charts", "Charts"],
  ["workflows", "Workflows"],
  ["traces", "Agent traces"],
  ["tables", "Tables"],
  ["skeletons", "Skeletons"],
  ["feedback", "Feedback"],
  ["chat", "Chat"],
  ["intelligent-ui", "Intelligent UI"],
] as const;
type SectionId = (typeof sections)[number][0];

const swatches = [
  ["--background", "Background"],
  ["--card", "Card"],
  ["--muted", "Muted"],
  ["--border", "Border"],
  ["--foreground", "Foreground"],
  ["--muted-foreground", "Muted text"],
  ["--text-subtle", "Subtle text"],
  ["--icon", "Icon"],
  ["--primary", "Primary"],
  ["--accent", "Accent"],
  ["--success-fill", "Success"],
  ["--attention-fill", "Attention"],
  ["--attention-surface", "Attention surface"],
  ["--destructive", "Destructive"],
  ["--danger-surface", "Danger surface"],
] as const;

const icons = [
  "chat",
  "list",
  "workflows",
  "agents",
  "studio",
  "folder",
  "trace",
  "metrics",
  "settings",
  "chip",
  "term",
  "search",
  "plus",
  "pen",
  "refresh",
  "projectRefresh",
  "projectSettings",
  "power",
  "side",
  "panelR",
  "up",
  "stop",
  "chevD",
  "back",
  "close",
  "mic",
] as const satisfies readonly QuietIconName[];

const buttonVariants = [
  "default",
  "outline",
  "secondary",
  "ghost",
  "destructive",
  "link",
] as const;

const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

function KitSection({
  id,
  description,
  children,
}: {
  id: SectionId;
  description: string;
  children: ReactNode;
}) {
  const title = sections.find(([key]) => key === id)![1];
  return (
    <section
      id={`ui-kit-${id}`}
      className="ui-kit-section"
      aria-labelledby={`ui-kit-${id}-title`}
    >
      <h2 className="ui-kit-section-title" id={`ui-kit-${id}-title`}>
        {title}
      </h2>
      <p className="ui-kit-section-description">{description}</p>
      {children}
    </section>
  );
}

function Specimen({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="ui-kit-specimen">
      <span className="ui-kit-label">{label}</span>
      <div className="ui-kit-row">{children}</div>
    </div>
  );
}

function IconButton({
  icon,
  label,
  variant = "ghost",
  size = "icon-sm",
}: {
  icon: QuietIconName;
  label: string;
  variant?: "ghost" | "outline" | "secondary" | "default";
  size?: "icon-xs" | "icon-sm" | "icon" | "icon-lg";
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={<Button variant={variant} size={size} aria-label={label} />}
      >
        <QuietIcon name={icon} />
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

function MenuBar() {
  const menus = [
    ["File", ["New chat", "New project…", "Open recent"]],
    ["Edit", ["Undo", "Redo", "Find…"]],
    ["View", ["Toggle sidebar", "Agent inbox", "Workflows"]],
    ["Help", ["Keyboard shortcuts", "Report a problem"]],
  ] as const;
  return (
    <div className="ui-kit-menubar" role="menubar" aria-label="Sample menu bar">
      <img className="size-[18px]" src="/app-icon.png" alt="" />
      {menus.map(([name, items]) => (
        <DropdownMenu key={name}>
          <DropdownMenuTrigger
            render={<Button variant="ghost" size="sm" role="menuitem" />}
          >
            {name}
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            {items.slice(0, -1).map((item) => (
              <DropdownMenuItem key={item}>{item}</DropdownMenuItem>
            ))}
            <DropdownMenuSeparator />
            <DropdownMenuItem>{items.at(-1)}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      ))}
    </div>
  );
}

function SampleHeader() {
  return (
    <div className="ui-kit-header">
      <IconButton icon="side" label="Toggle sidebar" />
      <QuietIcon name="workflows" className="size-4 text-muted-foreground" />
      <span className="shrink-0 text-sm font-semibold">Workflows</span>
      <span className="shrink-0 text-muted-foreground">/</span>
      <span className="min-w-0 truncate text-sm font-semibold">
        Ship the 0.9 changelog
      </span>
      <div className="ml-auto flex items-center gap-1">
        <IconButton icon="power" label="Master switch" />
        <IconButton icon="list" label="Background work" />
      </div>
    </div>
  );
}

function SampleSidebar() {
  const rows: [QuietIconName, string][] = [
    ["list", "Agent inbox"],
    ["workflows", "Workflows"],
    ["agents", "Agents"],
    ["studio", "Studios"],
  ];
  return (
    <nav className="ui-kit-sidebar" aria-label="Sample sidebar">
      <Button variant="outline" className="ui-kit-sidebar-search">
        <QuietIcon name="search" data-icon="inline-start" />
        <span>Search</span>
        <kbd className="ml-auto">⌘K</kbd>
      </Button>
      <span className="ui-kit-sidebar-label">Workspace</span>
      {rows.map(([icon, label], index) => (
        <a
          key={label}
          href="#ui-kit-menu-bar"
          className="ui-kit-sidebar-row"
          aria-current={index === 1 ? "page" : undefined}
          onClick={(event) => event.preventDefault()}
        >
          <QuietIcon name={icon} />
          {label}
        </a>
      ))}
    </nav>
  );
}

function sampleStep(
  id: string,
  dependsOn: string[],
  capability: WorkflowGraphData["nodes"][number]["capability"] = "agent",
  agentId: string | null = null,
): WorkflowGraphData["nodes"][number] {
  return {
    id,
    capability,
    agentId,
    instructions: "",
    dependsOn,
    inputs: dependsOn.length ? ["draft"] : [],
    outputs: ["draft"],
    timeoutSeconds: 600,
    maxAttempts: 2,
    covers: [],
    arguments: null,
  };
}

const sampleGraph: WorkflowGraphData = {
  schemaVersion: 1,
  objective: "Ship the 0.9 changelog",
  criteria: [],
  maxConcurrency: 2,
  input: null,
  nodes: [
    sampleStep("collect_changes", [], "script"),
    sampleStep("draft_notes", ["collect_changes"], "agent", "writer"),
    sampleStep("check_links", ["collect_changes"], "function"),
    sampleStep(
      "review_copy",
      ["draft_notes", "check_links"],
      "agent",
      "editor",
    ),
    sampleStep("publish", ["review_copy"], "agent_session"),
  ],
  edges: (
    [
      ["collect_changes", "draft_notes"],
      ["collect_changes", "check_links"],
      ["draft_notes", "review_copy"],
      ["check_links", "review_copy"],
      ["review_copy", "publish"],
    ] as const
  ).map(([from, to]) => ({ from, to, mappings: [] })),
};

const sampleStatuses = new Map<string, NodeStatus>([
  ["collect_changes", "succeeded"],
  ["draft_notes", "running"],
  ["check_links", "failed"],
  ["review_copy", "pending"],
  ["publish", "pending"],
]);

const sampleDurations = new Map([
  ["collect_changes", "4s"],
  ["draft_notes", "48s"],
]);

const nodeStatuses: NodeStatus[] = [
  "pending",
  "running",
  "waiting",
  "succeeded",
  "failed",
];

function WorkflowSamples() {
  const [selected, setSelected] = useState<string | null>("review_copy");
  return (
    // workflow-detail-page supplies the --wf-* status colours.
    <div className="workflow-detail-page ui-kit-workflows">
      <Specimen label="Step status">
        {nodeStatuses.map((status) => (
          <span key={status} className="ui-kit-status">
            <NodeStatusIcon status={status} />
            {statusLabel(status)}
          </span>
        ))}
      </Specimen>
      <Specimen label="Step kind">
        {sampleGraph.nodes.slice(0, 4).map((node) => (
          <span key={node.id} className="ui-kit-status">
            <NodeKindMark node={node} />
            {nodeKindLabel(node)}
          </span>
        ))}
      </Specimen>
      <Specimen label="Step chips">
        <div className="workflow-chip-row">
          {sampleGraph.nodes.map((node) => (
            <button
              key={node.id}
              type="button"
              className="workflow-chip"
              onClick={() => setSelected(node.id)}
            >
              <i
                className={`workflow-status-dot ${sampleStatuses.get(node.id)}`}
              />
              <span>{node.id.replaceAll("_", " ")}</span>
            </button>
          ))}
        </div>
      </Specimen>
      <Specimen label="Workflow list">
        <div className="workflow-list compact ui-kit-workflow-list">
          {(
            [
              ["Ship the 0.9 changelog", "Running · 2 of 5 steps", "running"],
              ["Triage new issues", "Paused", "waiting"],
              ["Nightly eval run", "Completed", "succeeded"],
              ["Rotate API keys", "Failed", "failed"],
            ] as const
          ).map(([title, meta, tone], index) => (
            <button
              key={title}
              type="button"
              className={`workflow-list-item${index === 0 ? " current" : ""}`}
              aria-current={index === 0 || undefined}
            >
              <i className={`workflow-state-dot ${tone}`} />
              <span className="workflow-list-copy">
                <span className="workflow-list-title">{title}</span>
                <span className="workflow-list-meta">{meta}</span>
              </span>
            </button>
          ))}
        </div>
      </Specimen>
      <h3 className="ui-kit-label ui-kit-workflow-graph-label">Graph</h3>
      <div
        className="workflow-canvas-stage ui-kit-workflow-stage"
        data-details-open="false"
      >
        <WorkflowGraph
          graph={sampleGraph}
          statuses={sampleStatuses}
          durations={sampleDurations}
          selectedNodeId={selected}
          onSelectNode={setSelected}
        />
      </div>
    </div>
  );
}

const traceStart = Date.parse("2026-10-20T15:42:30Z");

function sampleSpan(
  spanId: string,
  parentSpanId: string | null,
  kind: string,
  name: string,
  status: string,
  offsetMs: number,
  durationMs: number | null,
  extra: Partial<Span> = {},
): Span {
  return {
    spanId,
    parentSpanId,
    kind,
    name,
    status,
    provider: null,
    model: null,
    agentId: "dino",
    failureClass: null,
    conversationId: "desktop",
    workflowId: null,
    nodeAttemptId: null,
    cronJobId: null,
    projectId: null,
    epochId: "epoch-14",
    authMethod: null,
    retentionPin: false,
    durationMs,
    promptTokens: null,
    completionTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    costMicroUsd: null,
    startedAt: new Date(traceStart + offsetMs).toISOString(),
    endedAt:
      durationMs == null
        ? null
        : new Date(traceStart + offsetMs + durationMs).toISOString(),
    inputExcerpt: null,
    outputExcerpt: null,
    attributes: null,
    ...extra,
  };
}

const llmCall = (
  promptTokens: number,
  completionTokens: number,
  costMicroUsd: number,
): Partial<Span> => ({
  provider: "anthropic",
  model: "claude-sonnet-5-5",
  authMethod: "api_key",
  promptTokens,
  completionTokens,
  cacheReadTokens: 1280,
  cacheWriteTokens: 0,
  costMicroUsd,
});

// A request that reads two files, runs a command and times out. The
// scenario replays it: spans exist once started and stay running until done.
const scenarioSpans = [
  sampleSpan(
    "spn_d31a90",
    null,
    "request",
    "Verify rollback notes",
    "error",
    0,
    9000,
    {
      inputExcerpt: "Verify the database migration rollback notes.",
      outputExcerpt: "Stopped: the command timed out after 6 s.",
    },
  ),
  sampleSpan(
    "spn_d31a91",
    "spn_d31a90",
    "llm_call",
    "tool_loop",
    "ok",
    0,
    1200,
    {
      ...llmCall(1620, 74, 4100),
      inputExcerpt: "System prompt · epoch-14 · 3 skills · user request",
      outputExcerpt: "file_read ×2: docs/recovery-guide.md, docs/rollback.md",
    },
  ),
  sampleSpan("spn_d31a92", "spn_d31a90", "tool_call", "read", "ok", 1200, 400, {
    inputExcerpt: '{ "path": "docs/recovery-guide.md" }',
    outputExcerpt:
      "## Recovery\nRestore the last backup, then replay the journal.",
  }),
  sampleSpan("spn_d31a93", "spn_d31a90", "tool_call", "read", "ok", 1600, 300, {
    inputExcerpt: '{ "path": "docs/rollback.md" }',
    outputExcerpt: "## Rollback\n1. Stop the server\n2. Run the down migration",
  }),
  sampleSpan(
    "spn_d31a94",
    "spn_d31a90",
    "llm_call",
    "tool_loop",
    "ok",
    1900,
    1000,
    {
      ...llmCall(2380, 52, 5200),
      inputExcerpt: "…tool results from 2 file_read calls",
      outputExcerpt:
        "command: cargo test -p rushdino-server --test it recovery::",
    },
  ),
  sampleSpan(
    "spn_d31a95",
    "spn_d31a90",
    "tool_call",
    "command",
    "error",
    2900,
    6100,
    {
      inputExcerpt:
        '{ "command": "cargo test -p rushdino-server --test it recovery::" }',
      outputExcerpt: "timed out after 6 s",
    },
  ),
  sampleSpan(
    "spn_d31a96",
    "spn_d31a95",
    "command",
    "cargo test -p rushdino-server --test it recovery::",
    "error",
    3000,
    6000,
    {
      failureClass: "timeout",
      retentionPin: true,
      inputExcerpt: "cargo test -p rushdino-server --test it recovery::",
      outputExcerpt: "running 6 tests\ntest recovery::restore_backup … ok",
    },
  ),
];
const scenarioEnd = 9000;

function traceAt(
  script: Span[],
  time: number,
  traceId = "tr_5f9be2a017c4",
): Trace {
  const spans = script
    .filter((span) => Date.parse(span.startedAt) - traceStart <= time)
    .map((span) => {
      const end = Date.parse(span.endedAt!) - traceStart;
      return end <= time
        ? span
        : {
            ...span,
            status: "running",
            durationMs: null,
            endedAt: null,
            failureClass: null,
            promptTokens: null,
            completionTokens: null,
            cacheReadTokens: null,
            cacheWriteTokens: null,
            costMicroUsd: null,
            outputExcerpt: null,
          };
    });
  return { traceId, root: sampleTree(spans, null)[0] ?? null, spans };
}

function sampleTree(spans: Span[], parent: string | null): TraceNode[] {
  return spans
    .filter((span) => span.parentSpanId === parent)
    .map((span) => ({ span, children: sampleTree(spans, span.spanId) }));
}

const sampleTrace = traceAt(scenarioSpans, scenarioEnd);

const sampleTraceHistory = [
  {
    traceId: "tr_e07b94c15a3d",
    name: "Working on your request",
    status: "running",
    kind: "request",
    failureClass: null,
    durationMs: null,
    startedAt: "2026-10-20T18:05:41Z",
    promptTokens: 1980,
    completionTokens: 88,
    costMicroUsd: 5200,
    spanCount: 3,
  },
  {
    traceId: sampleTrace.traceId,
    name: "Verify rollback notes",
    status: "error",
    kind: "request",
    failureClass: "timeout",
    durationMs: scenarioEnd,
    startedAt: new Date(traceStart).toISOString(),
    promptTokens: 4000,
    completionTokens: 126,
    costMicroUsd: 9300,
    spanCount: scenarioSpans.length,
  },
  {
    traceId: "tr_8a41c0d9e3f2",
    name: "Compare release checklist",
    status: "ok",
    kind: "request",
    failureClass: null,
    durationMs: 4200,
    startedAt: "2026-10-20T18:00:12Z",
    promptTokens: 4964,
    completionTokens: 308,
    costMicroUsd: 12300,
    spanCount: 6,
  },
];

const traceFilters: [SpanFilter, string][] = [
  ["all", "All spans"],
  ["failures", "Failures"],
  ["llm", "LLM calls"],
  ["tools", "Tool calls"],
];

const scenarioSpeeds = ["0.5", "1", "2"] as const;

/** A replay clock: `time` runs from 0 to `end` ms at the chosen speed. */
function useScenario(end: number) {
  const [time, setTime] = useState(end);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState<(typeof scenarioSpeeds)[number]>("1");
  const [run, setRun] = useState(0);
  useEffect(() => {
    if (!playing) return;
    // Advance once per frame by the time that passed, so the replay keeps
    // an even pace and never steps ahead of what the screen can show.
    let last = performance.now();
    let frame = requestAnimationFrame(function tick(now) {
      const step = (now - last) * Number(speed);
      last = now;
      setTime((current) => {
        const next = Math.min(end, current + step);
        if (next >= end) setPlaying(false);
        return next;
      });
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [playing, speed, end]);
  const restart = () => {
    setTime(0);
    setRun((value) => value + 1);
    setPlaying(true);
  };
  return {
    time,
    end,
    playing,
    speed,
    setSpeed,
    run,
    restart,
    pause: () => setPlaying(false),
    toggle: () => (time >= end ? restart() : setPlaying(!playing)),
  };
}

function ScenarioBar({
  scenario,
  children,
}: {
  scenario: ReturnType<typeof useScenario>;
  children?: ReactNode;
}) {
  const { time, end, playing, speed, setSpeed } = scenario;
  return (
    <div className="ui-kit-scenario-bar">
      <Button variant="outline" size="sm" onClick={scenario.toggle}>
        {playing ? "Pause" : time >= end ? "Play scenario" : "Resume"}
      </Button>
      <Button variant="ghost" size="sm" onClick={scenario.restart}>
        Restart
      </Button>
      <ToggleGroup
        variant="segmented"
        aria-label="Playback speed"
        value={[speed]}
        onValueChange={(value: string[]) => {
          const next = scenarioSpeeds.find((item) => item === value[0]);
          if (next) setSpeed(next);
        }}
      >
        {scenarioSpeeds.map((item) => (
          <ToggleGroupItem key={item} value={item} aria-label={`${item}×`}>
            {item}×
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      {children}
      <Progress
        aria-label="Scenario progress"
        value={(time / end) * 100}
        className="w-40"
      />
      <span className="ui-kit-scenario-time">{(time / 1000).toFixed(1)} s</span>
    </div>
  );
}

function TraceScenario({
  filter,
  onFilterChange,
}: {
  filter: SpanFilter;
  onFilterChange: (filter: SpanFilter) => void;
}) {
  const scenario = useScenario(scenarioEnd);
  return (
    <>
      <ScenarioBar scenario={scenario} />
      <div className="ui-kit-trace">
        <TraceView
          key={scenario.run}
          trace={traceAt(scenarioSpans, scenario.time)}
          filter={filter}
          onFilterChange={onFilterChange}
        />
      </div>
    </>
  );
}

const chatDay = "2026-10-20T";

// The same kind of request, answered: it plans, reads five files, runs the
// tests and writes the reply.
const thinkingSpans = [
  sampleSpan(
    "spn_e40b10",
    null,
    "request",
    "Run the recovery tests",
    "ok",
    0,
    8200,
  ),
  sampleSpan(
    "spn_e40b11",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    0,
    1300,
  ),
  ...[
    "docs/recovery-guide.md",
    "docs/rollback.md",
    "server/src/recovery/mod.rs",
    "server/src/recovery/backup.rs",
    "server/tests/it/recovery.rs",
  ].map((path, index) =>
    sampleSpan(
      `spn_e40b2${index}`,
      "spn_e40b10",
      "tool_call",
      "read",
      "ok",
      1300 + index * 350,
      300,
      { inputExcerpt: JSON.stringify({ path }) },
    ),
  ),
  sampleSpan(
    "spn_e40b12",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    3100,
    700,
  ),
  sampleSpan(
    "spn_e40b13",
    "spn_e40b10",
    "tool_call",
    "command",
    "ok",
    3800,
    2900,
    {
      inputExcerpt: JSON.stringify({
        command: "cargo test -p rushdino-server --test it recovery::",
      }),
    },
  ),
  sampleSpan(
    "spn_e40b14",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    6700,
    1500,
  ),
];
const thinkingEnd = 8200;
const thinkingSources: AnswerSource[] = [
  {
    name: "recovery-guide.md",
    title: "Recovery guide – restore and replay",
    detail: "docs/recovery-guide.md",
  },
  {
    name: "rollback.md",
    title: "Rollback notes for 0.9.2",
    detail: "docs/rollback.md",
  },
  {
    name: "mod.rs",
    title: "Recovery module entry point",
    detail: "server/src/recovery/mod.rs",
  },
  {
    name: "backup.rs",
    title: "Backup restore and checksum",
    detail: "server/src/recovery/backup.rs",
  },
  {
    name: "recovery.rs",
    title: "Recovery integration tests",
    detail: "server/tests/it/recovery.rs",
  },
];
const thinkingAnswer = `**All 6 recovery tests pass**, and the rollback notes match the down migration [2,5].

- **Restore:** the backup is restored and its checksum checked before the journal replays [4].
- **Rollback:** stop the server, then run \`rushdino migrate down\` as the notes say [2].
- **Gap:** the guide doesn't mention the journal lock, which the module takes first [1,3].

Add one line about the lock to the recovery guide and the notes are complete.`;
// A research question: memory, web searches and pages, the code, a metrics
// command and a chart panel before the answer.
const researchSpans = [
  sampleSpan(
    "spn_f51c00",
    null,
    "request",
    "Why did turn latency go up?",
    "ok",
    0,
    9800,
  ),
  sampleSpan("spn_f51c01", "spn_f51c00", "llm_call", "tool_loop", "ok", 0, 900),
  sampleSpan(
    "spn_f51c02",
    "spn_f51c00",
    "tool_call",
    "memory_search",
    "ok",
    900,
    400,
    {
      inputExcerpt: JSON.stringify({ query: "turn latency regression" }),
    },
  ),
  ...[
    "tokio 1.44 scheduler latency regression",
    "reqwest pool idle timeout reconnect cost",
  ].map((query, index) =>
    sampleSpan(
      `spn_f51c1${index}`,
      "spn_f51c00",
      "tool_call",
      "web_search",
      "ok",
      1300 + index * 600,
      550,
      { inputExcerpt: JSON.stringify({ query }) },
    ),
  ),
  ...[
    "https://github.com/tokio-rs/tokio/releases/tag/tokio-1.44.0",
    "https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html",
    "https://www.rfc-editor.org/rfc/rfc9113",
  ].map((url, index) =>
    sampleSpan(
      `spn_f51c2${index}`,
      "spn_f51c00",
      "tool_call",
      "web_fetch",
      "ok",
      2500 + index * 450,
      400,
      { inputExcerpt: JSON.stringify({ url }) },
    ),
  ),
  sampleSpan("spn_f51c03", "spn_f51c00", "tool_call", "grep", "ok", 3850, 300, {
    inputExcerpt: JSON.stringify({
      pattern: "pool_idle_timeout",
      path: "crates",
    }),
  }),
  sampleSpan("spn_f51c04", "spn_f51c00", "tool_call", "read", "ok", 4150, 250, {
    inputExcerpt: JSON.stringify({ path: "crates/providers/src/http.rs" }),
  }),
  sampleSpan(
    "spn_f51c05",
    "spn_f51c00",
    "llm_call",
    "tool_loop",
    "ok",
    4400,
    700,
  ),
  sampleSpan(
    "spn_f51c06",
    "spn_f51c00",
    "tool_call",
    "command",
    "ok",
    5100,
    1300,
    {
      inputExcerpt: JSON.stringify({
        command: "rushdino metrics turn_latency_p95 --since 14d",
      }),
    },
  ),
  sampleSpan(
    "spn_f51c07",
    "spn_f51c00",
    "tool_call",
    "message",
    "ok",
    6400,
    2000,
    {
      inputExcerpt: JSON.stringify({
        title: "Turn latency p95, last 14 days",
        blocks: [{ type: "openui" }],
      }),
    },
  ),
  sampleSpan(
    "spn_f51c08",
    "spn_f51c00",
    "llm_call",
    "tool_loop",
    "ok",
    8400,
    1400,
  ),
];

type ThinkingStory = {
  label: string;
  question: ChatMessage;
  spans: Span[];
  end: number;
  traceId: string;
  answer?: string;
  sources?: AnswerSource[];
  followUps?: string[];
  failure?: string;
};

const thinkingStories = {
  answers: {
    label: "Answers",
    question: {
      id: "ui-kit-user-2",
      role: "user",
      content: "Run the recovery tests and tell me what fails.",
      created_at: `${chatDay}17:40:00`,
    },
    spans: thinkingSpans,
    end: thinkingEnd,
    traceId: "tr_c27e5a19b0d4",
    answer: thinkingAnswer,
    sources: thinkingSources,
    followUps: [
      "Add the journal lock to the recovery guide",
      "Run the backup tests too",
    ],
  },
  researches: {
    label: "Researches",
    question: {
      id: "ui-kit-user-3",
      role: "user",
      content: "Why did turn latency go up this week? Chart it.",
      created_at: `${chatDay}17:52:00`,
    },
    spans: researchSpans,
    end: 9800,
    traceId: "tr_9d03b7e61a25",
    answer: `**Turn latency p95 rose from 1.8 s to 2.6 s** after the upgrade to tokio 1.44 on Tuesday [1,4].

- **Cause:** the HTTP client drops idle connections after 30 s, so most turns pay for a new TLS handshake [2,4].
- **Not the cause:** memory notes show the same model and provider all week [3].
- **Fix:** raise \`pool_idle_timeout\` to 90 s in \`http.rs\` and keep HTTP/2 pings on [2,5].

The panel charts p95 for the last 14 days, with the jump on Tuesday.`,
    sources: [
      {
        name: "github.com",
        icon: "side",
        title: "tokio 1.44.0 release notes",
        detail: "github.com/tokio-rs/tokio/releases",
      },
      {
        name: "docs.rs",
        icon: "side",
        title: "reqwest ClientBuilder – pool_idle_timeout",
        detail: "docs.rs/reqwest",
      },
      {
        name: "MEMORY.md",
        icon: "list",
        title: "Provider notes for this week",
        detail: "memory/daily",
      },
      {
        name: "http.rs",
        title: "Provider HTTP client setup",
        detail: "crates/providers/src/http.rs",
      },
      {
        name: "rfc9113",
        icon: "side",
        title: "RFC 9113 – HTTP/2 PING frames",
        detail: "rfc-editor.org",
      },
    ],
    followUps: ["Open a pull request with the fix", "Compare with last month"],
  },
  "times out": {
    label: "Times out",
    question: {
      id: "ui-kit-user-2",
      role: "user",
      content: "Run the recovery tests and tell me what fails.",
      created_at: `${chatDay}17:40:00`,
    },
    spans: scenarioSpans,
    end: scenarioEnd,
    traceId: "tr_5f9be2a017c4",
    failure: "The command timed out after 6 s.",
  },
} satisfies Record<string, ThinkingStory>;
type ThinkingOutcome = keyof typeof thinkingStories;
const thinkingOutcomes = Object.keys(thinkingStories) as ThinkingOutcome[];
const answerSourceMs = 250;
const answerWordMs = 45;

function storyTimes(story: ThinkingStory) {
  const answerStart = story.end + (story.sources?.length ?? 0) * answerSourceMs;
  return {
    answerStart,
    end: story.answer
      ? answerStart + answerLength(story.answer) * answerWordMs
      : story.end,
  };
}

function ThinkingScenario() {
  const [outcome, setOutcome] = useState<ThinkingOutcome>("answers");
  const story: ThinkingStory = thinkingStories[outcome];
  const times = storyTimes(story);
  const scenario = useScenario(times.end);
  const { time } = scenario;
  const done = time >= scenario.end;
  const sources = story.sources ?? [];
  return (
    <>
      <ScenarioBar scenario={scenario}>
        <ToggleGroup
          variant="segmented"
          aria-label="Outcome"
          value={[outcome]}
          onValueChange={(value: string[]) => {
            const next = thinkingOutcomes.find((item) => item === value[0]);
            if (next) {
              setOutcome(next);
              scenario.restart();
            }
          }}
        >
          {thinkingOutcomes.map((item) => (
            <ToggleGroupItem key={item} value={item}>
              {thinkingStories[item].label}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </ScenarioBar>
      <div className="ui-kit-chat">
        <UserTurn message={story.question} />
        <Message>
          <MessageContent>
            <ThinkingTrace
              key={`${outcome}-${scenario.run}`}
              trace={traceAt(story.spans, time, story.traceId)}
              now={traceStart + time}
            />
          </MessageContent>
        </Message>
        {story.failure && done && (
          <FailureBubble error={story.failure} onSendAgain={noop} />
        )}
        {story.answer && time >= story.end && (
          <Message>
            <MessageContent>
              <StreamingAnswer
                key={`${outcome}-${scenario.run}`}
                answer={story.answer}
                sources={sources}
                sourcesShown={Math.min(
                  sources.length,
                  Math.floor((time - story.end) / answerSourceMs) + 1,
                )}
                shown={
                  done
                    ? Infinity
                    : Math.floor((time - times.answerStart) / answerWordMs)
                }
                streaming={!done}
                elapsedMs={times.end}
                followUps={story.followUps}
                onFollowUp={noop}
                onSendAgain={noop}
                onStop={scenario.pause}
                onFeedback={noop}
              />
            </MessageContent>
          </Message>
        )}
      </div>
    </>
  );
}

function TraceSamples() {
  const [filter, setFilter] = useState<SpanFilter>("all");
  const [history, setHistory] = useState(sampleTrace.traceId);
  return (
    <>
      <Specimen label="Status">
        <TraceStatus status="ok" />
        <TraceStatus status="running" />
        <TraceStatus status="error" />
        <TraceStatus status="error" label="timeout" />
      </Specimen>
      <Specimen label="Open and filter">
        <Button variant="ghost" size="icon-xs" aria-label="View message trace">
          <QuietIcon name="trace" />
        </Button>
        <div className="trace-segments" role="group" aria-label="Filter spans">
          {traceFilters.map(([value, label]) => (
            <button
              type="button"
              key={value}
              aria-pressed={filter === value}
              onClick={() => setFilter(value)}
            >
              {label}
            </button>
          ))}
        </div>
      </Specimen>
      <Specimen label="Recent traces">
        <div className="ui-kit-trace-history">
          {sampleTraceHistory.map((item) => (
            <TraceHistoryRow
              key={item.traceId}
              item={item}
              pressed={history === item.traceId}
              onSelect={() => setHistory(item.traceId)}
            />
          ))}
        </div>
      </Specimen>
      <p className="ui-kit-label ui-kit-workflow-graph-label">
        Scenario: a request calls the model, reads two files, runs a command and
        times out. Play it to watch spans start, bars grow, running spans pulse
        and the root cause get selected. Select a span or collapse a branch at
        any time.
      </p>
      <TraceScenario filter={filter} onFilterChange={setFilter} />
      <p className="ui-kit-label ui-kit-workflow-graph-label">
        Span details for a model call
      </p>
      <div className="ui-kit-trace-details">
        <SpanDetails span={scenarioSpans[1]!} rootCause={false} />
      </div>
    </>
  );
}

const sampleQuestion: ChatMessage = {
  id: "ui-kit-user-1",
  role: "user",
  content: "Which changelog entries are missing for 0.9.2?",
  created_at: `${chatDay}17:31:00`,
};

const sampleAnswer: ChatMessage = {
  id: "ui-kit-agent-1",
  role: "assistant",
  content: "Four merged pull requests have no changelog entry yet.",
  created_at: `${chatDay}17:32:00`,
  traceId: "tr_8a41c0d9e3f2",
  rich_content: {
    fallbackText: "Four merged pull requests have no changelog entry yet.",
    blocks: [
      {
        type: "formatted_text",
        format: "markdown",
        text: "Four merged pull requests have no changelog entry yet:\n\n- **#412** retry failed Workflow steps\n- **#418** pin traces\n- **#421** `rushdino doctor` checks the socket\n- **#425** dark mode for panels\n\nAdd them with:",
      },
      {
        type: "code_block",
        language: "bash",
        code: "rushdino changelog add 412 418 421 425",
      },
      {
        type: "link_buttons",
        items: [{ label: "Open the release project", url: "#/ui-kit" }],
      },
    ],
  },
};

const sampleThinking: ChatMessage = {
  id: "ui-kit-user-2",
  role: "user",
  content: "Run the recovery tests and tell me what fails.",
  created_at: `${chatDay}17:40:00`,
};

const sampleInputRequest: InputRequest = {
  requestId: "ui-kit-question",
  payload: {
    spec: {
      title: "Which rollback scope should I check?",
      description: "Dino needs this before running the recovery tests.",
      submitLabel: "Answer",
      fields: [
        {
          name: "scope",
          label: "Scope",
          type: "radio",
          required: true,
          defaultValue: "migrations",
          options: [
            { label: "Migrations only", value: "migrations" },
            { label: "Migrations and backups", value: "backups" },
          ],
        },
        {
          name: "notes",
          label: "Anything else?",
          type: "textarea",
          required: false,
          placeholder: "Optional",
          options: [],
        },
      ],
    },
  },
};

const sampleRuns: {
  label: string;
  run: Parameters<typeof dinoStatus>[0];
}[] = [
  { label: "No run", run: null },
  { label: "Thinking", run: { state: "running" } },
  { label: "Tool", run: { state: "running", activeTool: "web_search" } },
  { label: "Command", run: { state: "running", activeTool: "bash" } },
  { label: "Question", run: { state: "awaiting_input" } },
  { label: "Stop", run: { state: "running", abortRequested: true } },
];

const toneStatus: Record<DinoTone, string> = {
  idle: "idle",
  working: "running",
  waiting: "attention",
};

const samplePanelSource =
  'root = Panel([Text("Release 0.9.2 is two tasks from done."), Metrics("tasks"), DataTable("tasks"), BarChart("tasks"), Checklist()])';

const samplePanelRows = [
  { id: "task_notes", label: "Write release notes", status: "completed" },
  { id: "task_migrate", label: "Run migration 0042", status: "completed" },
  { id: "task_recovery", label: "Verify recovery guide", status: "running" },
  { id: "task_rollback", label: "Choose rollback scope", status: "needs_you" },
];

const samplePanel: Omit<PanelDocument, "sourceHash"> = {
  version: 1,
  libraryId: "rushdino",
  libraryVersion: "1",
  panelId: "panel_ui_kit_release",
  source: samplePanelSource,
  snapshotAt: `${chatDay}17:32:00Z`,
  fallbackText:
    "Release 0.9.2: 4 tasks, 2 completed, 1 running, 1 needs you (choose the rollback scope).",
  scopeProjectId: null,
  dataBindings: {
    tasks: {
      title: "Release 0.9.2 tasks",
      entityType: "task",
      rows: samplePanelRows,
      counts: [
        { label: "Completed", value: 2 },
        { label: "Running", value: 1 },
        { label: "Needs you", value: 1 },
      ],
    },
  },
  actions: samplePanelRows.map((row) => ({
    id: `tasks:${row.id}`,
    label: row.label,
    entityType: "task" as const,
    entityId: row.id,
  })),
};

/** The real sandboxed panel renderer, mounted with a sample snapshot. */
function SamplePanel() {
  const frame = useRef<HTMLIFrameElement>(null);
  const [mount, setMount] = useState<PanelMount | null>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let live = true;
    void sha256Hex(samplePanelSource).then((sourceHash) => {
      if (!live) return;
      setMount({
        protocolVersion: 1,
        panel: { ...samplePanel, sourceHash },
        generationId: "ui-kit-sample-generation",
        state: initialPanelState,
        dark: document.documentElement.classList.contains("dark"),
      });
    });
    return () => {
      live = false;
    };
  }, []);
  useEffect(() => {
    if (!mount) return;
    const onMessage = (event: MessageEvent<unknown>) => {
      if (
        event.source === frame.current?.contentWindow &&
        isRecord(event.data) &&
        event.data.generationId === mount.generationId &&
        event.data.type === "ready"
      )
        setReady(true);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [mount]);
  return (
    <PanelShell
      snapshotAt={samplePanel.snapshotAt}
      status={ready ? "Panel ready" : "Preparing interactive view…"}
      done={ready}
      announce={false}
    >
      <div className="relative h-[26rem] shrink-0">
        {!ready && (
          <p className="whitespace-pre-wrap p-3 text-sm leading-relaxed text-muted-foreground">
            {samplePanel.fallbackText}
          </p>
        )}
        {mount && (
          <iframe
            ref={frame}
            title="Interactive snapshot"
            src="/openui/panel.html"
            sandbox="allow-scripts"
            className={cn(
              "absolute inset-0 size-full border-0",
              !ready && "invisible",
            )}
            onLoad={() => frame.current?.contentWindow?.postMessage(mount, "*")}
          />
        )}
      </div>
    </PanelShell>
  );
}

function DinoBubble({ children }: { children: ReactNode }) {
  return (
    <Message>
      <MessageContent>
        <Bubble variant="muted">
          <BubbleContent>{children}</BubbleContent>
        </Bubble>
      </MessageContent>
    </Message>
  );
}

const noop = () => {};

export function UiKitPage() {
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "UI kit",
        // metrics-page supplies the --metric-series-* chart colors.
        className: "page ui-kit-page metrics-page",
        role: "region",
      }}
    >
      <PageHeading
        title="UI kit"
        subtitle="The components, tokens and patterns RushDino screens are built from. All data here is sample data."
      />
      <nav className="ui-kit-toc" aria-label="UI kit sections">
        {sections.map(([id, title]) => (
          <a
            key={id}
            href={`#ui-kit-${id}`}
            onClick={(event) => {
              // The app routes on the hash, so jump without changing it.
              event.preventDefault();
              document
                .getElementById(`ui-kit-${id}`)
                ?.scrollIntoView({ block: "start" });
            }}
          >
            {title}
          </a>
        ))}
      </nav>

      <KitSection
        id="colors"
        description="Theme tokens from styles.css. They follow the light or dark appearance."
      >
        <div className="ui-kit-swatches">
          {swatches.map(([token, name]) => (
            <div className="ui-kit-swatch" key={token}>
              <span style={{ background: `var(${token})` }} />
              <b>{name}</b>
              <code>{token}</code>
            </div>
          ))}
        </div>
        <Specimen label="Chart series">
          {Array.from({ length: 8 }, (_, i) => (
            <span
              key={i}
              className="ui-kit-series"
              style={{ background: color(i + 1) }}
              title={`--metric-series-${i + 1}`}
            />
          ))}
        </Specimen>
      </KitSection>

      <KitSection
        id="typography"
        description="System font at 11.5, 13 and 15 px; page titles are 20 px semibold."
      >
        <div className="ui-kit-type">
          <p className="text-xl font-semibold tracking-tight">Page title</p>
          <p className="text-base font-semibold">Section heading</p>
          <p className="text-sm">Body text for rows, cards and messages.</p>
          <p className="text-sm text-muted-foreground">
            Secondary text for descriptions and metadata.
          </p>
          <p className="text-xs text-muted-foreground">Caption · 2 min ago</p>
          <p className="font-mono text-xs">exe_77d2e8b0 · 1.2 s</p>
        </div>
      </KitSection>

      <KitSection
        id="icons"
        description="QuietIcon: a 16 px, 1.4 stroke icon set shared with the design mock."
      >
        <div className="ui-kit-icons">
          {icons.map((name) => (
            <div key={name} className="ui-kit-icon" data-icon-name={name}>
              <QuietIcon name={name} />
              <code>{name}</code>
            </div>
          ))}
          <div className="ui-kit-icon" data-icon-name="mascot">
            <MascotAvatar size={20} />
            <code>MascotAvatar</code>
          </div>
        </div>
      </KitSection>

      <KitSection
        id="buttons"
        description="Use one primary button per view. Secondary actions use outline or ghost."
      >
        {buttonVariants.map((variant) => (
          <Specimen key={variant} label={variant}>
            <Button variant={variant} size="xs">
              Extra small
            </Button>
            <Button variant={variant} size="sm">
              Small
            </Button>
            <Button variant={variant}>Default</Button>
            <Button variant={variant} size="lg">
              Large
            </Button>
            <Button variant={variant} disabled>
              Disabled
            </Button>
          </Specimen>
        ))}
        <Specimen label="With icon and busy">
          <Button>
            <QuietIcon name="plus" data-icon="inline-start" />
            New task
          </Button>
          <Button variant="outline">
            Open
            <QuietIcon name="chevD" data-icon="inline-end" />
          </Button>
          <Button variant="outline" disabled aria-busy>
            <Spinner data-icon="inline-start" />
            Testing…
          </Button>
        </Specimen>
      </KitSection>

      <KitSection
        id="icon-buttons"
        description="Icon-only buttons always carry an aria-label and a tooltip."
      >
        <Specimen label="Sizes (ghost)">
          <IconButton icon="refresh" label="Refresh" size="icon-xs" />
          <IconButton icon="refresh" label="Refresh" size="icon-sm" />
          <IconButton icon="refresh" label="Refresh" size="icon" />
          <IconButton icon="refresh" label="Refresh" size="icon-lg" />
        </Specimen>
        <Specimen label="Variants">
          <IconButton icon="up" label="Send" variant="default" />
          <IconButton icon="pen" label="Edit" variant="outline" />
          <IconButton icon="mic" label="Dictate" variant="secondary" />
          <IconButton icon="close" label="Close" />
        </Specimen>
        <Specimen label="Toggle">
          <Toggle aria-label="Show trace" size="sm">
            <QuietIcon name="trace" />
          </Toggle>
          <Toggle aria-label="Show side panel" size="sm" defaultPressed>
            <QuietIcon name="panelR" />
          </Toggle>
        </Specimen>
      </KitSection>

      <KitSection
        id="menu-bar"
        description="Navigation chrome: menu bar, page header with breadcrumb and toolbar, and sidebar rows."
      >
        <Specimen label="Menu bar">
          <MenuBar />
        </Specimen>
        <Specimen label="Page header">
          <SampleHeader />
        </Specimen>
        <Specimen label="Sidebar">
          <SampleSidebar />
        </Specimen>
      </KitSection>

      <KitSection
        id="overlays"
        description="Dropdown menus, popovers, dialogs and sheets. Close controls and footers stay outside the scrolling body."
      >
        <Specimen label="Triggers">
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  size="icon-sm"
                  variant="ghost"
                  aria-label="More actions"
                />
              }
            >
              <MoreHorizontal />
            </DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuItem>View models</DropdownMenuItem>
              <DropdownMenuItem>Edit…</DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive">Remove</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          <Popover>
            <PopoverTrigger render={<Button variant="outline" />}>
              Popover
            </PopoverTrigger>
            <PopoverContent>
              <PopoverHeader>
                <PopoverTitle>Runtime status</PopoverTitle>
                <PopoverDescription>
                  Dino is idle. Two background tasks are queued.
                </PopoverDescription>
              </PopoverHeader>
            </PopoverContent>
          </Popover>
          <Dialog>
            <DialogTrigger render={<Button variant="outline" />}>
              Dialog
            </DialogTrigger>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>Delete project?</DialogTitle>
                <DialogDescription>
                  Its chats and Library files are removed from this computer.
                </DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <DialogClose render={<Button variant="outline" />}>
                  Cancel
                </DialogClose>
                <DialogClose render={<Button variant="destructive" />}>
                  Delete
                </DialogClose>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <Sheet>
            <SheetTrigger render={<Button variant="outline" />}>
              Sheet
            </SheetTrigger>
            <SheetContent>
              <SheetHeader>
                <SheetTitle>Dino settings</SheetTitle>
                <SheetDescription>
                  Model, skills and autonomy for this conversation.
                </SheetDescription>
              </SheetHeader>
              <SheetFooter>
                <Button>Save</Button>
              </SheetFooter>
            </SheetContent>
          </Sheet>
        </Specimen>
      </KitSection>

      <KitSection
        id="tabs"
        description="Tabs switch views of one page; segmented toggles pick a filter such as a time range."
      >
        <Tabs defaultValue="overview">
          <TabsList aria-label="Sample views">
            <TabsTrigger value="overview">Overview</TabsTrigger>
            <TabsTrigger value="breakdown">Breakdown</TabsTrigger>
            <TabsTrigger value="compare">Compare</TabsTrigger>
          </TabsList>
          <TabsContent value="overview" className="ui-kit-tab-body">
            Overview content.
          </TabsContent>
          <TabsContent value="breakdown" className="ui-kit-tab-body">
            Breakdown content.
          </TabsContent>
          <TabsContent value="compare" className="ui-kit-tab-body">
            Compare content.
          </TabsContent>
        </Tabs>
        <Specimen label="Segmented">
          <ToggleGroup
            multiple={false}
            defaultValue={["7d"]}
            size="sm"
            variant="segmented"
            spacing={0.5}
            aria-label="Time range"
          >
            {["24h", "7d", "30d"].map((range) => (
              <ToggleGroupItem
                key={range}
                value={range}
                aria-label={`Last ${range}`}
              >
                {range}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </Specimen>
      </KitSection>

      <KitSection
        id="forms"
        description="Every control has a visible label; descriptions sit under the control."
      >
        <FieldGroup className="ui-kit-form">
          <Field>
            <FieldLabel htmlFor="ui-kit-name">Project name</FieldLabel>
            <Input id="ui-kit-name" placeholder="RushDino" />
            <FieldDescription>Shown in the sidebar.</FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="ui-kit-search">Search</FieldLabel>
            <InputGroup>
              <InputGroupAddon>
                <QuietIcon name="search" />
              </InputGroupAddon>
              <InputGroupInput
                id="ui-kit-search"
                type="search"
                placeholder="Search tasks…"
              />
            </InputGroup>
          </Field>
          <Field>
            <FieldLabel htmlFor="ui-kit-notes">Instructions</FieldLabel>
            <Textarea
              id="ui-kit-notes"
              placeholder="Tell the agent how to work…"
            />
          </Field>
          <Field>
            <FieldLabel>Model</FieldLabel>
            <Select
              items={[
                { value: "claude-sonnet-5", label: "claude-sonnet-5" },
                { value: "gpt-5", label: "gpt-5" },
              ]}
              defaultValue="claude-sonnet-5"
            >
              <SelectTrigger aria-label="Model" className="w-[220px]">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="claude-sonnet-5">
                    claude-sonnet-5
                  </SelectItem>
                  <SelectItem value="gpt-5">gpt-5</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
          <Field orientation="horizontal">
            <Checkbox id="ui-kit-check" defaultChecked />
            <FieldLabel htmlFor="ui-kit-check">Notify me when done</FieldLabel>
          </Field>
          <Field orientation="horizontal">
            <Switch id="ui-kit-switch" defaultChecked />
            <FieldLabel htmlFor="ui-kit-switch">Start at login</FieldLabel>
          </Field>
          <RadioGroup defaultValue="selective" aria-label="Group response mode">
            {[
              ["selective", "Reply when mentioned"],
              ["all", "Reply to every message"],
            ].map(([value, label]) => (
              <Field orientation="horizontal" key={value}>
                <RadioGroupItem id={`ui-kit-radio-${value}`} value={value} />
                <FieldLabel htmlFor={`ui-kit-radio-${value}`}>
                  {label}
                </FieldLabel>
              </Field>
            ))}
          </RadioGroup>
        </FieldGroup>
      </KitSection>

      <KitSection
        id="badges"
        description="Status colors: indigo is running, green is done, amber needs you, red failed."
      >
        <Specimen label="Badge">
          {(
            [
              "default",
              "attention",
              "success",
              "destructive",
              "secondary",
              "outline",
              "ghost",
            ] as const
          ).map((variant) => (
            <Badge key={variant} variant={variant}>
              {variant}
            </Badge>
          ))}
        </Specimen>
        <Specimen label="Status">
          {(
            [
              ["running", "Running"],
              ["done", "Done"],
              ["attention", "Needs you"],
              ["failed", "Failed"],
              ["idle", "Not started"],
            ] as const
          ).map(([status, label]) => (
            <span key={status} className="ui-kit-status" data-status={status}>
              <i />
              {label}
            </span>
          ))}
        </Specimen>
      </KitSection>

      <KitSection
        id="cards"
        description="Cards group one object. Keep one action row in the footer."
      >
        <div className="ui-kit-cards">
          <Card>
            <CardHeader>
              <CardTitle>Beat pad</CardTitle>
              <CardDescription>A tiny music studio.</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <span>Revision 1</span>
              <Badge variant="attention">Awaiting approval</Badge>
            </CardContent>
            <CardFooter className="mt-auto gap-2">
              <Button size="sm">Review</Button>
              <Button size="sm" variant="ghost">
                Open
              </Button>
            </CardFooter>
          </Card>
          <Card>
            <CardHeader>
              <CardDescription>Tokens · 7 days</CardDescription>
              <CardTitle className="text-2xl tabular-nums">1.4M</CardTitle>
            </CardHeader>
            <CardContent>
              <Sparkline values={[4, 6, 5, 9, 7, 11, 10]} index={1} />
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Workflow</CardTitle>
            </CardHeader>
            <CardContent>
              <dl className="ui-kit-details">
                <DetailRow label="Status" value="Running" />
                <DetailRow label="Started" value="17:31" />
                <DetailRow label="Cost" value="$0.045" />
              </dl>
            </CardContent>
          </Card>
        </div>
      </KitSection>

      <KitSection
        id="charts"
        description="MetricChart draws stacked bars, curves and a shaded band; Sparkline sits in KPI cards."
      >
        <div className="ui-kit-charts">
          <div>
            <h3 className="ui-kit-label">Stacked bars</h3>
            <MetricChart
              label="Sample token usage by day"
              labels={days}
              series={[
                {
                  name: "Input",
                  values: [32, 41, 28, 55, 47, 18, 22],
                  color: color(1),
                },
                {
                  name: "Output",
                  values: [12, 16, 10, 21, 18, 6, 9],
                  color: color(3),
                },
              ]}
              height={180}
            />
          </div>
          <div>
            <h3 className="ui-kit-label">Lines</h3>
            <MetricChart
              label="Sample latency by day"
              labels={days}
              series={[
                {
                  name: "p50",
                  values: [420, 380, 510, 460, 390, 350, 400],
                  color: color(2),
                },
                {
                  name: "p95",
                  values: [1200, 1100, 1500, 1350, 1180, 990, 1050],
                  color: color(4),
                },
              ]}
              lines
              milliseconds
              height={180}
            />
          </div>
          <div>
            <h3 className="ui-kit-label">Band</h3>
            <MetricChart
              label="Sample cache hit rate range"
              labels={days}
              series={[
                {
                  name: "Best",
                  values: [8, 9, 7, 10, 9, 8, 9],
                  color: color(1),
                },
                {
                  name: "Worst",
                  values: [4, 5, 3, 6, 5, 4, 5],
                  color: color(1),
                  dashed: true,
                },
              ]}
              lines
              shadeBetween
              axisSide="left"
              height={180}
            />
          </div>
        </div>
      </KitSection>

      <KitSection
        id="workflows"
        description="Workflows show steps as a graph. Each step carries a status icon and a kind mark; chips and list rows reuse the same status colours."
      >
        <WorkflowSamples />
      </KitSection>

      <KitSection
        id="traces"
        description="A trace records what an agent did for one request: each model call, tool call and command is a span with its timing, tokens and cost. A failure is traced to its root cause."
      >
        <TraceSamples />
      </KitSection>

      <KitSection
        id="tables"
        description="Tables list comparable rows; numbers are right aligned and tabular."
      >
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Tool</TableHead>
              <TableHead>Status</TableHead>
              <TableHead className="text-right">Calls</TableHead>
              <TableHead className="text-right">p95</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {(
              [
                ["read_file", "Done", 412, "38 ms"],
                ["run_command", "Done", 96, "2.4 s"],
                ["web_search", "Failed", 12, "4.1 s"],
              ] as const
            ).map(([tool, status, calls, p95]) => (
              <TableRow key={tool}>
                <TableCell className="font-mono text-xs">{tool}</TableCell>
                <TableCell>{status}</TableCell>
                <TableCell className="text-right tabular-nums">
                  {calls}
                </TableCell>
                <TableCell className="text-right tabular-nums">{p95}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </KitSection>

      <KitSection
        id="skeletons"
        description="Placeholders with the shape of the content they stand for. They pulse like any live state and hold still under Reduce Motion."
      >
        <Specimen label="Text">
          <div className="flex w-64 flex-col gap-2">
            <Skeleton className="h-4 w-1/2" />
            <Skeleton className="h-3 w-full" />
            <Skeleton className="h-3 w-4/5" />
          </div>
        </Specimen>
        <Specimen label="Controls">
          <Skeleton className="h-[28px] w-20 rounded-lg" />
          <Skeleton className="size-[28px] rounded-lg" />
          <Skeleton className="h-[20px] w-14 rounded-full" />
          <Skeleton className="h-[30px] w-48 rounded-lg" />
        </Specimen>
        <Specimen label="List rows">
          <div className="flex w-80 flex-col gap-4">
            {[0, 1, 2].map((row) => (
              <div className="flex items-center gap-3" key={row}>
                <Skeleton className="size-9 rounded-lg" />
                <div className="flex min-w-0 flex-1 flex-col gap-2">
                  <Skeleton className="h-3 w-2/5" />
                  <Skeleton className="h-3 w-3/4" />
                </div>
              </div>
            ))}
          </div>
        </Specimen>
        <div className="ui-kit-feedback">
          <Card aria-hidden="true">
            <CardHeader>
              <Skeleton className="h-4 w-2/5" />
              <Skeleton className="h-3 w-3/5" />
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              <Skeleton className="h-3 w-full" />
              <Skeleton className="h-3 w-5/6" />
              <Skeleton className="h-3 w-2/3" />
            </CardContent>
          </Card>
          <Card aria-hidden="true">
            <CardHeader>
              <Skeleton className="h-4 w-1/3" />
            </CardHeader>
            <CardContent className="ui-kit-skeleton-chart">
              {[40, 65, 52, 80, 58, 72, 46].map((height, bar) => (
                <Skeleton
                  key={bar}
                  className="flex-1 rounded-sm"
                  style={{ height: `${height}%` }}
                />
              ))}
            </CardContent>
          </Card>
          <Card aria-hidden="true">
            <CardContent className="flex flex-col gap-3">
              {[0, 1, 2, 3].map((row) => (
                <div className="flex items-center gap-4" key={row}>
                  <Skeleton className="h-3 flex-1" />
                  <Skeleton className="h-3 w-12" />
                  <Skeleton className="h-3 w-10" />
                </div>
              ))}
            </CardContent>
          </Card>
        </div>
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Page loading (ContentLoading)
        </p>
        <div className="ui-kit-skeleton-page">
          <ContentLoading />
        </div>
      </KitSection>

      <KitSection
        id="feedback"
        description="Loading, progress, empty and error states."
      >
        <Specimen label="Loading">
          <span className="flex items-center gap-2 text-sm text-muted-foreground">
            <Spinner />
            Loading workspace…
          </span>
        </Specimen>
        <Specimen label="Progress">
          <Progress aria-label="Memory usage" value={62} className="w-64" />
        </Specimen>
        <div className="ui-kit-feedback">
          <Alert variant="destructive">
            <AlertCircle />
            <AlertTitle>Unable to load metrics</AlertTitle>
            <AlertDescription>
              Couldn&apos;t reach RushDino. Check that the server is running.
            </AlertDescription>
          </Alert>
          <Alert>
            <QuietIcon name="power" />
            <AlertTitle>Autonomous work is off</AlertTitle>
            <AlertDescription>Chat still works.</AlertDescription>
          </Alert>
          <Empty className="border">
            <EmptyHeader>
              <EmptyMedia>
                <MascotAvatar size={48} />
              </EmptyMedia>
              <EmptyTitle>No studios yet</EmptyTitle>
              <EmptyDescription>
                Ask Dino to build one in chat.
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        </div>
      </KitSection>

      <KitSection
        id="chat"
        description="You on the right in a tinted bubble; Dino on the left. While Dino works the bubble shows typing dots and the runtime panel names what it is doing."
      >
        <Specimen label="Dino status">
          {sampleRuns.map(({ label, run }) => {
            const status = dinoStatus(run);
            return (
              <span
                key={label}
                className="ui-kit-status"
                data-status={toneStatus[status.tone]}
              >
                <i />
                {status.label}
              </span>
            );
          })}
        </Specimen>
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Question and answer
        </p>
        <div className="ui-kit-chat">
          <Marker variant="separator">
            <MarkerContent>Today</MarkerContent>
          </Marker>
          <UserTurn message={sampleQuestion} />
          <AgentTurn message={sampleAnswer} onSendAgain={noop} />
        </div>
        <p className="ui-kit-label ui-kit-workflow-graph-label">Thinking</p>
        <div className="ui-kit-chat">
          <UserTurn message={sampleThinking} />
          <WorkingBubble />
        </div>
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Thinking trace and streamed answer: while Dino works, each model call,
          file read and command appears as a step with a live timer; then source
          cards pop in and the answer streams in word by word with citation
          chips. Play it to watch steps fade up, sources pop in and the tick
          draw itself; switch the outcome to see a timeout. Select the header to
          fold the steps.
        </p>
        <ThinkingScenario />
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Dino asks a question
        </p>
        <div className="ui-kit-chat">
          <QuestionCard
            request={sampleInputRequest}
            pending={false}
            error={null}
            onSubmit={noop}
            onCancel={noop}
          />
        </div>
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Reply stopped
        </p>
        <div className="ui-kit-chat">
          <FailureBubble onSendAgain={noop} />
        </div>
      </KitSection>

      <KitSection
        id="intelligent-ui"
        description="When an answer is about Projects, Tasks or Workflows, Dino attaches a read-only panel. It renders in a sandboxed frame from a server snapshot; its only action opens an existing item. The text summary stands in while it loads or if it fails."
      >
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Panel in an answer (live renderer)
        </p>
        <div className="ui-kit-chat">
          <DinoBubble>
            <p>Release 0.9.2 is two tasks from done.</p>
            <SamplePanel />
          </DinoBubble>
        </div>
        <p className="ui-kit-label ui-kit-workflow-graph-label">
          Loading and unavailable
        </p>
        <div className="ui-kit-panels">
          <PanelShell
            snapshotAt={samplePanel.snapshotAt}
            status="Preparing interactive view…"
            done={false}
            announce={false}
          >
            <p className="p-3 text-sm leading-relaxed text-muted-foreground">
              {samplePanel.fallbackText}
            </p>
          </PanelShell>
          <PanelShell
            snapshotAt={samplePanel.snapshotAt}
            status="Read-only snapshot"
            done={false}
            announce={false}
          >
            <PanelUnavailable
              reason="The interactive view did not finish loading. The text summary remains available."
              summary={samplePanel.fallbackText}
              onRetry={noop}
            />
          </PanelShell>
        </div>
      </KitSection>
    </ScrollArea>
  );
}
