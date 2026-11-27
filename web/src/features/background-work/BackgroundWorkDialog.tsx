import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  CircleDashed,
  CircleHelp,
  Clock3,
  Activity,
  LoaderCircle,
  OctagonX,
  RefreshCw,
  ShieldAlert,
} from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { messageOf, request } from "@/lib/http";
import { MarkdownContent } from "../chat/MarkdownContent";
import "./background-work.css";

type RunSnapshot = {
  id: string;
  title: string;
  state: string;
  source: string | null;
  sessionId: string | null;
  inputText: string | null;
  outputText: string | null;
  provider: string;
  model: string;
  queuePosition: number | null;
  activeTool: string | null;
  abortRequested: boolean;
  error: string | null;
  createdAt: string;
  startedAt: string | null;
  completedAt: string | null;
  updatedAt: string;
  parentSessionId: string | null;
  parentRunId: string | null;
  parentTitle: string | null;
};

type Filter = "all" | "active" | "attention" | "finished";

const backgroundRunsKey = ["background-runs"] as const;
const activeStates = new Set(["queued", "running"]);
const attentionStates = new Set([
  "awaiting_approval",
  "awaiting_input",
  "blocked",
  "failed",
]);
const finishedStates = new Set(["completed", "aborted"]);
const knownStates = new Set([
  ...activeStates,
  ...attentionStates,
  ...finishedStates,
]);

const filters: { value: Filter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "active", label: "Active" },
  { value: "attention", label: "Needs attention" },
  { value: "finished", label: "Finished" },
];
const emptyRuns: RunSnapshot[] = [];

