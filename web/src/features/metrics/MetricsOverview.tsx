import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { NativeSelect } from "@/components/ui/native-select";
import { Button } from "@/components/ui/button";
import { MessageTraceButton } from "@/features/chat/MessageTrace";
import { messageOf } from "@/lib/http";
import { metricsApi } from "./api";
import type {
  MetricsRange,
  MetricsResponse,
  LabelCount,
  QualityGroup,
  ToolQuality,
} from "./api";
import { MetricChart, Sparkline } from "./MetricChart";
import {
  compact,
  number,
  money,
  duration,
  percent,
  label,
  dateTime,
  color,
  pricedCost,
} from "./format";

function Counts({ title, items }: { title: string; items: LabelCount[] }) {
  return (
    <section>
      <h3>{title}</h3>
      {items.length ? (
        items.map((v) => (
          <div
            className="metrics-row"
            data-kind={v.label.toLowerCase()}
            key={v.label}
          >
            <span>{label(v.label)}</span>
            <b>{number(v.count)}</b>
          </div>
        ))
      ) : (
        <p className="metrics-muted">None in this range.</p>
      )}
    </section>
  );
}
export function MetricsOverview({
  data,
  range,
  active = true,
}: {
  active?: boolean;
  data: MetricsResponse;
  range: MetricsRange;
}) {
  const t = data.totals,
    labels = data.timeline.map((b) =>
      data.bucketUnit === "hour"
        ? b.bucket.slice(11, 16)
        : b.bucket.slice(5, 10),
    );
  const topTools = [...data.tools]
      .sort((a, b) => b.calls - a.calls)
      .slice(0, 8),
    toolMax = Math.max(...topTools.map((v) => v.calls), 1);
  const topModels = [...data.models]
      .sort((a, b) => b.totalTokens - a.totalTokens)
      .slice(0, 8),
    modelTotal = data.models.reduce((s, v) => s + v.totalTokens, 0),
    serviceCost = pricedCost(
      t.serviceCostUsd,
      t.unpricedServiceRequests,
      data.services.reduce((s, v) => s + v.requests, 0),
    );
  const kpis = [
    {
      name: "Tokens",
      value: compact(t.totalTokens),
      detail: `${compact(t.promptTokens)} in · ${compact(t.completionTokens)} out`,
      values: data.timeline.map((b) => b.promptTokens + b.completionTokens),
      index: 1,
    },
    {
      name: "Est. cost",
      value: money(t.estimatedCostUsd),
      detail: serviceCost.note
        ? `LLM + tools · ${serviceCost.note} tool requests`
        : "LLM + tools",
      values: data.timeline.map((b) => b.costUsd),
      index: 2,
    },
    {
      name: "LLM calls",
      value: number(t.llmCalls),
      detail: `Cache hit ${percent(data.cache.hitRate)}`,
      values: data.timeline.map((b) => b.llmCalls),
      index: 4,
    },
    {
      name: "Runs",
      value: number(t.runs),
      detail: `${number(t.failedRuns)} failed`,
      values: data.timeline.map((b) => b.runs),
      index: 3,
    },
  ];
  return (
    <>
      <div className="metrics-kpis">
        {kpis.map((k) => (
          <section key={k.name}>
            <h3>{k.name}</h3>
            <div className="metrics-value">{k.value}</div>
            <p className="metrics-muted">{k.detail}</p>
            <Sparkline values={k.values} index={k.index} />
          </section>
        ))}
      </div>
      <div className="metrics-minor">
        {[
          {
            name: "Latency",
            value: duration(t.avgLatencyMs),
            detail: `First token ${duration(t.avgTtftMs)}`,
          },
          {
            name: "Tool calls",
            value: number(t.toolCalls),
            detail: `${percent(t.toolCalls ? t.toolErrors / t.toolCalls : null)} errors`,
          },
          {
            name: "Conversations",
            value: number(t.conversations),
            detail: `${number(t.messages)} messages`,
          },
          {
            name: "Workflows",
            value: number(t.workflows),
            detail: `${number(t.cronRuns)} automation runs`,
          },
          {
            name: "Log errors",
            value: number(t.logErrors),
            detail: "Server log",
          },
        ].map((k) => (
          <section key={k.name}>
            <h3>{k.name}</h3>
            <strong>{k.value}</strong>
            <span className="metrics-muted">{k.detail}</span>
          </section>
        ))}
      </div>
      <div className="metrics-charts">
        <section>
          <h3>Token usage</h3>
          <MetricChart
            label="Token usage by time"
            labels={labels}
            series={[
              {
                name: "Cached input",
                color: color(4),
                opacity: 0.55,
                values: data.timeline.map((b) =>
                  Math.min(b.promptTokens, b.cacheReadTokens),
                ),
              },
              {
                name: "Input",
                color: color(2),
                values: data.timeline.map((b) =>
                  Math.max(0, b.promptTokens - b.cacheReadTokens),
                ),
              },
              {
                name: "Output",
                color: color(3),
                values: data.timeline.map((b) => b.completionTokens),
              },
            ]}
          />
        </section>
        <section>
          <h3>Latency</h3>
          <MetricChart
            label="Full response and first token latency"
            labels={labels}
            lines
            milliseconds
            series={[
              {
                name: "Full response",
                color: color(1),
                values: data.timeline.map((b) => b.avgLatencyMs),
              },
              {
                name: "First token",
                color: color(2),
                values: data.timeline.map((b) => b.avgTtftMs),
              },
            ]}
          />
        </section>
      </div>
      <div className="metrics-rankings">
        <section>
          <h3>Top tools</h3>
          {topTools.length ? (
            topTools.map((v) => (
              <div className="metrics-rank" key={v.name}>
                <span title={v.name}>{v.name}</span>
                <div className="metrics-track">
                  <i
                    style={{
                      width: `${(Math.max(0, v.calls - v.errors) / toolMax) * 100}%`,
                      background: color(2),
                    }}
                  />
                  <i
                    style={{
                      width: `${(v.errors / toolMax) * 100}%`,
                      background: "var(--destructive)",
                    }}
                  />
                </div>
                <b>{compact(v.calls)}</b>
              </div>
            ))
          ) : (
            <p className="metrics-muted">No tool calls in this range.</p>
          )}
          <div className="metrics-legend">
            <span>
              <i style={{ background: color(2) }} />
              OK
            </span>
            <span>
              <i style={{ background: "var(--destructive)" }} />
              Error
            </span>
          </div>
        </section>
        <section>
          <h3>Tokens by model</h3>
          {topModels.length ? (
            topModels.map((v, i) => (
              <div
                className="metrics-rank metrics-model-rank"
                key={`${v.provider}/${v.model}`}
              >
                <span title={`${v.provider} · ${v.model}`}>{v.model}</span>
                <div className="metrics-track">
                  <i
                    style={{
                      width: `${modelTotal ? (v.totalTokens / modelTotal) * 100 : 0}%`,
                      background: color((i % 4) + 1),
                    }}
                  />
                </div>
                <b>{compact(v.totalTokens)}</b>
                <em>
                  {percent(modelTotal ? v.totalTokens / modelTotal : null)}
                </em>
              </div>
            ))
          ) : (
            <p className="metrics-muted">No model calls in this range.</p>
          )}
        </section>
        <div className="metrics-states">
          <Counts title="Runs by state" items={data.runStates} />
          <Counts title="Workflows by state" items={data.workflowStates} />
          <Counts title="Automation runs" items={data.cronStatuses} />
          <Counts title="Server log levels" items={data.logLevels} />
        </div>
      </div>
      <div className="metrics-overview-details">
        <PromptCache range={range} active={active} />
        <Quality data={data.toolQuality} />
        <div className="metrics-bottom">
          <section className="metrics-card">
            <h3>Subscription quota</h3>
            <p className="metrics-muted">
              Current account limits, including usage in other apps. Checked at
              most once per minute; independent of the selected range.
            </p>
            {data.subscriptions.length ? (
              data.subscriptions.map((s) => (
                <div key={s.profileId} className="metrics-subscription">
                  <div className="metrics-row">
                    <b>{s.profileName}</b>
                    <span className="metrics-muted">
                      {s.planType || label(s.provider)}
                    </span>
                  </div>
                  {s.status !== "available" && (
                    <p className="metrics-muted">
                      {label(s.status)}
                      {s.status === "stale"
                        ? " · Showing the last available quota"
                        : ""}
                    </p>
                  )}
                  {s.windows.map((w) => (
                    <div key={w.id} className="metrics-quota">
                      <div className="metrics-row">
                        <span>{w.label}</span>
                        <span>
                          {number(Math.max(0, 100 - w.usedPercent))}% remaining
                        </span>
                      </div>
                      <meter
                        min="0"
                        max="100"
                        value={Math.max(0, Math.min(100, w.usedPercent))}
                        aria-label={`${s.profileName} ${w.label} used`}
                      />
                      <p className="metrics-muted">
                        Resets {dateTime(w.resetsAt)}
                      </p>
                    </div>
                  ))}
                  {s.error && (
                    <p className="metrics-muted">
                      Quota could not be refreshed.
                    </p>
                  )}
                  {s.observedAt && (
                    <p className="metrics-muted">
                      Checked {dateTime(s.observedAt)}
                    </p>
                  )}
                </div>
              ))
            ) : (
              <p className="metrics-muted">
                Add a ChatGPT/Codex or Claude OAuth profile to track
                subscription quota.
              </p>
            )}
          </section>
          <section className="metrics-card">
            <div className="metrics-row">
              <h3>Tool API usage</h3>
              <b>
                {serviceCost.value}
                {serviceCost.note && ` · ${serviceCost.note}`}
              </b>
            </div>
            <p className="metrics-muted">
              Estimated API costs before credits or discounts. External MCP
              billing is not included.
            </p>
            {data.services.length ? (
              data.services.map((s) => (
                <div
                  className="metrics-row metrics-service"
                  key={`${s.service}/${s.operation}`}
                >
                  <div>
                    <b>{label(s.service)}</b>
                    <p className="metrics-muted">
                      {label(s.operation)} · {number(s.requests)} requests
                    </p>
                  </div>
                  <div className="text-right">
                    <span>
                      {s.unpricedRequests === s.requests
                        ? "Price unavailable"
                        : money(s.costUsd)}
                    </span>
                    {s.unpricedRequests > 0 && (
                      <p className="metrics-muted">
                        {number(s.unpricedRequests)} unpriced
                      </p>
                    )}
                  </div>
                </div>
              ))
            ) : (
              <p className="metrics-muted">
                No tool API requests recorded in this period.
              </p>
            )}
          </section>
        </div>
      </div>
    </>
  );
}
function PromptCache({
  range,
  active,
}: {
  range: MetricsRange;
  active: boolean;
}) {
  const [conversationId, setConversationId] = useState("");
  const q = useQuery({
    enabled: active,
    queryKey: ["metrics", "prompt-cache", range, conversationId],
    queryFn: ({ signal }) => metricsApi.cache(range, conversationId, signal),
  });
  const d = q.data;
  return (
    <section
      className="metrics-card metrics-prompt-cache"
      aria-label="Prompt cache effectiveness"
    >
      <div className="metrics-toolbar">
        <h3>Prompt cache effectiveness</h3>
        {d && d.conversations.length > 0 && (
          <NativeSelect
            size="sm"
            aria-label="Prompt cache conversation"
            value={d.selectedConversationId ?? ""}
            onChange={(e) => setConversationId(e.target.value)}
          >
            {d.conversations.map((c) => (
              <option key={c.id} value={c.id}>
                {c.title || "Untitled conversation"}
              </option>
            ))}
          </NativeSelect>
        )}
      </div>
      <p className="metrics-muted">
        Provider-reported input per model call. Missing cache reports leave
        gaps; shorter prompts do not count as cache hits.
      </p>
      {q.isPending ? (
        <p role="status">Loading prompt cache…</p>
      ) : q.isError ? (
        <div role="alert">
          <p>{messageOf(q.error)}</p>
          <Button size="xs" variant="outline" onClick={() => void q.refetch()}>
            Retry prompt cache
          </Button>
        </div>
      ) : (
        d && (
          <>
            <MetricChart
              shadeBetween
              height={230}
              axisSide="left"
              xAxisLabel="Model call in the selected period"
              legendExtra={<>{percent(d.summary.hitRate)} cache hit</>}
              label="Total input and input not read from cache by model call"
              labels={d.points.map((p) => String(p.callIndex))}
              lines
              series={[
                {
                  name: "Total input",
                  color: "var(--muted-foreground)",
                  dashed: true,
                  values: d.points.map((p) => p.promptTokens),
                },
                {
                  name: "Input not read from cache",
                  color: "var(--primary)",
                  values: d.points.map((p) => p.uncachedTokens),
                },
              ]}
            />
            {d.points.at(-1) && (
              <p className="metrics-cache-latest metrics-muted">
                Call {d.points.at(-1)!.callIndex} · {d.points.at(-1)!.model} ·{" "}
                {compact(d.points.at(-1)!.promptTokens)} input ·{" "}
                {d.points.at(-1)!.cacheReadTokens == null
                  ? "Cache not reported"
                  : `${compact(d.points.at(-1)!.cacheReadTokens!)} cached`}
              </p>
            )}
            <p className="metrics-muted">
              {compact(d.summary.cacheReadTokens)} tokens read from cache ·
              Cache reported for {number(d.summary.reportedCalls)} of{" "}
              {number(d.summary.calls)} measured calls. Cache writes count as
              input not read from cache.
            </p>
            {d.truncated && (
              <p className="metrics-muted">
                Showing the latest 500 calls; summary includes all calls in this
                range.
              </p>
            )}
          </>
        )
      )}
    </section>
  );
}
function QualityGroups({
  title,
  items,
}: {
  title: string;
  items: QualityGroup[];
}) {
  return (
    <section>
      <h4>{title}</h4>
      {items.length ? (
        items.map((v) => (
          <div className="metrics-quality-group" key={v.label}>
            <b>
              {label(v.label)} · {number(v.calls)} calls
            </b>
            <p className="metrics-muted">
              {number(v.errors)} failed · {number(v.blocked)} blocked ·{" "}
              {number(v.judged)} assessed
            </p>
            {v.judged > 0 && (
              <p className="metrics-muted">
                Relevance {percent(v.avgRelevance)} · Arguments{" "}
                {percent(v.avgArgumentsAlignment)} · Usefulness{" "}
                {percent(v.avgUsefulness)}
              </p>
            )}
          </div>
        ))
      ) : (
        <p className="metrics-muted">No recorded calls.</p>
      )}
    </section>
  );
}
function Quality({ data: d }: { data: ToolQuality }) {
  return (
    <section className="metrics-card metrics-quality">
      <h3>Tool call quality</h3>
      <p className="metrics-muted">
        Execution outcomes and Jev purpose estimates are separate. Estimates use
        redacted excerpts and do not prove task correctness.
      </p>
      {[
        [
          ["Observed calls", d.recordedCalls],
          ["Completed", d.completedCalls],
          ["Jev assessed", d.judgedCalls],
          ["Repeated arguments", d.repeatedCalls],
        ],
        [
          ["Likely unrelated tool", d.likelyIrrelevant],
          ["Likely mismatched arguments", d.likelyArgumentMismatch],
          ["Likely unhelpful result", d.likelyUnhelpful],
        ],
      ].map((group, i) => (
        <div className="metrics-quality-stats" key={i}>
          {group.map(([name, value]) => (
            <div key={String(name)}>
              <b>{number(Number(value))}</b>
              <span className="metrics-muted">{name}</span>
            </div>
          ))}
        </div>
      ))}
      <p className="metrics-muted">
        Flags use a score below 40% and can overlap. Unassessed calls have no
        verdict.
      </p>
      {d.technicalFailures.length > 0 && (
        <p className="metrics-quality-failures">
          {d.technicalFailures
            .map((v) => `${label(v.label)}: ${number(v.count)}`)
            .join(" · ")}
        </p>
      )}
      {d.judgeStatuses.length > 0 && (
        <p className="metrics-muted">
          {d.judgeStatuses
            .map((v) => `${label(v.label)}: ${number(v.count)}`)
            .join(" · ")}
        </p>
      )}
      <div className="metrics-rankings">
        <QualityGroups title="By tool" items={d.byTool} />
        <QualityGroups title="By agent" items={d.byAgent} />
        <QualityGroups title="By selection source" items={d.bySource} />
      </div>
      <h4>Latest tool calls</h4>
      {d.recentCalls.length ? (
        d.recentCalls.map((c) => (
          <details className="metrics-call" key={c.id}>
            <summary>
              <span className="metrics-call-arrow" aria-hidden="true">
                ▸
              </span>
              <b>{c.toolName}</b>
              <span>
                {label(c.status)} · {duration(c.durationMs)}
              </span>
            </summary>
            <div>
              <p className="metrics-muted">
                {label(c.agentId)} · {c.model} · {label(c.selectionSource)} ·{" "}
                {dateTime(c.createdAt)}
              </p>
              {c.repeatCount > 1 && (
                <p>Repeated arguments {number(c.repeatCount)} times</p>
              )}
              {c.failureKind && (
                <p className="text-destructive">
                  {label(c.failureKind)}
                  {c.failureCode ? ` · ${label(c.failureCode)}` : ""}
                </p>
              )}
              <p>
                {c.judgeStatus === "evaluated"
                  ? `Jev estimates · tool ${percent(c.relevance)} · arguments ${percent(c.argumentsAlignment)} · result ${percent(c.usefulness)}`
                  : label(c.judgeStatus)}
              </p>
              {c.taskExcerpt && (
                <p className="metrics-excerpt">
                  <b>Task</b> {c.taskExcerpt}
                </p>
              )}
              {c.resultExcerpt && (
                <p className="metrics-excerpt">
                  <b>Result</b> {c.resultExcerpt}
                </p>
              )}
              {c.traceId && <MessageTraceButton traceId={c.traceId} />}
            </div>
          </details>
        ))
      ) : (
        <p className="metrics-muted">
          New tool calls will appear here. Historical totals remain in the
          charts above.
        </p>
      )}
    </section>
  );
}
