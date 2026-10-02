import Charts
import RushDinoCore
import SwiftUI

enum MetricsPalette {
    static func status(_ label: String) -> Color {
        switch label.lowercased() {
        case "completed", "succeeded", "success", "ok", "info": Theme.success
        case "failed", "error", "aborted", "cancelled": Theme.danger
        case "running", "executing", "planning", "verifying": Theme.accent
        case "awaiting_approval", "awaiting_input", "waiting_for_input", "warn", "warning": Theme.attentionFill
        default: Theme.textMuted
        }
    }
}

/// Charts for one metrics report; laid out by the parent grid.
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
                "Cached input": Theme.sky,
                "Input": Theme.accent,
                "Output": Theme.amber,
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
                "First token": Theme.teal,
                "Full response": Theme.sky,
            ])
            .chartYAxis {
                AxisMarks { value in
                    AxisGridLine().foregroundStyle(Theme.border)
                    AxisValueLabel {
                        if let ms = value.as(Double.self) { Text(MetricsFormat.duration(ms)) }
                    }
                }
            }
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
                "LLM calls": Theme.sky,
                "Runs": Theme.accent,
                "Tool calls": Theme.amber,
                "Failures": Theme.danger,
            ])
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

        MetricsBreakdownCharts(report: report)
    }
}

struct MetricsBreakdownCharts: View {
    let report: MetricsResponse

    var body: some View {
        MetricsBarList(title: "Top tools", rows: report.tools.map {
            MetricsBarList.Row(label: $0.name, count: $0.calls, errors: $0.errors,
                              duration: $0.avgDurationMs, color: Theme.success)
        }, toolMetrics: true)
        breakdown("Plans by state", report.planStates)
        breakdown("Automation runs", report.cronStatuses)
        breakdown("Server log levels", report.logLevels)
    }

    private func breakdown(_ title: String, _ items: [LabelCount]) -> some View {
        MetricsBarList(title: title, rows: items.map {
            MetricsBarList.Row(label: $0.label, count: $0.count, color: MetricsPalette.status($0.label))
        })
    }
}

private struct MetricsBarList: View {
    struct Row: Identifiable {
        let label: String
        let count: Int
        var errors: Int = 0
        var duration: Double?
        let color: Color
        var id: String { label }
    }

    let title: String
    let rows: [Row]
    var toolMetrics = false

    private var maximum: Double { Double(max(1, rows.map(\.count).max() ?? 0)) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            SectionTitle(text: title)
            if rows.isEmpty {
                Meta(text: "No activity in this range.")
                    .padding(.vertical, 16)
            } else {
                if toolMetrics {
                    HStack(spacing: 10) {
                        legend("OK", Theme.success)
                        legend("Error", Theme.danger)
                    }
                }
                ForEach(rows) { row in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(row.label)
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.text)
                                .lineLimit(2)
                                .truncationMode(.middle)
                                .help(row.label)
                            Spacer(minLength: 4)
                            Meta(text: toolMetrics ? "\(row.count.formatted()) \(row.count == 1 ? "call" : "calls")" : row.count.formatted())
                                .fixedSize()
                        }
                        HStack(spacing: 8) {
                            GeometryReader { geometry in
                                HStack(spacing: 0) {
                                    Rectangle().fill(row.color)
                                        .frame(width: geometry.size.width * Double(max(0, row.count - row.errors)) / maximum)
                                    Rectangle().fill(Theme.danger)
                                        .frame(width: geometry.size.width * Double(min(row.count, row.errors)) / maximum)
                                }
                                .clipShape(RoundedRectangle(cornerRadius: 2))
                            }
                            .frame(height: 8)
                            if toolMetrics {
                                Meta(text: row.duration.map { "avg \(MetricsFormat.duration($0))" } ?? "avg —")
                                    .frame(width: 82, alignment: .trailing)
                            }
                        }
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(row.label)
                    .accessibilityValue(accessibilityValue(row))
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func legend(_ label: String, _ color: Color) -> some View {
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 7, height: 7)
            Text(label).font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
        }
    }

    private func accessibilityValue(_ row: Row) -> String {
        guard toolMetrics else { return row.count.formatted() }
        let duration = row.duration.map { ", average \(MetricsFormat.duration($0))" } ?? ""
        return "\(row.count) \(row.count == 1 ? "call" : "calls"), \(row.errors) \(row.errors == 1 ? "error" : "errors")\(duration)"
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
            SectionTitle(text: title)
            if empty {
                Meta(text: "No activity in this range.")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                content
            }
        }
        .frame(height: 260, alignment: .top)
    }
}

private struct DonutCard: View {
    let title: String
    let items: [(String, Int)]
    let colors: ((String) -> Color)?

    private var total: Int { items.reduce(0) { $0 + $1.1 } }

    private func color(_ index: Int, _ label: String) -> Color {
        colors?(label) ?? Theme.series[index % Theme.series.count]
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

private extension View {
    func timeAxis(hourly: Bool) -> some View {
        self
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: hourly ? 6 : 7)) { _ in
                    AxisGridLine().foregroundStyle(Theme.border)
                    AxisValueLabel(
                        format: hourly
                            ? .dateTime.hour()
                            : .dateTime.day().month(.abbreviated)
                    )
                    .foregroundStyle(Theme.textMuted)
                }
            }
            .chartLegend(position: .top, alignment: .leading)
    }
}
