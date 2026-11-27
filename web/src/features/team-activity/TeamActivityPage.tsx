import { useMemo, useState, type ReactNode } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Link, useSearchParams } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Toggle } from "@/components/ui/toggle";
import { ScrollArea } from "@/components/ui/scroll-area";
import { StatusDot } from "@/components/ui/status-dot";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { agentsApi, agentKeys, type Agent } from "../agents/api";
import { messageOf } from "../../lib/http";
import { teamActivityApi, type MessageState } from "./api";
import {
  exactTime,
  messageStatus,
  relativeTime,
  sequenceLayout,
  sinceFor,
  timeRanges,
} from "./teamActivity";
import { TeamSequence } from "./TeamSequence";

function Status({ state }: { state: MessageState }) {
  const status = messageStatus[state];
  return (
    <Badge
      variant={status.badge}
      title={
        state === "processed"
          ? "The receiving agent finished handling this message."
          : undefined
      }
    >
      {status.label}
    </Badge>
  );
}
function When({ value }: { value: string }) {
  return (
    <time dateTime={value} title={relativeTime(value)}>
      {exactTime(value)}
    </time>
  );
}

const kindOptions = [
  { value: "", label: "All types" },
  { value: "request", label: "Requests" },
  { value: "handoff", label: "Handoffs" },
  { value: "deliverable", label: "Deliverables" },
  { value: "question", label: "Questions" },
  { value: "review_request", label: "Reviews" },
  { value: "blocker", label: "Blockers" },
];

