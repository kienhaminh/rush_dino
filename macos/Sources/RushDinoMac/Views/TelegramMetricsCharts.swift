import Charts
import RushDinoCore
import SwiftUI

struct TelegramMetricsTimelineCharts: View {
    let report: ChannelMetricsResponse

    private var points: [TelegramChannelTimelinePoint] {
        report.timeline.compactMap { bucket in
            TelegramMetricsDate.parseBucket(bucket.bucket, hourly: report.bucketUnit == "hour")
                .map { TelegramChannelTimelinePoint(bucket: bucket, date: $0) }
        }
    }

    private var hourly: Bool { report.bucketUnit == "hour" }
    private var costTitle: String {
        report.totals.estimatedCostUsd != nil && report.totals.unpricedCalls + report.totals.subscriptionCalls > 0
            ? "Estimated cost · partial" : "Estimated cost"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 16, alignment: .topLeading)], spacing: 16) {
                timelineCard(
                    "Activity",
                    empty: points.allSatisfy { $0.bucket.receivedMessages + $0.bucket.replies == 0 },
                    emptyText: "No activity in this range."
                ) {
                    Chart {
                        ForEach(points) { point in
                            LineMark(x: .value("Time", point.date), y: .value("Messages", point.bucket.receivedMessages))
                                .foregroundStyle(by: .value("Activity", "Received"))
                                .interpolationMethod(.monotone)
                            PointMark(x: .value("Time", point.date), y: .value("Messages", point.bucket.receivedMessages))
                                .foregroundStyle(by: .value("Activity", "Received"))
                                .symbolSize(16)
                            LineMark(x: .value("Time", point.date), y: .value("Replies", point.bucket.replies))
                                .foregroundStyle(by: .value("Activity", "Replies"))
                                .interpolationMethod(.monotone)
                            PointMark(x: .value("Time", point.date), y: .value("Replies", point.bucket.replies))
                                .foregroundStyle(by: .value("Activity", "Replies"))
                                .symbolSize(16)
                        }
                    }
                    .chartForegroundStyleScale(["Received": Theme.accent, "Replies": Theme.teal])
                    .timeAxis(hourly: hourly)
                }

                timelineCard(
                    "Tokens",
                    empty: points.allSatisfy { $0.bucket.totalTokens == 0 },
                    emptyText: "No recorded tokens in this range."
                ) {
                    Chart {
                        ForEach(points) { point in
                            BarMark(
                                x: .value("Time", point.date, unit: hourly ? .hour : .day),
                                y: .value("Tokens", point.bucket.totalTokens)
                            )
                            .foregroundStyle(Theme.sky)
                        }
                    }
                    .timeAxis(hourly: hourly)
                }

                timelineCard(
                    costTitle,
                    empty: report.totals.estimatedCostUsd == nil,
                    emptyText: report.totals.llmCalls == 0
                        ? "No recorded LLM usage in this range."
                        : "No priced calls in this range. Usage may be unpriced or subscription billed."
                ) {
                    Chart(points.filter { $0.bucket.estimatedCostUsd != nil }) { point in
                        AreaMark(
                            x: .value("Time", point.date, unit: hourly ? .hour : .day),
                            y: .value("USD", point.bucket.estimatedCostUsd ?? 0)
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
                            x: .value("Time", point.date, unit: hourly ? .hour : .day),
                            y: .value("USD", point.bucket.estimatedCostUsd ?? 0)
                        )
                        .foregroundStyle(Theme.amber)
                        .interpolationMethod(.monotone)
                    }
                    .chartYAxis {
                        AxisMarks { value in
                            AxisGridLine().foregroundStyle(Theme.border)
                            AxisValueLabel {
                                if let amount = value.as(Double.self) {
                                    Text(amount, format: .currency(code: "USD").precision(.fractionLength(0...4)))
                                }
                            }
                        }
                    }
                    .timeAxis(hourly: hourly)
                }
            }
            Meta(text: "Estimated from recorded model calls. Additional model and tool usage may not be included.")
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func timelineCard<Content: View>(
        _ title: String,
        empty: Bool,
        emptyText: String,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: title)
            if empty {
                Meta(text: emptyText)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
            } else {
                content()
            }
        }
        .frame(height: 228, alignment: .top)
        .padding(16)
        .card(fill: Theme.surface)
    }
}

private struct TelegramChannelTimelinePoint: Identifiable {
    let bucket: ChannelMetricsBucket
    let date: Date

    var id: String { bucket.id }
}

enum TelegramMetricsDate {
    static func parseBucket(_ value: String, hourly: Bool) -> Date? {
        let formats = [
            "yyyy-MM-dd'T'HH:mm:ss.SSSXXXXX",
            "yyyy-MM-dd'T'HH:mm:ssXXXXX",
            "yyyy-MM-dd'T'HH:mmXXXXX",
            "yyyy-MM-dd'T'HH:mm:ss",
            "yyyy-MM-dd'T'HH:mm",
            "yyyy-MM-dd",
        ]
        for format in formats {
            let formatter = DateFormatter()
            formatter.locale = Locale(identifier: "en_US_POSIX")
            formatter.timeZone = .current
            formatter.dateFormat = format
            if let date = formatter.date(from: value) { return date }
        }
        if hourly, let date = ISO8601DateFormatter().date(from: value) { return date }
        return nil
    }

    static func display(_ value: String?) -> String {
        guard let value else { return "Not recorded" }
        let fractionalFormatter = ISO8601DateFormatter()
        fractionalFormatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let standardFormatter = ISO8601DateFormatter()
        guard let date = fractionalFormatter.date(from: value) ?? standardFormatter.date(from: value) else {
            return value
        }
        let displayFormatter = DateFormatter()
        displayFormatter.locale = Locale(identifier: "en_US_POSIX")
        displayFormatter.timeZone = .current
        displayFormatter.dateStyle = .medium
        displayFormatter.timeStyle = .short
        return displayFormatter.string(from: date)
    }
}

private extension View {
    func timeAxis(hourly: Bool) -> some View {
        self
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: hourly ? 6 : 7)) { value in
                    AxisGridLine().foregroundStyle(Theme.border)
                    AxisValueLabel {
                        if let date = value.as(Date.self) {
                            Text(date, format: hourly ? .dateTime.hour() : .dateTime.day().month(.abbreviated))
                        }
                    }
                    .foregroundStyle(Theme.textMuted)
                }
            }
            .chartLegend(position: .top, alignment: .leading)
    }
}
