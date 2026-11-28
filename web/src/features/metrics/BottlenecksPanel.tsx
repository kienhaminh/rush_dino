import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { MessageTraceButton } from "@/components/conversation/MessageTrace";
import {
  analysisApi,
  analysisKeys,
  type BottlenecksResponse,
} from "./analysis-api";
import { promptPartLabel, type AnalysisPanelProps } from "./analysisMeta";
import { compact, number, percent } from "./format";
import { QueryStatus } from "./QueryStatus";

type RankedSectionProps = {
  title: string;
  empty: boolean;
  children: ReactNode;
  note?: string;
};

function RankedSection({ title, empty, children, note }: RankedSectionProps) {
  return (
    <section className="min-w-0">
      <h3 className="mt-0 mb-2">{title}</h3>
      {note ? (
        <p className="metrics-muted mt-0 mb-1.5 text-xs">{note}</p>
      ) : null}
      {empty ? (
        <p className="metrics-muted border-t border-border py-3 text-sm">
          Nothing ranked in this range.
        </p>
      ) : (
        <div>{children}</div>
      )}
    </section>
  );
}

function RankedRow({
  title,
  detail,
  traceId,
}: {
  title: string;
  detail: string;
  traceId?: string | null;
}) {
  return (
    <div className="flex min-w-0 items-start gap-3 border-t border-border py-3">
      <div className="min-w-0 flex-1">
        <div className="break-words text-sm font-medium">{title}</div>
        <div className="metrics-muted mt-1 break-words text-xs">{detail}</div>
      </div>
      {traceId ? <MessageTraceButton traceId={traceId} /> : null}
    </div>
  );
}

function shortId(id: string) {
  return id.length > 14 ? `${id.slice(0, 12)}…` : id;
}

function BottlenecksContent({ data }: { data: BottlenecksResponse }) {
  return (
    <div className="flex min-w-0 flex-col gap-7">
      <RankedSection title="Prompt parts" empty={data.promptParts.length === 0}>
        {data.promptParts.map((item) => (
          <RankedRow
            key={`${item.part}/${item.within ?? ""}`}
            title={
              item.within
                ? `${promptPartLabel(item.part)} (in ${promptPartLabel(item.within)})`
                : promptPartLabel(item.part)
            }
            detail={`${compact(item.tokens)} tokens · ${percent(item.share)} of prompt`}
            traceId={item.traceIds[0]}
          />
        ))}
      </RankedSection>

      <RankedSection title="Tools" empty={data.tools.length === 0}>
        {data.tools.map((item) => (
          <RankedRow
            key={item.name}
            title={item.name}
            detail={`${number(item.calls)} calls · ${compact(item.resultTokens)} result tokens (mean ${compact(item.meanResultTokens)}) · ${compact(item.carriedTokens)} re-sent later`}
            traceId={item.traceIds[0]}
          />
        ))}
      </RankedSection>

      <RankedSection
        title="Skills"
        empty={data.skills.items.length === 0}
        note={data.skills.note}
      >
        {data.skills.items.map((item) => (
          <RankedRow
            key={item.name}
            title={item.name}
            detail={`Index entry ${number(item.indexEntryTokens)} tokens · ${compact(item.indexTokens)} index tokens across calls · ${number(item.reads)} reads, ${compact(item.readTokens)} tokens · mean turn ${number(item.meanTurnTokensWithRead)} with vs ${number(item.meanTurnTokensWithoutRead)} without`}
          />
        ))}
      </RankedSection>

      <RankedSection title="Cache breaks" empty={data.cacheBreaks.length === 0}>
        {data.cacheBreaks.map((item) => (
          <RankedRow
            key={`${item.conversationId}/${item.agentId ?? ""}`}
            title={`Conversation ${shortId(item.conversationId)}${item.agentId ? ` · ${item.agentId}` : ""}`}
            detail={`${number(item.breaks)} prefix changes · ${compact(item.cacheWriteTokensAfter)} cache-write tokens after`}
          />
        ))}
      </RankedSection>

      <RankedSection title="Loops" empty={data.loops.length === 0}>
        {data.loops.map((item) => (
          <RankedRow
            key={item.traceId}
            title={
              item.conversationId
                ? `Conversation ${shortId(item.conversationId)}`
                : item.agentId
                  ? `Agent ${item.agentId}`
                  : "Long turn"
            }
            detail={`${number(item.llmCalls)} LLM calls · ${number(item.toolCalls)} tool calls · ${compact(item.totalTokens)} tokens`}
            traceId={item.traceId}
          />
        ))}
      </RankedSection>
    </div>
  );
}

export function BottlenecksPanel({
  from,
  range,
  active = true,
}: AnalysisPanelProps) {
  const query = useQuery({
    enabled: active,
    queryKey: analysisKeys.bottlenecks(from, range),
    queryFn: ({ signal }) => analysisApi.bottlenecks(from, signal),
  });
  return (
    <div className="min-w-0">
      <QueryStatus
        view="bottlenecks"
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      />
      {query.data && !query.isError ? (
        <BottlenecksContent data={query.data} />
      ) : null}
    </div>
  );
}
