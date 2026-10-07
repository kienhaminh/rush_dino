import { useEffect, useMemo, useRef, useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import {
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { agentsApi, agentKeys, type Agent } from "../agents/api";
import { messageOf } from "../../lib/http";
import { teamActivityApi, type MessageState } from "./api";

const states: Record<MessageState, string> = {
  pending: "Queued",
  processing: "Processing",
  processed: "Processed",
  failed: "Failed",
};
function Status({ state }: { state: MessageState }) {
  return (
    <Badge
      variant={
        state === "failed"
          ? "destructive"
          : state === "processing"
            ? "default"
            : "secondary"
      }
    >
      {states[state]}
    </Badge>
  );
}
function timestamp(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

export function TeamActivityPage() {
  const [agent, setAgent] = useState("");
  const [state, setState] = useState("");
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  return (
    <main className="flex min-h-0 flex-1 flex-col overflow-y-auto p-4 md:p-6">
      <div className="mb-5 flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold">Team Activity</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            Follow messages, handoffs and replies between your agents.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <NativeSelect
            className="max-w-full"
            aria-label="Filter by agent"
            value={agent}
            onChange={(e) => setAgent(e.target.value)}
          >
            <NativeSelectOption value="">All agents</NativeSelectOption>
            {agent &&
              agent !== "main" &&
              !agents.data?.items.some((a) => a.id === agent) && (
                <NativeSelectOption value={agent}>{agent}</NativeSelectOption>
              )}
            {!agents.data?.items.some((a) => a.id === "main") && (
              <NativeSelectOption value="main">Dino</NativeSelectOption>
            )}
            {agents.data?.items.map((a) => (
              <NativeSelectOption key={a.id} value={a.id}>
                {a.emoji} {a.name}
              </NativeSelectOption>
            ))}
          </NativeSelect>
          <NativeSelect
            className="max-w-full"
            aria-label="Filter by message status"
            value={state}
            onChange={(e) => setState(e.target.value)}
          >
            <NativeSelectOption value="">All statuses</NativeSelectOption>
            {Object.entries(states).map(([id, label]) => (
              <NativeSelectOption key={id} value={id}>
                {label}
              </NativeSelectOption>
            ))}
          </NativeSelect>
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
    </main>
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
  const [allFlows, setAllFlows] = useState(false);
  const detailPanel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (selected && window.matchMedia("(max-width: 1023px)").matches) {
      detailPanel.current?.scrollIntoView({
        behavior: "smooth",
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
  const flows = useMemo(() => {
    const pairs = new Map<
      string,
      { from: string; to: string; count: number; working: number }
    >();
    for (const m of messages) {
      const key = JSON.stringify([m.from_agent, m.to_agent]);
      const pair = pairs.get(key) ?? {
        from: m.from_agent,
        to: m.to_agent,
        count: 0,
        working: 0,
      };
      pair.count++;
      if (m.state === "pending" || m.state === "processing") pair.working++;
      pairs.set(key, pair);
    }
    return [...pairs.values()].sort(
      (a, b) => b.working - a.working || b.count - a.count,
    );
  }, [messages]);
  return (
    <>
      <div className="mb-4 flex items-center justify-between gap-2 text-xs text-muted-foreground">
        <span>
          {messages.length} loaded exchanges ·{" "}
          {feed.isError
            ? "Updates unavailable"
            : feed.data
              ? "Updates every 5s"
              : "Loading…"}
        </span>
        <Button
          variant="ghost"
          size="sm"
          aria-label="Refresh team activity"
          disabled={feed.isFetching}
          onClick={() => void feed.refetch()}
        >
          <QuietIcon name="refresh" /> Refresh
        </Button>
      </div>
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
          <>
            <section aria-label="Communication flows" className="mb-5">
              <h2 className="mb-2 text-sm font-medium">
                Communication flows{" "}
                <span className="font-normal text-muted-foreground">
                  · loaded messages
                </span>
              </h2>
              <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">
                {(allFlows ? flows : flows.slice(0, 6)).map((flow) => (
                  <div
                    key={JSON.stringify([flow.from, flow.to])}
                    className="rounded-xl border bg-card p-3"
                  >
                    <div className="flex min-w-0 items-center gap-2 text-sm font-medium">
                      <button
                        className="min-w-0 truncate text-left hover:underline"
                        title={flow.from}
                        onClick={() => setAgent(flow.from)}
                      >
                        {name(flow.from)}
                      </button>
                      <span
                        aria-label="sends to"
                        className="text-muted-foreground"
                      >
                        →
                      </span>
                      <button
                        className="min-w-0 truncate text-left hover:underline"
                        title={flow.to}
                        onClick={() => setAgent(flow.to)}
                      >
                        {name(flow.to)}
                      </button>
                    </div>
                    <p className="mt-2 text-xs text-muted-foreground">
                      {flow.count} {flow.count === 1 ? "message" : "messages"}
                      {flow.working
                        ? ` · ${flow.working} queued / processing`
                        : ""}
                    </p>
                  </div>
                ))}
              </div>
              {flows.length > 6 && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="mt-2"
                  onClick={() => setAllFlows(!allFlows)}
                >
                  {allFlows
                    ? "Show fewer flows"
                    : `Show all ${flows.length} flows`}
                </Button>
              )}
            </section>
            <div className="grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
              <section aria-label="Agent messages" className="min-w-0">
                <h2 className="mb-2 text-sm font-medium">
                  Messages{" "}
                  <span className="font-normal text-muted-foreground">
                    · newest first
                  </span>
                </h2>
                <div className="flex flex-col gap-2">
                  {messages.map((m) => (
                    <button
                      key={m.id}
                      aria-pressed={selected === m.id}
                      onClick={() => setSelected(m.id)}
                      className={`min-w-0 rounded-xl border p-4 text-left transition-colors hover:bg-muted/50 focus-visible:outline-ring ${selected === m.id ? "border-primary bg-primary/5" : "bg-card"}`}
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="min-w-0 break-words text-sm font-medium">
                          {name(m.from_agent)}{" "}
                          <span className="text-muted-foreground">→</span>{" "}
                          {name(m.to_agent)}
                        </span>
                        <Status state={m.state} />
                      </div>
                      <p className="mt-2 line-clamp-3 whitespace-pre-wrap break-words text-sm">
                        {m.content}
                      </p>
                      <div className="mt-3 flex flex-wrap gap-2 text-xs text-muted-foreground">
                        <time dateTime={m.created_at}>
                          {timestamp(m.created_at)}
                        </time>
                        {m.reply_to_message_id && <span>↳ Reply</span>}
                      </div>
                      {m.failure_reason && (
                        <p className="mt-2 line-clamp-2 break-words text-xs text-destructive">
                          {m.failure_reason}
                        </p>
                      )}
                    </button>
                  ))}
                </div>
                {feed.hasNextPage && (
                  <Button
                    className="mt-3 w-full"
                    variant="outline"
                    disabled={feed.isFetching}
                    onClick={() => void feed.fetchNextPage()}
                  >
                    {feed.isFetchingNextPage
                      ? "Loading…"
                      : "Load older messages"}
                  </Button>
                )}
              </section>
              <aside
                aria-label="Exchange details"
                ref={detailPanel}
                tabIndex={-1}
                className="min-w-0 rounded-xl border bg-card p-4 lg:sticky lg:top-0"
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
                  <div className="py-12 text-center">
                    <QuietIcon
                      name="trace"
                      className="mx-auto mb-3 text-muted-foreground"
                      size={24}
                    />
                    <h2 className="text-sm font-medium">Select an exchange</h2>
                    <p className="mt-2 text-sm text-muted-foreground">
                      Read its full message, processing status and replies.
                    </p>
                  </div>
                )}
              </aside>
            </div>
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
        to={`/agents/${encodeURIComponent(id)}`}
      >
        {name(id)}
      </Link>
    ) : (
      <span className="font-medium break-all">{name(id)}</span>
    );
  return (
    <>
      <div className="mb-4 flex items-center justify-between gap-2">
        <h2 className="text-sm font-semibold">Exchange details</h2>
        <Button
          aria-label="Close exchange details"
          variant="ghost"
          size="icon-sm"
          onClick={close}
        >
          <QuietIcon name="close" />
        </Button>
      </div>
      {detail.isError && message && (
        <p role="alert" className="mb-3 text-xs text-destructive">
          Updates unavailable.{" "}
          <Button
            size="xs"
            variant="ghost"
            onClick={() => void detail.refetch()}
          >
            Retry
          </Button>
        </p>
      )}
      <AsyncContent
        pending={detail.isPending}
        error={!message ? detail.error : null}
        retry={() => detail.refetch()}
      >
        {message && (
          <>
            <div className="flex flex-wrap items-center gap-2 text-sm">
              {party(message.from_agent)}
              <span className="text-muted-foreground">→</span>
              {party(message.to_agent)}
              <Status state={message.state} />
            </div>
            <p className="mt-2 text-xs text-muted-foreground">
              <time dateTime={message.created_at}>
                {timestamp(message.created_at)}
              </time>
            </p>
            {message.reply_to_message_id && (
              <Button
                className="mt-3"
                variant="outline"
                size="sm"
                onClick={() => select(message.reply_to_message_id!)}
              >
                View original message
              </Button>
            )}
            <p className="my-4 whitespace-pre-wrap break-words text-sm">
              {message.content}
            </p>
            {message.failure_reason && (
              <div
                role="alert"
                className="mb-4 rounded-lg bg-destructive/10 p-3 text-sm text-destructive"
              >
                {message.failure_reason}
              </div>
            )}
            <p className="mb-4 text-xs text-muted-foreground">
              Processed means the receiving agent finished handling this
              message.
            </p>
            <h3 className="border-t pt-4 text-sm font-medium">Replies</h3>
            {!detail.data?.replies.length && (
              <p className="mt-2 text-sm text-muted-foreground">
                No replies yet.
              </p>
            )}
            <div className="mt-3 flex flex-col gap-3">
              {detail.data?.replies.map((reply) => (
                <div key={reply.id} className="rounded-lg bg-muted/50 p-3">
                  <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
                    <span>
                      {name(reply.from_agent)} → {name(reply.to_agent)}
                    </span>
                    <Status state={reply.state} />
                  </div>
                  <p className="mt-2 whitespace-pre-wrap break-words text-sm">
                    {reply.content}
                  </p>
                  <p className="mt-2 text-xs text-muted-foreground">
                    {timestamp(reply.created_at)}
                  </p>
                  <Button
                    variant="ghost"
                    size="xs"
                    className="mt-2"
                    onClick={() => select(reply.id)}
                  >
                    Open exchange
                  </Button>
                </div>
              ))}
            </div>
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
