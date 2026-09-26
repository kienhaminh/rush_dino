import Charts
import RushDinoCore
import SwiftUI

enum MetricsPalette {
    static let sky = Color(hex: 0x7FA7C9)
    static let lilac = Color(hex: 0xB08FD0)
    static let series: [Color] = [Theme.moss, Theme.amber, sky, lilac, Theme.brick, Theme.ash]

    static func status(_ label: String) -> Color {
        switch label.lowercased() {
        case "completed", "succeeded", "success", "ok", "info": Theme.moss
        case "failed", "error", "aborted", "cancelled": Theme.brick
        case "running", "executing", "planning", "verifying", "queued", "warn", "warning": Theme.amber
        case "awaiting_approval", "awaiting_input", "waiting_for_input", "debug": sky
        default: Theme.ash
        }
    }
}

/// Chart cards for one metrics report; laid out by the parent grid.
struct MetricsCharts: View {
    let report: MetricsResponse

    private var points: [TimelinePoint] { TimelinePoint.parse(report) }
    private var hourly: Bool { report.bucketUnit == "hour" }
    private var unit: Calendar.Component { hourly ? .hour : .day }

    var body: some View {
        ChartCard(title: "Token usage", empty: report.totals.totalTokens == 0) {
            Chart {
                ForEach(points) { point in
                    ForEach(point.tokenSegments, id: \.name) { segment in
                        BarMark(
                            x: .value("Time", point.date, unit: unit),
                            y: .value("Tokens", segment.value)
                        )
                        .foregroundStyle(by: .value("Kind", segment.name))
                    }
                }
            }
            .chartForegroundStyleScale([
                "Cached input": MetricsPalette.sky,
                "Input": Theme.moss,
                "Output": Theme.amber,
            ])
            .timeAxis(hourly: hourly)
        }

        ChartCard(title: "Activity", empty: points.allSatisfy { $0.activityTotal == 0 }) {
            Chart {
                ForEach(points) { point in
                    ForEach(point.activitySeries, id: \.name) { series in
                        LineMark(
                            x: .value("Time", point.date, unit: unit),
                            y: .value("Count", series.value)
                        )
                        .foregroundStyle(by: .value("Series", series.name))
                        .interpolationMethod(.monotone)
                        PointMark(
                            x: .value("Time", point.date, unit: unit),
                            y: .value("Count", series.value)
                        )
                        .foregroundStyle(by: .value("Series", series.name))
                        .symbolSize(series.value > 0 ? 18 : 0)
                    }
                }
            }
            .chartForegroundStyleScale([
                "LLM calls": MetricsPalette.sky,
                "Runs": Theme.moss,
                "Tool calls": Theme.amber,
                "Failures": Theme.brick,
            ])
            .timeAxis(hourly: hourly)
        }

        ChartCard(title: "Latency", empty: points.allSatisfy { $0.latency.isEmpty }) {
            Chart {
                ForEach(points) { point in
                    ForEach(point.latency, id: \.name) { series in
                        LineMark(
                            x: .value("Time", point.date, unit: unit),
                            y: .value("ms", series.value)
                        )
                        .foregroundStyle(by: .value("Series", series.name))
                        .interpolationMethod(.monotone)
                        PointMark(
                            x: .value("Time", point.date, unit: unit),
                            y: .value("ms", series.value)
                        )
                        .foregroundStyle(by: .value("Series", series.name))
                        .symbolSize(18)
                    }
                }
            }
            .chartForegroundStyleScale([
                "First token": MetricsPalette.lilac,
                "Full response": MetricsPalette.sky,
            ])
            .chartYAxis {
                AxisMarks { value in
                    AxisGridLine().foregroundStyle(Theme.ridge)
                    AxisValueLabel {
                        if let ms = value.as(Double.self) { Text(MetricsFormat.duration(ms)) }
                    }
                }
            }
            .timeAxis(hourly: hourly)
        }

        ChartCard(title: "Estimated cost", empty: report.totals.estimatedCostUsd == 0) {
            Chart(points) { point in
                AreaMark(
                    x: .value("Time", point.date, unit: unit),
                    y: .value("USD", point.cost)
                )
                .foregroundStyle(
                    LinearGradient(
                        colors: [Theme.amber.opacity(0.4), Theme.amber.opacity(0.02)],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )
                .interpolationMethod(.monotone)
                LineMark(
                    x: .value("Time", point.date, unit: unit),
                    y: .value("USD", point.cost)
                )
                .foregroundStyle(Theme.amber)
                .interpolationMethod(.monotone)
            }
            .timeAxis(hourly: hourly)
        }

        DonutCard(
            title: "Tokens by model",
            items: report.models.map { ($0.model, $0.totalTokens) },
            colors: nil
        )

        DonutCard(
            title: "Runs by state",
            items: report.runStates.map { ($0.label, $0.count) },
            colors: MetricsPalette.status
        )

        ChartCard(title: "Top tools", empty: report.tools.isEmpty) {
            Chart {
                ForEach(report.tools) { tool in
                    BarMark(
                        x: .value("Calls", tool.calls - tool.errors),
                        y: .value("Tool", tool.name),
                        height: .fixed(10)
                    )
                    .foregroundStyle(by: .value("Result", "OK"))
                    BarMark(
                        x: .value("Calls", tool.errors),
                        y: .value("Tool", tool.name),
                        height: .fixed(10)
                    )
                    .foregroundStyle(by: .value("Result", "Error"))
                    .annotation(position: .trailing) {
                        Meta(text: tool.avgDurationMs.map { MetricsFormat.duration($0) } ?? "")
                    }
                }
            }
            .chartForegroundStyleScale(["OK": Theme.moss, "Error": Theme.brick])
            .darkAxes()
        }

        BreakdownCard(title: "Workflows by state", items: report.workflowStates)
        BreakdownCard(title: "Automation runs", items: report.cronStatuses)
        BreakdownCard(title: "Server log levels", items: report.logLevels)
    }
}

struct TimelinePoint: Identifiable {
    struct Value {
        let name: String
        let value: Double
    }

