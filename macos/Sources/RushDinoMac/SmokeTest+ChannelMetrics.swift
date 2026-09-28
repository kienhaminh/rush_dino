import Foundation
import RushDinoCore

func channelMetricsRoundTrip(_ api: APIClient) async throws {
    let report = try await api.channelMetrics(range: .day, tzOffsetMinutes: 420)
    guard report.range == "24h", report.bucketUnit == "hour", report.timeline.count == 24,
          report.connection.state == "disabled", report.totals.receivedMessages == 0,
          report.totals.replies == 0, report.totals.estimatedCostUsd == 0,
          report.totals.avgResponseMs == nil, report.conversations.isEmpty,
          report.models.isEmpty else {
        throw APIError(message: "channel metrics: fresh Telegram report is inconsistent")
    }
    let week = try await api.channelMetrics(range: .week)
    guard week.bucketUnit == "day", week.timeline.count == 7 else {
        throw APIError(message: "channel metrics: week range did not change buckets")
    }
    var desktopRejected = false
    do {
        _ = try await api.channelMetrics(range: .day, conversationID: "desktop")
    } catch let error as APIError where error.statusCode == 404 {
        desktopRejected = true
    }
    guard desktopRejected else {
        throw APIError(message: "channel metrics: desktop conversation leaked into channel scope")
    }
    if let artifact = ProcessInfo.processInfo.environment["RUSHDINO_SMOKE_ARTIFACT"] {
        let value = try await api.getJSON("/api/channels/telegram/metrics?range=24h&tzOffsetMinutes=420")
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let output = URL(fileURLWithPath: artifact).deletingLastPathComponent().appendingPathComponent("smoke-channel-metrics.json")
        try encoder.encode(value).write(to: output)
    }
    print("smoke: Telegram channel metrics decoded, ranges and desktop isolation ok")
}