export function BackgroundWorkDialog({ onClose }: { onClose: () => void }) {
  const [filter, setFilter] = useState<Filter>("all");
  const query = useQuery({
    queryKey: backgroundRunsKey,
    queryFn: ({ signal }) =>
      request<{ items: RunSnapshot[] }>("/api/background-runs", { signal }),
    refetchInterval: 5000,
  });

  const items = query.data?.items ?? emptyRuns;
  const orderedRuns = useMemo(() => sortRuns(items), [items]);
  const counts = useMemo(() => getCounts(items), [items]);
  const visibleRuns = useMemo(
    () => orderedRuns.filter((run) => matchesFilter(run, filter)),
    [filter, orderedRuns],
  );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent size="wide" layout="panel" showCloseButton={false}>
        <div className="flex flex-none items-start justify-between gap-4 px-6 pt-6 pb-5 max-sm:flex-wrap max-sm:px-4 max-sm:pt-5 max-sm:pb-4">
          <DialogHeader className="min-w-0 max-sm:w-full">
            <div className="flex min-w-0 flex-col gap-1">
              <div className="flex min-w-0 items-start gap-3">
                <Activity
                  aria-hidden="true"
                  className="mt-0.5 size-[20px] shrink-0 text-signal"
                />
                <div className="min-w-0">
                  <DialogTitle>
                    <span className="truncate">Background work</span>
                  </DialogTitle>
                  <DialogDescription>
                    Background sessions and delegated work
                  </DialogDescription>
                </div>
              </div>
            </div>
          </DialogHeader>
          <div className="flex shrink-0 items-center gap-1 max-sm:ml-auto">
            <Button
              aria-label="Refresh background work"
              disabled={query.isFetching}
              onClick={() => void query.refetch()}
              size="sm"
              title="Refresh background work"
              type="button"
              variant="outline"
            >
              <RefreshCw
                aria-hidden="true"
                className={query.isFetching ? "animate-spin" : undefined}
              />
              Refresh
            </Button>
            <Button
              aria-label="Close background work"
              onClick={onClose}
              size="sm"
              type="button"
              variant="ghost"
            >
              Close
            </Button>
          </div>
        </div>

        <div className="background-work-toolbar flex items-center justify-between gap-3">
          <ToggleGroup
            aria-label="Filter background work"
            className="max-w-full flex-wrap"
            multiple={false}
            onValueChange={(value) => setFilter((value[0] as Filter) ?? "all")}
            value={[filter]}
            variant="segmented"
            size="sm"
            spacing={1}
          >
            {filters.map((item) => (
              <ToggleGroupItem
                aria-label={`${item.label}: ${counts[item.value]}`}
                key={item.value}
                value={item.value}
              >
                {item.label}
                <Badge className="shrink-0" variant="secondary">
                  {counts[item.value]}
                </Badge>
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </div>

        <div className="background-work-list">
          <ScrollArea className="h-full">
            <div className="background-work-list-inner min-h-full">
              {query.isError && (
                <QueryError
                  error={query.error}
                  hasData={Boolean(query.data)}
                  onRetry={() => void query.refetch()}
                />
              )}

              {!query.data && query.isPending ? (
                <div
                  className="flex min-h-64 flex-col items-center justify-center gap-2 text-sm text-muted-foreground"
                  role="status"
                >
                  <span className="text-signal">
                    <Spinner aria-hidden="true" className="size-5" />
                  </span>
                  Loading background work…
                </div>
              ) : !query.data && query.isError ? (
                <Empty className="min-h-64" variant="plain">
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <AlertCircle aria-hidden="true" />
                    </EmptyMedia>
                    <EmptyTitle>Background work could not load</EmptyTitle>
                    <EmptyDescription>
                      Check the connection and try again.
                    </EmptyDescription>
                  </EmptyHeader>
                  <Button
                    onClick={() => void query.refetch()}
                    type="button"
                    variant="outline"
                  >
                    Retry
                  </Button>
                </Empty>
              ) : items.length === 0 ? (
                <Empty className="min-h-64" variant="plain">
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <Activity aria-hidden="true" />
                    </EmptyMedia>
                    <EmptyTitle>No background work yet</EmptyTitle>
                    <EmptyDescription>
                      Background sessions and delegated work will appear here.
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              ) : (
                <>
                  {visibleRuns.length === 0 ? (
                    <Empty className="min-h-64" variant="plain">
                      <EmptyHeader>
                        <EmptyMedia variant="icon">
                          <Activity aria-hidden="true" />
                        </EmptyMedia>
                        <EmptyTitle>No matching background work</EmptyTitle>
                        <EmptyDescription>
                          There are no runs in this filter right now.
                        </EmptyDescription>
                      </EmptyHeader>
                      <Button
                        onClick={() => setFilter("all")}
                        type="button"
                        variant="outline"
                      >
                        Clear filter
                      </Button>
                    </Empty>
                  ) : null}
                  <div
                    aria-hidden={visibleRuns.length === 0 || undefined}
                    className={visibleRuns.length === 0 ? "hidden" : undefined}
                  >
                    <RunList allRuns={items} runs={visibleRuns} />
                  </div>
                </>
              )}
            </div>
          </ScrollArea>
        </div>

        <DialogFooter className="mx-0 mb-0">
          <p className="text-xs text-muted-foreground">
            Updates every 5 seconds
            {items.length >= 100 ? " · Showing the latest 100 runs" : ""}
          </p>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function QueryError({
  error,
  hasData,
  onRetry,
}: {
  error: unknown;
  hasData: boolean;
  onRetry: () => void;
}) {
  if (!hasData) return null;
  return (
    <div className="flex items-center gap-2 py-3">
      <Alert
        appearance="inline"
        className="min-w-0 flex-1"
        variant="destructive"
      >
        <AlertCircle aria-hidden="true" />
        <AlertDescription>
          Could not refresh background work. {messageOf(error)}
        </AlertDescription>
      </Alert>
      <Button onClick={onRetry} size="sm" type="button" variant="outline">
        Retry
      </Button>
    </div>
  );
}

function RunList({
  runs,
  allRuns,
}: {
  runs: RunSnapshot[];
  allRuns: RunSnapshot[];
}) {
  const [expandedRuns, setExpandedRuns] = useState<string[]>(() =>
    runs.length > 0 ? [runs[0]!.id] : [],
  );

  return (
    <Accordion
      multiple={false}
      onValueChange={setExpandedRuns}
      value={expandedRuns}
    >
      {runs.map((run) => (
        <RunRow allRuns={allRuns} key={run.id} run={run} />
      ))}
    </Accordion>
  );
}

function RunRow({
  run,
  allRuns,
}: {
  run: RunSnapshot;
  allRuns: RunSnapshot[];
}) {
  const children = getChildRuns(run, allRuns);
  const source = sourceLabel(run.source);
  const updated = formatTimestamp(run.updatedAt);

  return (
    <AccordionItem data-state={run.state} value={run.id}>
      <AccordionTrigger className="items-center">
        <span
          aria-hidden="true"
          className="background-work-state"
          data-state={run.state}
        >
          <StateIcon state={run.state} />
        </span>
        <span className="background-work-run-info min-w-0 flex-1">
          <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
            <span className="min-w-0 flex-1 truncate font-medium">
              {run.title.trim() || "Untitled background task"}
            </span>
            <Badge
              className="shrink-0"
              data-state={run.state}
              variant={
                run.state === "failed"
                  ? "destructive"
                  : run.state === "blocked" ||
                      run.state === "awaiting_input" ||
                      run.state === "awaiting_approval"
                    ? "attention"
                    : "outline"
              }
            >
              {stateLabel(run.state)}
            </Badge>
          </span>
          <span className="background-work-run-meta mt-1 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-muted-foreground">
            <span className="truncate">{source}</span>
            <span aria-hidden="true">·</span>
            <time
              dateTime={isValidDate(run.updatedAt) ? run.updatedAt : undefined}
            >
              Updated {updated}
            </time>
          </span>
        </span>
      </AccordionTrigger>
      <AccordionContent>
        <div className="background-work-details">
          <RunStatus run={run} />
          {run.error ? (
            <Alert appearance="inline" variant="destructive">
              <AlertCircle aria-hidden="true" />
              <AlertDescription>{run.error}</AlertDescription>
            </Alert>
          ) : null}
          <RunSection title="Request">
            {run.inputText ? (
              <MarkdownContent content={run.inputText} />
            ) : (
              <p className="text-sm text-muted-foreground">
                No request text recorded.
              </p>
            )}
          </RunSection>
          <RunSection title="Result">
            {run.outputText ? (
              <MarkdownContent content={run.outputText} />
            ) : (
              <p className="text-sm text-muted-foreground">
                {activeStates.has(run.state)
                  ? "Results will appear here when this task finishes."
                  : "No result text recorded."}
              </p>
            )}
          </RunSection>
          <RunSection title="Run details">
            <dl className="background-work-metadata">
              <Metadata
                label={run.startedAt ? "Started" : "Created"}
                value={run.startedAt ?? run.createdAt}
                exactTime
              />
              {run.completedAt ? (
                <Metadata label="Completed" value={run.completedAt} exactTime />
              ) : null}
              {run.parentTitle ? (
                <Metadata label="Related action" value={run.parentTitle} />
              ) : null}
            </dl>
          </RunSection>
          {children.length > 0 ? (
            <RunSection title={`Child runs (${children.length})`}>
              <ul className="flex flex-col divide-y divide-hair">
                {children.map((child) => (
                  <li
                    className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 py-2 text-sm"
                    key={child.id}
                  >
                    <span className="min-w-0 flex-1 truncate">
                      {child.title.trim() || "Untitled background task"}
                    </span>
                    <Badge data-state={child.state} variant="outline">
                      {stateLabel(child.state)}
                    </Badge>
                    <time
                      className="text-xs text-muted-foreground"
                      dateTime={
                        isValidDate(child.updatedAt)
                          ? child.updatedAt
                          : undefined
                      }
                    >
                      Updated {formatTimestamp(child.updatedAt)}
                    </time>
                  </li>
                ))}
              </ul>
            </RunSection>
          ) : null}
        </div>
      </AccordionContent>
    </AccordionItem>
  );
}

function RunStatus({ run }: { run: RunSnapshot }) {
  const waiting =
    run.state === "awaiting_approval"
      ? "Waiting for approval"
      : run.state === "awaiting_input"
        ? "Waiting for input"
        : run.state === "blocked"
          ? "This task is blocked."
          : null;
  const hasDetails =
    waiting !== null ||
    (run.state === "queued" && run.queuePosition !== null) ||
    run.abortRequested;
  if (!hasDetails) return null;

  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
      {waiting ? <span>{waiting}</span> : null}
      {run.state === "queued" && run.queuePosition !== null ? (
        <span>Queue position: {run.queuePosition}</span>
      ) : null}
      {run.abortRequested ? (
        <span className="text-muted-foreground">Stop requested</span>
      ) : null}
    </div>
  );
}

function RunSection({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="background-work-section min-w-0">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

function Metadata({
  label,
  value,
  exactTime = false,
}: {
  label: string;
  value: string;
  exactTime?: boolean;
}) {
  if (!value) return null;
  const validDate = exactTime && isValidDate(value);
  return (
    <div className="min-w-0">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 break-words">
        {exactTime ? (
          <time
            title={validDate ? value : undefined}
            dateTime={validDate ? value : undefined}
          >
            {formatTimestamp(value, true)}
          </time>
        ) : (
          value
        )}
      </dd>
    </div>
  );
}

function StateIcon({ state }: { state: string }) {
  const className = "size-4";
  switch (state) {
    case "queued":
      return <Clock3 aria-hidden="true" className={className} />;
    case "running":
      return (
        <LoaderCircle
          aria-hidden="true"
          className={`${className} animate-spin motion-reduce:animate-none`}
        />
      );
    case "awaiting_approval":
      return <ShieldAlert aria-hidden="true" className={className} />;
    case "awaiting_input":
      return <CircleHelp aria-hidden="true" className={className} />;
    case "blocked":
    case "failed":
      return <AlertCircle aria-hidden="true" className={className} />;
    case "completed":
      return <CheckCircle2 aria-hidden="true" className={className} />;
    case "aborted":
      return <OctagonX aria-hidden="true" className={className} />;
    default:
      return <CircleDashed aria-hidden="true" className={className} />;
  }
}

function getCounts(runs: RunSnapshot[]): Record<Filter, number> {
  return {
    all: runs.length,
    active: runs.filter((run) => activeStates.has(run.state)).length,
    attention: runs.filter((run) => isNeedsAttention(run.state)).length,
    finished: runs.filter((run) => finishedStates.has(run.state)).length,
  };
}

function matchesFilter(run: RunSnapshot, filter: Filter): boolean {
  switch (filter) {
    case "active":
      return activeStates.has(run.state);
    case "attention":
      return isNeedsAttention(run.state);
    case "finished":
      return finishedStates.has(run.state);
    default:
      return true;
  }
}

function isNeedsAttention(state: string): boolean {
  return attentionStates.has(state) || !knownStates.has(state);
}

function sortRuns(runs: RunSnapshot[]): RunSnapshot[] {
  return [...runs].sort((left, right) => {
    const groupDifference = runGroup(left.state) - runGroup(right.state);
    if (groupDifference !== 0) return groupDifference;
    const createdDifference =
      timestamp(right.createdAt) - timestamp(left.createdAt);
    if (createdDifference !== 0) return createdDifference;
    return timestamp(right.updatedAt) - timestamp(left.updatedAt);
  });
}

function runGroup(state: string): number {
  if (activeStates.has(state)) return 0;
  if (finishedStates.has(state)) return 2;
  return 1;
}

function getChildRuns(run: RunSnapshot, allRuns: RunSnapshot[]) {
  return allRuns
    .filter(
      (candidate) =>
        candidate.id !== run.id &&
        (candidate.parentRunId
          ? candidate.parentRunId === run.id
          : Boolean(
              run.sessionId && candidate.parentSessionId === run.sessionId,
            )),
    )
    .sort(
      (left, right) => timestamp(right.createdAt) - timestamp(left.createdAt),
    );
}

function sourceLabel(source: string | null): string {
  if (source === "ui_action") return "Workspace action";
  if (source?.startsWith("tool:")) return "Delegated work";
  return "Background action";
}

function stateLabel(state: string): string {
  switch (state) {
    case "queued":
      return "Queued";
    case "running":
      return "Running";
    case "awaiting_approval":
      return "Needs approval";
    case "awaiting_input":
      return "Needs input";
    case "blocked":
      return "Blocked";
    case "completed":
      return "Completed";
    case "failed":
      return "Failed";
    case "aborted":
      return "Aborted";
    default:
      return (
        state
          .split("_")
          .filter(Boolean)
          .map((part) => part[0]!.toUpperCase() + part.slice(1))
          .join(" ") || "Unknown state"
      );
  }
}

function timestamp(value: string): number {
  const parsed = Date.parse(value);
  return Number.isNaN(parsed) ? 0 : parsed;
}

function isValidDate(value: string): boolean {
  return !Number.isNaN(Date.parse(value));
}

function formatTimestamp(value: string, withSeconds = false): string {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return "time unavailable";
  return new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    ...(withSeconds ? { second: "2-digit" as const } : {}),
  }).format(parsed);
}
