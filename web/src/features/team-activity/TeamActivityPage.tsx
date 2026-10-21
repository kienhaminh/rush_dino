import { useEffect, useMemo, useRef, useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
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
import { CornerDownRightIcon } from "lucide-react";
import { teamActivityApi, type MessageState, type TeamMessage } from "./api";
import {
  fullTime,
  messageStatus,
  relativeTime,
  teamFlows,
} from "./teamActivity";
import { TeamNetwork } from "./TeamNetwork";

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
    <time dateTime={value} title={fullTime(value)}>
      {relativeTime(value)}
    </time>
  );
}

export function TeamActivityPage() {
  const [agent, setAgent] = useState("");
  const [state, setState] = useState("");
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
      <div className="page-heading">
        <div>
          <h1>Team Activity</h1>
          <p>Follow messages, handoffs and replies between your agents.</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Select
            items={agentOptions}
            value={agent}
            onValueChange={(value) => setAgent(value ?? "")}
          >
            <SelectTrigger
              size="sm"
              aria-label="Filter by agent"
              className="w-36 max-w-full text-xs"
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
            items={statusOptions}
            value={state}
            onValueChange={(value) => setState(value ?? "")}
          >
            <SelectTrigger
              size="sm"
              aria-label="Filter by message status"
              className="w-32 max-w-full text-xs"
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
        </div>
      </div>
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
        key={`${agent}:${state}`}
        agent={agent}
        state={state}
        agents={agents.data?.items ?? []}
        setAgent={setAgent}
      />
    </ScrollArea>
  );
}

function ActivityFeed({
  agent,
  state,
  agents,
  setAgent,
}: {
  agent: string;
  state: string;
  agents: Agent[];
  setAgent: (id: string) => void;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const detailPanel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (selected && window.matchMedia("(max-width: 1023px)").matches) {
      detailPanel.current?.scrollIntoView({
        behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches
          ? "auto"
          : "smooth",
        block: "start",
      });
      detailPanel.current?.focus({ preventScroll: true });
    }
  }, [selected]);
  const feed = useInfiniteQuery({
    queryKey: ["team-activity", "list", agent, state],
    queryFn: ({ pageParam, signal }) =>
      teamActivityApi.list(agent, state, pageParam, signal),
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
  const flows = useMemo(() => teamFlows(messages), [messages]);
  return (
    <>
      {feed.isError && feed.data && (
        <div role="alert" className="mb-4 rounded-lg border p-3 text-sm">
          Showing saved results. {messageOf(feed.error)}{" "}
          <Button variant="ghost" size="sm" onClick={() => void feed.refetch()}>
            Retry
          </Button>
        </div>
      )}
      <AsyncContent
        pending={feed.isPending}
        error={!feed.data ? feed.error : null}
        retry={() => feed.refetch()}
      >
        <TeamNetwork
          agents={agents}
          messages={messages}
          flows={flows}
          selectedAgent={agent}
          selectAgent={setAgent}
          selectExchange={setSelected}
        />
        <div className="team-section-heading">
          <h2>Exchanges</h2>
          <span>
            {messages.length} loaded ·{" "}
            {feed.isError ? "updates unavailable" : "live"}
          </span>
          <Button
            variant="ghost"
            size="icon-sm"
            className="ml-auto"
            aria-label="Refresh team activity"
            title="Refresh"
            disabled={feed.isFetching}
            onClick={() => void feed.refetch()}
          >
            <QuietIcon name="refresh" />
          </Button>
        </div>
        {messages.length === 0 ? (
          <EmptyState
            title={
              agent || state
                ? "No matching exchanges"
                : "No agent exchanges yet"
            }
            description="Messages appear here when agents assign work, hand off tasks or reply to each other."
          />
        ) : (
          <div className="grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
            <section aria-label="Agent messages" className="min-w-0">
              <div className="team-exchanges">
                {messages.map((m) => (
                  <ExchangeRow
                    key={m.id}
                    message={m}
                    name={name}
                    selected={selected === m.id}
                    select={() => setSelected(m.id)}
                  />
                ))}
              </div>
              {feed.hasNextPage && (
                <Button
                  className="mt-3 w-full"
                  variant="ghost"
                  size="sm"
                  disabled={feed.isFetching}
                  onClick={() => void feed.fetchNextPage()}
                >
                  {feed.isFetchingNextPage ? "Loading…" : "Load older messages"}
                </Button>
              )}
            </section>
            <aside
              aria-label="Exchange details"
              ref={detailPanel}
              tabIndex={-1}
              className="team-detail lg:sticky lg:top-0"
            >
              {selected ? (
                <ExchangeDetails
                  id={selected}
                  name={name}
                  agents={agentMap}
                  select={setSelected}
                  close={() => setSelected(null)}
                />
              ) : (
                <div className="team-detail-empty">
                  <QuietIcon name="trace" size={18} />
                  <p>Select an exchange to read it in full.</p>
                </div>
              )}
            </aside>
          </div>
        )}
      </AsyncContent>
    </>
  );
}

export function ExchangeRow({
  message: m,
  name,
  selected,
  select,
}: {
  message: TeamMessage;
  name: (id: string) => string;
  selected: boolean;
  select: () => void;
}) {
  return (
    <button aria-pressed={selected} onClick={select} className="team-exchange">
      <span className="team-exchange-head">
        <span className="team-exchange-parties">
          {m.reply_to_message_id && (
            <CornerDownRightIcon aria-label="Reply" className="size-3" />
          )}
          {name(m.from_agent)}
          <span className="text-muted-foreground">→</span>
          {name(m.to_agent)}
        </span>
        {m.state !== "processed" && <Status state={m.state} />}
        <span className="team-exchange-time">
          <When value={m.created_at} />
        </span>
      </span>
      <span className="team-exchange-body">{m.content}</span>
      {m.failure_reason && (
        <span className="team-exchange-failure">{m.failure_reason}</span>
      )}
    </button>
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
        to={`/agents/${encodeURIComponent(id)}`}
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
