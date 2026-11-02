import type { MetricsResponse, LabelCount } from "./api";
import { MetricChart, Sparkline } from "./MetricChart";
import {
  compact,
  number,
  money,
  duration,
  percent,
  label,
  color,
  pricedCost,
} from "./format";
import type { CSSProperties } from "react";

function Counts({ title, items }: { title: string; items: LabelCount[] }) {
  return (
    <section>
      <h3>{title}</h3>
      {items.map((v) => (
        <div
          className="metrics-row"
          data-kind={v.label.toLowerCase()}
          key={v.label}
        >
          <span>{label(v.label)}</span>
          <b>{number(v.count)}</b>
        </div>
      ))}
    </section>
  );
}
export function MetricsOverview({ data }: { data: MetricsResponse }) {
  const t = data.totals,
    labels = data.timeline.map((b) =>
      data.bucketUnit === "hour"
        ? b.bucket.slice(11, 16)
        : b.bucket.slice(5, 10),
    );
  const topModels = [...data.models]
      .sort((a, b) => b.totalTokens - a.totalTokens)
      .slice(0, 8),
    modelTotal = data.models.reduce((s, v) => s + v.totalTokens, 0),
    serviceCost = pricedCost(
      t.serviceCostUsd,
      t.unpricedServiceRequests,
      data.services.reduce((s, v) => s + v.requests, 0),
    );
  const hasTokenTimeline = data.timeline.some(
      (bucket) => bucket.promptTokens > 0 || bucket.completionTokens > 0,
    ),
    hasLatencyTimeline = data.timeline.some(
      (bucket) => bucket.avgLatencyMs != null || bucket.avgTtftMs != null,
    ),
    hasTokenMeasurements = t.totalTokens > 0 || hasTokenTimeline,
    hasLatencyMeasurements =
      t.avgLatencyMs != null || t.avgTtftMs != null || hasLatencyTimeline;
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
      detail: `Cache hit ${percent(data.cache.calls > 0 ? data.cache.hitRate : null)}`,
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
  const stateGroups = [
    { title: "Runs by state", items: data.runStates },
    { title: "Workflows by state", items: data.workflowStates },
    { title: "Automation runs", items: data.cronStatuses },
    { title: "Server log levels", items: data.logLevels },
  ]
    .map((group) => ({
      ...group,
      items: group.items.filter((item) => item.count > 0),
    }))
    .filter((group) => group.items.length > 0);
  return (
    <>
      <div className="metrics-kpis">
        {kpis.map((k) => (
          <section key={k.name}>
            <h3>{k.name}</h3>
            <div className="metrics-value">{k.value}</div>
            <p className="metrics-muted">{k.detail}</p>
            {k.values.some((value) => value > 0) && (
              <Sparkline values={k.values} index={k.index} />
            )}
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
            detail:
              t.toolCalls > 0
                ? `${percent(t.toolErrors / t.toolCalls)} errors`
                : null,
          },
          {
            name: "New conversations",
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
            {k.detail && <span className="metrics-muted">{k.detail}</span>}
          </section>
        ))}
      </div>
      {hasTokenMeasurements || hasLatencyMeasurements ? (
        <div className="metrics-charts">
          {hasTokenMeasurements && (
            <section>
              <h3>Token usage</h3>
              {hasTokenTimeline ? (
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
              ) : (
                <p className="metrics-chart-empty">
                  Summary available; no time series to show.
                </p>
              )}
            </section>
          )}
          {hasLatencyMeasurements && (
            <section>
              <h3>Latency</h3>
              {hasLatencyTimeline ? (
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
              ) : (
                <p className="metrics-chart-empty">
                  Summary available; no time series to show.
                </p>
              )}
            </section>
          )}
        </div>
      ) : (
        <p className="metrics-muted metrics-no-chart-data">
          No token or latency measurements in this range.
        </p>
      )}
      {(topModels.length > 0 || stateGroups.length > 0) && (
        <div className="metrics-rankings metrics-overview-rankings">
          {topModels.length > 0 && (
            <section>
              <h3>Tokens by model</h3>
              {topModels.map((v, i) => (
                <div className="metrics-rank" key={`${v.provider}/${v.model}`}>
                  <span title={`${v.provider} · ${v.model}`}>{v.model}</span>
                  <div className="metrics-track">
                    <i
                      className="swatch"
                      style={
                        {
                          width: `${modelTotal ? (v.totalTokens / modelTotal) * 100 : 0}%`,
                          "--swatch": color((i % 4) + 1),
                        } as CSSProperties
                      }
                    />
                  </div>
                  <b>{compact(v.totalTokens)}</b>
                  <em>
                    {percent(modelTotal ? v.totalTokens / modelTotal : null)}
                  </em>
                </div>
              ))}
            </section>
          )}
          {stateGroups.length > 0 && (
            <div className="metrics-states">
              {stateGroups.map((group) => (
                <Counts
                  title={group.title}
                  items={group.items}
                  key={group.title}
                />
              ))}
            </div>
          )}
        </div>
      )}
    </>
  );
}
