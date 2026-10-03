import Charts
import RushDinoCore
import SwiftUI

/// Received messages and replies per bucket, side by side.
struct TelegramMessagesChart: View {
    let report: ChannelMetricsResponse

    private var points: [TelegramChannelTimelinePoint] {
        report.timeline.compactMap { bucket in
            TelegramMetricsDate.parseBucket(bucket.bucket, hourly: hourly)
                .map { TelegramChannelTimelinePoint(bucket: bucket, date: $0) }
        }
    }

    private var hourly: Bool { report.bucketUnit == "hour" }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Messages and replies")
            ChartLegend(items: [("Received", Theme.Series.teal), ("Replies", Theme.Series.indigo)])
            if points.allSatisfy({ $0.bucket.receivedMessages + $0.bucket.replies == 0 }) {
                Text("No activity in this range.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                Chart {
                    ForEach(points) { point in
                        BarMark(x: .value("Time", point.date, unit: hourly ? .hour : .day), y: .value("Received", point.bucket.receivedMessages))
                            .foregroundStyle(by: .value("Series", "Received"))
                            .position(by: .value("Series", "Received"))
                            .cornerRadius(2)
                        BarMark(x: .value("Time", point.date, unit: hourly ? .hour : .day), y: .value("Replies", point.bucket.replies))
                            .foregroundStyle(by: .value("Series", "Replies"))
                            .position(by: .value("Series", "Replies"))
                            .cornerRadius(2)
                    }
                }
                .chartForegroundStyleScale(["Received": Theme.Series.teal, "Replies": Theme.Series.indigo])
                .quietChartAxes(
                    yMax: ChartScale.nice(Double(points.map { max($0.bucket.receivedMessages, $0.bucket.replies) }.max() ?? 1)),
                    timeFormat: MetricsTimeAxis.format(hourly: hourly)
                )
                .frame(height: 226)
            }
        }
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
