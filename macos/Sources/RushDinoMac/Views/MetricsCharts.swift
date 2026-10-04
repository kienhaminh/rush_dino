import Charts
import RushDinoCore
import SwiftUI

/// Tokens per bucket, stacked as cached input, input and output.
struct TokenUsageChart: View {
    let report: MetricsResponse

    private var points: [TimelinePoint] { TimelinePoint.parse(report) }
    private var hourly: Bool { report.bucketUnit == "hour" }
    private static let cached = Theme.Series.sky.opacity(0.55)

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Token usage")
            ChartLegend(items: [("Cached input", Self.cached), ("Input", Theme.Series.teal), ("Output", Theme.Series.amber)])
            if report.totals.totalTokens == 0 {
                Text("No activity in this range.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                Chart {
                    ForEach(points) { point in
                        ForEach(point.tokenSegments, id: \.name) { segment in
                            BarMark(
                                x: .value("Time", point.date, unit: hourly ? .hour : .day),
                                y: .value("Tokens", segment.value),
                                width: .ratio(0.55)
                            )
                            .foregroundStyle(by: .value("Kind", segment.name))
                        }
                    }
                }
                .chartForegroundStyleScale(["Cached input": Self.cached, "Input": Theme.Series.teal, "Output": Theme.Series.amber])
                .quietChartAxes(
                    yMax: ChartScale.nice(points.map { $0.tokenSegments.reduce(0) { $0 + $1.value } }.max() ?? 1),
                    timeFormat: MetricsTimeAxis.format(hourly: hourly), valueFormat: { MetricsFormat.compact(Int($0)) }
                )
                .frame(height: 240)
            }
        }
    }
}

/// Average full-response and first-token latency per bucket.
struct LatencyChart: View {
    let report: MetricsResponse

    private var points: [TimelinePoint] { TimelinePoint.parse(report) }
    private var hourly: Bool { report.bucketUnit == "hour" }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Latency")
            ChartLegend(items: [("Full response", Theme.Series.indigo), ("First token", Theme.Series.teal)])
            if points.allSatisfy({ $0.latency.isEmpty }) {
                Text("No activity in this range.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                Chart {
                    ForEach(points) { point in
                        ForEach(point.latency, id: \.name) { series in
                            LineMark(x: .value("Time", point.date), y: .value("ms", series.value))
                                .foregroundStyle(by: .value("Series", series.name))
                                .interpolationMethod(.monotone)
                                .lineStyle(StrokeStyle(lineWidth: 1.75, lineCap: .round, lineJoin: .round))
                            if point.id == points.last?.id {
                                PointMark(x: .value("Time", point.date), y: .value("ms", series.value))
                                    .foregroundStyle(by: .value("Series", series.name))
                                    .symbolSize(28)
                            }
                        }
                    }
                }
                .chartForegroundStyleScale(["Full response": Theme.Series.indigo, "First token": Theme.Series.teal])
                .quietChartAxes(
                    yMax: ChartScale.nice(points.flatMap { $0.latency.map(\.value) }.max() ?? 1000, steps: [1, 2, 3, 4, 5, 6, 8, 10]),
                    timeFormat: MetricsTimeAxis.format(hourly: hourly), valueFormat: { MetricsFormat.duration($0) }
                )
                .frame(height: 240)
            }
        }
    }
}

enum MetricsTimeAxis {
    static func format(hourly: Bool) -> Date.FormatStyle {
        hourly ? .dateTime.hour(.twoDigits(amPM: .omitted)).minute() : .dateTime.day().month(.abbreviated)
    }
}

/// The most-called tools, each a bar of successful calls and failed calls.
struct TopToolsList: View {
    let tools: [ToolMetrics]

    var body: some View {
        let largest = Double(max(tools.map(\.calls).max() ?? 1, 1))
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Top tools")
            if tools.isEmpty {
                RowNote(text: "No tool calls in this range.")
            }
            ForEach(tools) { tool in
                HStack(spacing: 10) {
                    Text(tool.name)
                        .font(.system(size: 12, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .layoutPriority(1)
                    GeometryReader { geometry in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Theme.selection)
                            HStack(spacing: 0) {
                                Rectangle().fill(Theme.Series.teal)
                                    .frame(width: geometry.size.width * Double(tool.calls - tool.errors) / largest)
                                Rectangle().fill(Theme.danger)
                                    .frame(width: geometry.size.width * Double(tool.errors) / largest)
                            }
                            .clipShape(Capsule())
                        }
                    }
                    .frame(height: 6)
                    .frame(minWidth: 36)
                    Text("\(tool.calls)")
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(Theme.text)
                }
                .frame(minHeight: 28)
                .help(tool.avgDurationMs.map { "Average \(MetricsFormat.duration($0))" } ?? "")
            }
            ChartLegend(items: [("OK", Theme.Series.teal), ("Error", Theme.danger)]).padding(.top, 8)
        }
    }
}

/// Tokens per model with each model's share of the total.
struct TokensByModelList: View {
    let models: [ModelMetrics]

    private static let tints: [Color] = [Theme.Series.indigo, Theme.Series.teal, Theme.Series.sky, Theme.Series.amber, Theme.Series.pink]

    var body: some View {
        let total = max(models.reduce(0) { $0 + $1.totalTokens }, 1)
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Tokens by model")
            if models.isEmpty {
                RowNote(text: "No model calls in this range.")
            }
            ForEach(Array(models.enumerated()), id: \.element.id) { index, model in
                HStack(spacing: 10) {
                    Text(model.model)
                        .font(.system(size: 12, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .layoutPriority(1)
                    GeometryReader { geometry in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Theme.selection)
                            Capsule()
                                .fill(Self.tints[index % Self.tints.count])
                                .frame(width: geometry.size.width * Double(model.totalTokens) / Double(total))
                        }
                    }
                    .frame(height: 6)
                    .frame(minWidth: 36)
                    Text(MetricsFormat.compact(model.totalTokens))
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(Theme.text)
                    Text(MetricsFormat.percent(model.totalTokens, of: total))
                        .font(.system(size: 12))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                        .frame(minWidth: 38, alignment: .trailing)
                }
                .frame(minHeight: 28)
            }
        }
    }
}

/// Counts per state or level, one block under another.
struct StateCountsColumn: View {
    let blocks: [(title: String, items: [LabelCount])]

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                SectionHeading(title: block.title, topPadding: index == 0 ? 0 : 22)
                if block.items.isEmpty {
                    RowNote(text: "None in this range.")
                }
                ForEach(block.items) { item in
                    LabelValueRow(
                        label: item.label.replacingOccurrences(of: "_", with: " ").capitalized,
                        value: item.count.formatted(),
                        tone: Self.tone(item.label)
                    )
                }
            }
        }
    }

    private static func tone(_ label: String) -> Tone? {
        switch label.lowercased() {
        case "failed", "error", "aborted": .danger
        case "awaiting_approval", "awaiting_input", "waiting_for_input", "warn", "warning": .attention
        default: nil
        }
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

    var tokenSegments: [Value] {
        let cached = min(bucket.cacheReadTokens, bucket.promptTokens)
        return [
            Value(name: "Cached input", value: Double(cached)),
            Value(name: "Input", value: Double(bucket.promptTokens - cached)),
            Value(name: "Output", value: Double(bucket.completionTokens)),
        ]
    }

    var latency: [Value] {
        [
            bucket.avgLatencyMs.map { Value(name: "Full response", value: $0) },
            bucket.avgTtftMs.map { Value(name: "First token", value: $0) },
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