function localDateIso(offsetDays = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function TeamActivityPage() {
  const [searchParams, setSearchParams] = useSearchParams();
  const [agent, setAgent] = useState(() => searchParams.get("agent") ?? "");
  const [state, setState] = useState("");
  const [range, setRange] = useState("");
  const [date, setDate] = useState("");
  const [kind, setKind] = useState("");
  const updateAgent = (next: string) => {
    setAgent(next);
    const params = new URLSearchParams(searchParams);
    if (next) params.set("agent", next);
    else params.delete("agent");
    setSearchParams(params, { replace: true });
  };
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const agentOptions = [
    { value: "", label: "All agents" },
    ...(agent &&
    agent !== "main" &&
    !agents.data?.items.some((a) => a.id === agent)
      ? [{ value: agent, label: agent }]
      : []),
    ...(!agents.data?.items.some((a) => a.id === "main")
      ? [{ value: "main", label: "Dino" }]
      : []),
    ...(agents.data?.items.map((a) => ({ value: a.id, label: a.name })) ?? []),
  ];
  const statusOptions = [
    { value: "", label: "All statuses" },
    ...Object.entries(messageStatus).map(([value, { label }]) => ({
      value,
      label,
    })),
  ];
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        className: "page",
        "aria-label": "Team Activity",
        role: "region",
      }}
    >
      {agents.isError && (
        <p role="alert" className="mb-3 text-xs text-muted-foreground">
          Agent names unavailable; saved agent IDs are shown.{" "}
          <Button
            variant="ghost"
            size="xs"
            onClick={() => void agents.refetch()}
          >
            Retry names
          </Button>
        </p>
      )}
      <ActivityFeed
        key={`${agent}:${state}:${range}:${date}:${kind}`}
        agent={agent}
        state={state}
        range={range}
        date={date}
        kind={kind}
        agents={agents.data?.items ?? []}
        setAgent={updateAgent}
        filters={
          <>
            <Select
              items={agentOptions}
              value={agent}
              onValueChange={(value) => updateAgent(value ?? "")}
            >
              <SelectTrigger
                size="sm"
                aria-label="Filter by agent"
                className="w-36"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end" alignItemWithTrigger={false}>
                <SelectGroup>
                  {agentOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            <Select
              items={kindOptions}
              value={kind}
              onValueChange={(value) => setKind(value ?? "")}
            >
              <SelectTrigger
                size="sm"
                aria-label="Filter by message type"
                className="w-32"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end" alignItemWithTrigger={false}>
                <SelectGroup>
                  {kindOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            <div className="team-day" role="group" aria-label="Day">
              <Toggle
                size="sm"
                variant="outline"
                pressed={date === localDateIso(0)}
                onPressedChange={() => {
                  // A day replaces the time range, as typing a date does.
                  setRange("");
                  setDate((cur) =>
                    cur === localDateIso(0) ? "" : localDateIso(0),
                  );
                }}
              >
                Today
              </Toggle>
              <Toggle
                size="sm"
                variant="outline"
                pressed={date === localDateIso(-1)}
                onPressedChange={() => {
                  // A day replaces the time range, as typing a date does.
                  setRange("");
                  setDate((cur) =>
                    cur === localDateIso(-1) ? "" : localDateIso(-1),
                  );
                }}
              >
                Yesterday
              </Toggle>
              <Input
                type="date"
                density="compact"
                aria-label="Filter by day"
                className="w-34"
                value={date}
                onChange={(event) => {
                  setDate(event.target.value);
                  if (event.target.value) setRange("");
                }}
              />
              {date ? (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-label="Clear day filter"
                  onClick={() => setDate("")}
                >
                  Clear
                </Button>
              ) : null}
            </div>
            <Select
              items={timeRanges}
              value={range}
              onValueChange={(value) => {
                const next = value ?? "";
                setRange(next);
                if (next) setDate("");
              }}
            >
              <SelectTrigger
                size="sm"
                aria-label="Filter by time"
                className="w-32"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end" alignItemWithTrigger={false}>
                <SelectGroup>
                  {timeRanges.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            <Select
              items={statusOptions}
              value={state}
              onValueChange={(value) => setState(value ?? "")}
            >
              <SelectTrigger
                size="sm"
                aria-label="Filter by message status"
                className="w-32"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end" alignItemWithTrigger={false}>
                <SelectGroup>
                  {statusOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </>
        }
      />
    </ScrollArea>
  );
}

function ActivityFeed({
  agent,
  state,
  range,
  date,
  kind,
  agents,
  setAgent,
  filters,
}: {
  agent: string;
  state: string;
  /** A `timeRanges` value; the window slides forward on each refresh. */
  range: string;
  date: string;
  kind: string;
  agents: Agent[];
  setAgent: (id: string) => void;
  /** The agent and status filters, at the end of the summary row. */
  filters: ReactNode;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const feed = useInfiniteQuery({
    queryKey: ["team-activity", "list", agent, state, range, date, kind],
    queryFn: ({ pageParam, signal }) =>
      teamActivityApi.list(
        agent,
        state,
        pageParam,
        date ? null : sinceFor(range),
        signal,
        {
          date: date || undefined,
          tzOffsetMins: date ? new Date().getTimezoneOffset() : undefined,
          kind: kind || undefined,
        },
      ),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.nextCursor ?? undefined,
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  const messages = useMemo(
    () =>
      Array.from(
        new Map(
          feed.data?.pages.flatMap((p) => p.items).map((m) => [m.id, m]),
        ).values(),
      ),
    [feed.data],
  );
  const agentMap = useMemo(
    () => new Map(agents.map((a) => [a.id, a])),
    [agents],
  );
  const name = (id: string) =>
    id === "main"
      ? "Dino"
      : id === "operator"
        ? "You"
        : (agentMap.get(id)?.name ?? id);
  const roster = useMemo(() => agents.map((a) => a.id), [agents]);
  const { lanes, rows } = useMemo(
    () => sequenceLayout(messages, roster, agent),
    [messages, roster, agent],
  );
  return (
    <>
      {feed.isError && feed.data && (
        <div
          role="alert"
          className="mb-4 flex flex-wrap items-center gap-2 text-sm"
        >
          Showing saved results. {messageOf(feed.error)}{" "}
          <Button variant="ghost" size="sm" onClick={() => void feed.refetch()}>
            Retry
          </Button>
        </div>
      )}
      <div className="team-toolbar">
        <div className="team-toolbar-row">
          <span className="team-count" aria-live="polite">
            {feed.data && (
              <>
                <StatusDot
                  size="sm"
                  status={feed.isError ? "failed" : "done"}
                  title={feed.isError ? "Updates unavailable" : "Live"}
                />
                {messages.length} messages
                {feed.isError && <span> · updates unavailable</span>}
              </>
            )}
          </span>
          <div className="team-filters">{filters}</div>
          <Button
            className="[grid-area:refresh]"
            variant="ghost"
            size="icon-sm"
            aria-label="Refresh team activity"
            title="Refresh"
            disabled={feed.isFetching}
            onClick={() => void feed.refetch()}
          >
            <QuietIcon name="refresh" />
          </Button>
        </div>
      </div>
      <AsyncContent
        pending={feed.isPending}
        error={!feed.data ? feed.error : null}
        retry={() => feed.refetch()}
      >
        {messages.length === 0 ? (
          <EmptyState
            title={
              agent || state || range || date || kind
                ? "No matching exchanges"
                : "No agent exchanges yet"
            }
            description="Messages appear here when agents assign work, hand off tasks or reply to each other."
          />
        ) : (
          <>
            <TeamSequence
              lanes={lanes}
              rows={rows}
              name={name}
              known={new Set(roster)}
              selectedAgent={agent}
              selectAgent={setAgent}
              selected={selected}
              select={(id) => setSelected(selected === id ? null : id)}
              detail={
                selected && (
                  <ExchangeDetails
                    id={selected}
                    name={name}
                    agents={agentMap}
                    select={setSelected}
                    close={() => setSelected(null)}
                  />
                )
              }
              older={
                feed.hasNextPage
                  ? {
                      loading: feed.isFetchingNextPage,
                      load: () => void feed.fetchNextPage(),
                    }
                  : undefined
              }
            />
            <p className="team-legend" aria-label="Legend">
              <span>
                <i className="team-key" /> Message
              </span>
              <span>
                <i className="team-key is-reply" /> Reply
              </span>
              <span>
                <StatusDot size="sm" status="running" /> Processing
              </span>
              <span>
                <i className="team-dot-queued" /> Queued
              </span>
              <span>
                <StatusDot size="sm" status="failed" /> Failed
              </span>
            </p>
          </>
        )}
      </AsyncContent>
    </>
  );
}

function ExchangeDetails({
  id,
  name,
  agents,
  select,
  close,
}: {
  id: string;
  name: (id: string) => string;
  agents: Map<string, Agent>;
  select: (id: string) => void;
  close: () => void;
}) {
  const detail = useQuery({
    queryKey: ["team-activity", "message", id],
    queryFn: ({ signal }) => teamActivityApi.detail(id, signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  const message = detail.data?.message;
  const party = (id: string) =>
    id === "main" ? (
      <Link className="font-medium hover:underline" to="/chat">
        Dino
      </Link>
    ) : agents.has(id) ? (
      <Link
        className="font-medium hover:underline"
        to={`/chat/${encodeURIComponent(id)}`}
      >
        {name(id)}
      </Link>
    ) : (
      <span className="font-medium break-all">{name(id)}</span>
    );
  return (
    <>
      <AsyncContent
        pending={detail.isPending}
        error={!message ? detail.error : null}
        retry={() => detail.refetch()}
      >
        {message && (
          <>
            <div className="team-detail-head">
              <h2>
                {party(message.from_agent)}
                <span className="text-muted-foreground">→</span>
                {party(message.to_agent)}
              </h2>
              <Status state={message.state} />
              <Button
                aria-label="Close exchange details"
                variant="ghost"
                size="icon-sm"
                className="ml-auto"
                onClick={close}
              >
                <QuietIcon name="close" />
              </Button>
            </div>
            <p className="team-detail-meta">
              <When value={message.created_at} />
              {message.reply_to_message_id && (
                <>
                  {" · "}
                  <button
                    className="team-detail-link"
                    onClick={() => select(message.reply_to_message_id!)}
                  >
                    Reply to an earlier message
                  </button>
                </>
              )}
              {detail.isError && (
                <>
                  {" · "}
                  <span role="alert">Updates unavailable</span>{" "}
                  <button
                    className="team-detail-link"
                    onClick={() => void detail.refetch()}
                  >
                    Retry
                  </button>
                </>
              )}
            </p>
            <p className="team-detail-body">{message.content}</p>
            {message.failure_reason && (
              <div role="alert" className="team-detail-failure">
                {message.failure_reason}
              </div>
            )}
            <h3 className="team-detail-replies-title">
              Replies
              <span>{detail.data?.replies.length ?? 0}</span>
            </h3>
            {!detail.data?.replies.length ? (
              <p className="text-xs text-muted-foreground">No replies yet.</p>
            ) : (
              <div className="team-replies">
                {detail.data.replies.map((reply) => (
                  <button
                    key={reply.id}
                    className="team-reply"
                    aria-label={`Open reply from ${name(reply.from_agent)}`}
                    onClick={() => select(reply.id)}
                  >
                    <span className="team-exchange-head">
                      <span className="team-exchange-parties">
                        {name(reply.from_agent)}
                      </span>
                      {reply.state !== "processed" && (
                        <Status state={reply.state} />
                      )}
                      <span className="team-exchange-time">
                        <When value={reply.created_at} />
                      </span>
                    </span>
                    <span className="team-reply-body">{reply.content}</span>
                  </button>
                ))}
              </div>
            )}
            {detail.data?.repliesTruncated && (
              <p className="mt-3 text-xs text-muted-foreground">
                Showing the first 100 direct replies. Additional replies remain
                available in the message list.
              </p>
            )}
          </>
        )}
      </AsyncContent>
    </>
  );
}
