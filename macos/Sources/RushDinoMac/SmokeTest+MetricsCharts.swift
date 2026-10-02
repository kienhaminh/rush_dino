import AppKit
import RushDinoCore
import SwiftUI

extension SmokeTest {
    @MainActor static func metricsChartsReview(_ directory: String) throws {
        let output = URL(fileURLWithPath: directory, isDirectory: true)
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        for count in [0, 1, 10, 20] {
            let names = ["read", "library_search", "tool_search", "glob", "spec", "cron_list", "project", "agent_team", "bash", "request_user_input"]
            var tools: [[String: Any]] = []
            for index in 0..<count {
                let name = index < names.count ? names[index] : "long_tool_name_\(index)"
                let calls = max(1, 20 - index)
                let duration: Double = index == 9 ? 160_100 : Double(index * 100)
                tools.append(["name": name, "calls": calls, "errors": index == 2 ? 3 : 0, "avgDurationMs": duration])
            }
            let totals = Dictionary(uniqueKeysWithValues: ["conversations", "messages", "llmCalls", "promptTokens", "completionTokens", "cacheReadTokens", "totalTokens", "estimatedCostUsd", "serviceCostUsd", "unpricedServiceRequests", "runs", "failedRuns", "toolCalls", "toolErrors", "plans", "cronRuns", "logErrors"].map { ($0, 0) })
            let payload: [String: Any] = ["range": "7d", "bucketUnit": "day", "since": "2026-10-01", "totals": totals,
                "timeline": [], "models": [], "tools": tools, "services": [], "subscriptions": [],
                "runStates": [], "runKinds": [], "planStates": [], "cronStatuses": [],
                "logLevels": count == 0 ? [] : [["label": "info", "count": 1]]]
            let report = try JSONDecoder().decode(MetricsResponse.self, from: JSONSerialization.data(withJSONObject: payload))
            for width in [360, 1180] {
                for (name, appearance, scheme) in [("light", NSAppearance.Name.aqua, ColorScheme.light), ("dark", .darkAqua, .dark)] {
                    let view = LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 16, alignment: .topLeading)], spacing: 16) {
                        MetricsBreakdownCharts(report: report)
                    }
                    .padding(20)
                    .frame(width: CGFloat(width))
                    .background(Theme.canvas)
                    .environment(\.colorScheme, scheme)
                    try snapshot(view, appearance: appearance, size: nil,
                                 to: output.appendingPathComponent("charts-\(count)-\(width)-\(name).png"))
                }
            }
        }
        try Data("Rendered 0, 1, 10 and 20 tool rows at 360/1180 widths in both appearances.\n".utf8)
            .write(to: output.appendingPathComponent("results.txt"))
        print("smoke: metrics chart layout screenshots \(directory)")
    }
}