    let date: Date
    let bucket: MetricsBucket
    var id: Date { date }
    var cost: Double { bucket.costUsd }

    var tokenSegments: [Value] {
        let cached = min(bucket.cacheReadTokens, bucket.promptTokens)
        return [
            Value(name: "Cached input", value: Double(cached)),
            Value(name: "Input", value: Double(bucket.promptTokens - cached)),
            Value(name: "Output", value: Double(bucket.completionTokens)),
        ]
    }

    var activitySeries: [Value] {
        [
            Value(name: "LLM calls", value: Double(bucket.llmCalls)),
            Value(name: "Runs", value: Double(bucket.runs)),
            Value(name: "Tool calls", value: Double(bucket.toolCalls)),
            Value(name: "Failures", value: Double(bucket.failedRuns + bucket.toolErrors)),
        ]
    }

    var activityTotal: Int { bucket.llmCalls + bucket.runs + bucket.toolCalls }

    var latency: [Value] {
        [
            bucket.avgTtftMs.map { Value(name: "First token", value: $0) },
            bucket.avgLatencyMs.map { Value(name: "Full response", value: $0) },
        ].compactMap { $0 }
    }

    static func parse(_ report: MetricsResponse) -> [TimelinePoint] {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = .current
        formatter.dateFormat = report.bucketUnit == "hour" ? "yyyy-MM-dd'T'HH:mm" : "yyyy-MM-dd"
        return report.timeline.compactMap { bucket in
            formatter.date(from: bucket.bucket).map { TimelinePoint(date: $0, bucket: bucket) }
        }
    }
}

private struct ChartCard<Content: View>: View {
    let title: String
    let empty: Bool
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Eyebrow(text: title)
            if empty {
                Meta(text: "No activity in this range.")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                content
            }
        }
        .frame(height: 240, alignment: .top)
        .padding(16)
        .card(fill: Theme.panel)
    }
}

private struct DonutCard: View {
    let title: String
    let items: [(String, Int)]
    let colors: ((String) -> Color)?

    private var total: Int { items.reduce(0) { $0 + $1.1 } }

    private func color(_ index: Int, _ label: String) -> Color {
        colors?(label) ?? MetricsPalette.series[index % MetricsPalette.series.count]
    }

    var body: some View {
        ChartCard(title: title, empty: total == 0) {
            HStack(spacing: 20) {
                Chart(Array(items.enumerated()), id: \.offset) { index, item in
                    SectorMark(
                        angle: .value("Count", item.1),
                        innerRadius: .ratio(0.62),
                        angularInset: 1.5
                    )
                    .cornerRadius(3)
                    .foregroundStyle(color(index, item.0))
                }
                .chartBackground { _ in
                    VStack(spacing: 2) {
                        Text(MetricsFormat.compact(total))
                            .font(.system(size: Theme.headline, weight: .semibold, design: .rounded))
                        Meta(text: "total")
                    }
                }
                .frame(width: 170)
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                        HStack(spacing: 8) {
                            Circle().fill(color(index, item.0)).frame(width: 8, height: 8)
                            Text(item.0)
                                .font(.system(size: Theme.secondary))
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Spacer(minLength: 8)
                            Meta(text: MetricsFormat.percent(item.1, of: total))
                        }
                    }
                }
                .frame(maxWidth: .infinity)
            }
        }
    }
}

private struct BreakdownCard: View {
    let title: String
    let items: [LabelCount]

    var body: some View {
        ChartCard(title: title, empty: items.isEmpty) {
            Chart(items) { item in
                BarMark(
                    x: .value("Count", item.count),
                    y: .value("Label", item.label),
                    height: .fixed(14)
                )
                .foregroundStyle(MetricsPalette.status(item.label))
                .cornerRadius(3)
                .annotation(position: .trailing) { Meta(text: "\(item.count)") }
            }
            .darkAxes()
        }
    }
}

private extension View {
    func darkAxes() -> some View {
        self
            .chartXAxis {
                AxisMarks { _ in
                    AxisGridLine().foregroundStyle(Theme.ridge)
                    AxisValueLabel().foregroundStyle(Theme.ash)
                }
            }
            .chartYAxis {
                AxisMarks { _ in
                    AxisValueLabel().foregroundStyle(Theme.bone)
                }
            }
            .chartLegend(position: .top, alignment: .leading)
    }

    func timeAxis(hourly: Bool) -> some View {
        self
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: hourly ? 6 : 7)) { _ in
                    AxisGridLine().foregroundStyle(Theme.ridge)
                    AxisValueLabel(
                        format: hourly
                            ? .dateTime.hour()
                            : .dateTime.day().month(.abbreviated)
                    )
                    .foregroundStyle(Theme.ash)
                }
            }
            .chartLegend(position: .top, alignment: .leading)
    }
}
