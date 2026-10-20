import { MetricChart } from "../metrics/MetricChart";
import type { AnswerChart } from "./sampleTraces";
import "../metrics/metrics.css";

/** The key numbers, then the chart they come from, with no card around. */
export function AnswerVisual({ chart }: { chart: AnswerChart }) {
  return (
    <div className="answer-chart" role="group" aria-label={chart.label}>
      <dl className="answer-metrics">
        {chart.metrics.map((metric) => (
          <div key={metric.label}>
            <dt>{metric.label}</dt>
            <dd>
              {metric.value}
              {metric.detail && <span>{metric.detail}</span>}
            </dd>
          </div>
        ))}
      </dl>
      <MetricChart
        label={chart.label}
        labels={chart.labels}
        series={[
          { name: "p95", values: chart.values, color: "var(--primary)" },
        ]}
        lines
        milliseconds
        legend={false}
        height={110}
      />
      <p className="answer-chart-caption">{chart.label}</p>
    </div>
  );
}
