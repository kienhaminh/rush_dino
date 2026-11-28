import { useMemo, useState, type ReactNode } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { StatusDot } from "@/components/ui/status-dot";
import { messageOf } from "@/lib/http";
import type { Agent } from "../agents/api";
import { teamActivityApi } from "./api";
import { ExchangeDetails } from "./ExchangeDetails";
import { sequenceLayout, sinceFor } from "./teamActivity";
import { TeamSequence } from "./TeamSequence";

export function ActivityFeed({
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
            <p
              className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-subtle-foreground"
              aria-label="Legend"
            >
              <span className="inline-flex items-center gap-1">
                <i className="team-key" /> Message
              </span>
              <span className="inline-flex items-center gap-1">
                <i className="team-key is-reply" /> Reply
              </span>
              <span className="inline-flex items-center gap-1">
                <StatusDot size="sm" status="running" /> Processing
              </span>
              <span className="inline-flex items-center gap-1">
                <i className="team-dot-queued" /> Queued
              </span>
              <span className="inline-flex items-center gap-1">
                <StatusDot size="sm" status="failed" /> Failed
              </span>
            </p>
          </>
        )}
      </AsyncContent>
    </>
  );
}
