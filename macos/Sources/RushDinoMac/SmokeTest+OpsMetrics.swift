import AppKit
import RushDinoCore
import SwiftUI

/// The Metrics page on every tab, with pinned records, light and dark.
@MainActor
func renderMetricsScenes(_ output: URL, schemes: [(String, ColorScheme, NSAppearance.Name)]) throws {
    let store = OpsFixtures.store()
    store.selection = .settings
    store.settingsSection = .metrics
    store.metricsReport = try OpsMetricsFixtures.report()
    let analytics = store.tokenAnalytics
    analytics.breakdownGroups = try OpsMetricsFixtures.breakdownGroups()
    analytics.options = [
        .model: ["claude-sonnet-5", "gpt-5", "claude-haiku-4-5"], .agent: ["main", "coder", "researcher"],
        .epoch: ["ep_9d03f7c15e28", "ep_c4a8217be03f"], .purpose: ["chat", "tool_loop", "plan_node"],
    ]
    analytics.cohortA = CohortFilter(model: "claude-sonnet-5")
    analytics.cohortB = CohortFilter(model: "gpt-5")
    analytics.comparison = try OpsMetricsFixtures.comparison()
    analytics.bottlenecks = try OpsMetricsFixtures.bottlenecks()
    analytics.epochs = try OpsMetricsFixtures.epochs()
    analytics.epochA = "ep_c4a8217be03f"
    analytics.epochB = "ep_f2760b9ad113"
    analytics.epochDiff = try OpsMetricsFixtures.epochDiff()
    for (name, scheme, appearance) in schemes {
        for section in TokenAnalytics.Section.allCases {
            analytics.section = section
            try snapshot(
                RootView(store: store).environment(\.colorScheme, scheme),
                appearance: appearance, size: NSSize(width: 1180, height: section == .overview ? 1180 : 900),
                to: output.appendingPathComponent("ops-metrics-\(section.rawValue.lowercased())-\(name).png")
            )
        }
    }
    analytics.section = .overview
}

/// Records for the Metrics scenes, decoded from the wire format.
enum OpsMetricsFixtures {
    static func report() throws -> MetricsResponse {
        let days = ["2026-09-25", "2026-09-26", "2026-09-27", "2026-09-28", "2026-09-29", "2026-09-30", "2026-10-01"]
        let calls = [14, 22, 12, 24, 18, 26, 16]
        let buckets = days.enumerated().map { index, day -> String in
            let prompt = [50, 64, 39, 70, 59, 84, 74][index] * 1000
            let out = [3, 7, 7, 9, 7, 11, 11][index] * 1000
            return """
            {"bucket": "\(day)", "llmCalls": \(calls[index]), "promptTokens": \(prompt), "completionTokens": \(out),
             "cacheReadTokens": \(prompt * 57 / 100), "costUsd": \(Double(prompt + out) * 0.000016),
             "avgTtftMs": \([640, 600, 580, 660, 620, 570, 580][index]),
             "avgLatencyMs": \([5200, 4600, 5000, 4400, 4900, 4500, 4600][index]),
             "runs": \([5, 9, 6, 8, 7, 7, 5][index]), "failedRuns": \(index == 3 ? 1 : 0),
             "toolCalls": \([22, 38, 26, 41, 28, 33, 28][index]), "toolErrors": \(index == 4 ? 2 : 0)}
            """
        }
        return try decode("""
        {"range": "7d", "bucketUnit": "day", "since": "2026-09-25T00:00:00Z",
         "totals": {"conversations": 18, "messages": 246, "llmCalls": 132, "promptTokens": 440000,
                    "completionTokens": 55000, "cacheReadTokens": 251000, "totalTokens": 495000,
                    "estimatedCostUsd": 8.74, "serviceCostUsd": 0.12, "unpricedServiceRequests": 0,
                    "avgTtftMs": 607, "avgLatencyMs": 4700, "runs": 47, "failedRuns": 3, "toolCalls": 216,
                    "toolErrors": 4, "workflows": 9, "cronRuns": 26, "logErrors": 2},
         "timeline": [\(buckets.joined(separator: ","))],
         "models": [
           {"provider": "anthropic", "model": "claude-sonnet-5", "calls": 82, "promptTokens": 270000, "completionTokens": 37000, "totalTokens": 307000, "costUsd": 5.1},
           {"provider": "openai", "model": "gpt-5", "calls": 41, "promptTokens": 135000, "completionTokens": 18000, "totalTokens": 153000, "costUsd": 3.2},
           {"provider": "anthropic", "model": "claude-haiku-4-5", "calls": 9, "promptTokens": 33000, "completionTokens": 2000, "totalTokens": 35000, "costUsd": 0.44}],
         "tools": [
           {"name": "exec.process", "calls": 71, "errors": 2, "avgDurationMs": 3000},
           {"name": "fs.read", "calls": 58, "errors": 0, "avgDurationMs": 520},
           {"name": "web.search", "calls": 33, "errors": 1, "avgDurationMs": 6100},
           {"name": "memory.write", "calls": 24, "errors": 0, "avgDurationMs": 400},
           {"name": "knowledge.query", "calls": 17, "errors": 1, "avgDurationMs": 2300}],
         "toolQuality": null, "services": [], "subscriptions": [],
         "runStates": [{"label": "completed", "count": 41}, {"label": "failed", "count": 3}, {"label": "stopped", "count": 2}, {"label": "running", "count": 1}],
         "runKinds": [],
         "workflowStates": [{"label": "completed", "count": 6}, {"label": "running", "count": 1}, {"label": "awaiting_input", "count": 1}, {"label": "failed", "count": 1}],
         "cronStatuses": [{"label": "succeeded", "count": 23}, {"label": "failed", "count": 2}, {"label": "skipped", "count": 1}],
         "logLevels": [{"label": "info", "count": 1840}, {"label": "warn", "count": 12}, {"label": "error", "count": 2}]}
        """)
    }

    private static func figures(
        calls: Int, turns: Int, prompt: Double, completion: Double, cacheRead: Double, hit: Double,
        cost: Double, p50: Double, p95: Double, iterations: Double, toolCalls: Double, failure: Double, parts: [Double]
    ) -> String {
        let names = ["l1Static", "l2Slow", "l3Fast", "toolDefinitions", "history", "ephemeralContext", "toolResults", "unattributed"]
        let breakdown = zip(names, parts).map { "\"\($0)\": \($1)" }.joined(separator: ",")
        return """
        {"calls": \(calls), "turns": \(turns), "toolCalls": \(Int(toolCalls * Double(turns))), "failures": 2,
         "tokens": {"prompt": \(Int(prompt * Double(turns))), "completion": \(Int(completion * Double(turns))), "cacheRead": \(Int(cacheRead * Double(turns))), "cacheWrite": 0},
         "costMicroUsd": \(Int(cost * Double(turns))),
         "tokensPerTurn": {"prompt": \(prompt), "completion": \(completion), "cacheRead": \(cacheRead), "cacheWrite": 0},
         "cacheHitRate": \(hit), "costPerTurnMicroUsd": \(cost), "latencyP50Ms": \(p50), "latencyP95Ms": \(p95),
         "llmIterationsPerTurn": \(iterations), "toolCallsPerTurn": \(toolCalls), "failureRate": \(failure),
         "failureRateByClass": {}, "meanPromptBreakdown": {\(breakdown)}, "sampleTraceIds": []}
        """
    }

    static func breakdownGroups() throws -> [CohortGroup] {
        let rows: [(String, [Double])] = [
            ("2026-09-25", [520, 410, 230, 640, 1620, 190, 880, 90]), ("2026-09-26", [500, 430, 240, 660, 1700, 200, 900, 80]),
            ("2026-09-27", [540, 400, 220, 620, 1500, 180, 840, 100]), ("2026-09-28", [530, 420, 250, 650, 1800, 210, 960, 90]),
            ("2026-09-29", [510, 410, 230, 640, 1650, 190, 870, 85]), ("2026-09-30", [520, 440, 260, 670, 1900, 220, 1000, 95]),
            ("2026-10-01", [525, 415, 235, 645, 1700, 195, 890, 90]),
        ]
        let groups = rows.map { key, parts in
            "{\"key\": \"\(key)\", \"figures\": \(figures(calls: 20, turns: 8, prompt: 4400, completion: 380, cacheRead: 2500, hit: 0.57, cost: 11000, p50: 3900, p95: 9800, iterations: 2.6, toolCalls: 1.8, failure: 0.03, parts: parts))}"
        }
        return try decode("[\(groups.joined(separator: ","))]")
    }

    static func comparison() throws -> CompareResponse {
        let a = figures(
            calls: 312, turns: 120, prompt: 11200, completion: 380, cacheRead: 6384, hit: 0.57, cost: 24100, p50: 3900, p95: 9800,
            iterations: 2.6, toolCalls: 1.8, failure: 0.031, parts: [520, 410, 230, 640, 1620, 190, 880, 90]
        )
        let b = figures(
            calls: 218, turns: 84, prompt: 11870, completion: 350, cacheRead: 6050, hit: 0.48, cost: 26500, p50: 3510, p95: 8330,
            iterations: 2.5, toolCalls: 1.4, failure: 0.025, parts: [520, 410, 230, 736, 1458, 190, 880, 90]
        )
        return try decode("""
        {"rolledUpThrough": "29 Sep", "a": {"figures": \(a)}, "b": {"figures": \(b)},
         "delta": {"calls": -94, "turns": -36,
                   "toolCalls": -60,
                   "tokensPerTurn": {"prompt": 670, "completion": -30, "cacheRead": -334, "cacheWrite": 0},
                   "cacheHitRate": -0.09, "costPerTurnMicroUsd": 2400, "latencyP50Ms": -390, "latencyP95Ms": -1470,
                   "llmIterationsPerTurn": -0.1, "toolCallsPerTurn": -0.4, "failureRate": -0.006, "failureRateByClass": {},
                   "meanPromptBreakdown": {"toolDefinitions": 96, "history": -162}}}
        """)
    }

    static func bottlenecks() throws -> BottlenecksResponse {
        try decode("""
        {"promptParts": [
           {"part": "History", "tokens": 190000, "share": 0.384, "within": null, "traceIds": ["tr_8a41c0d9e3f2"]},
           {"part": "Tool results", "tokens": 61000, "share": 0.124, "within": "exec.process", "traceIds": ["tr_5f9be2a017c4"]},
           {"part": "L1 static", "tokens": 58000, "share": 0.118, "within": null, "traceIds": []}],
         "tools": [
           {"name": "exec.process", "calls": 71, "resultTokens": 213000, "meanResultTokens": 3000, "carriedTokens": 95000, "traceIds": ["tr_5f9be2a017c4"]},
           {"name": "fs.read", "calls": 58, "resultTokens": 301600, "meanResultTokens": 5200, "carriedTokens": 187000, "traceIds": []}],
         "skills": {"note": "Correlation, not cause: turns that read a skill may differ from turns that did not for reasons other than the skill.",
                    "items": [{"name": "release-checklist", "indexEntryTokens": 180, "indexTokens": 23760, "reads": 14, "readTokens": 41000,
                               "turnsWithRead": 14, "turnsWithoutRead": 118, "meanTurnTokensWithRead": 5800, "meanTurnTokensWithoutRead": 4100, "traceIds": []}]},
         "cacheBreaks": [{"conversationId": "conv_8a41c0d9", "agentId": "main", "breaks": 4, "cacheWriteTokensAfter": 61000, "traceIds": []}],
         "loops": [{"traceId": "tr_c3d41a90e7b2", "conversationId": null, "agentId": null, "llmCalls": 17, "toolCalls": 22,
                    "promptTokens": 120000, "completionTokens": 28000, "totalTokens": 148000, "startedAt": "2026-10-01T06:00:00Z"}]}
        """)
    }

    static func epochs() throws -> [EpochListItem] {
        try decode("""
        [{"epochId": "ep_9d03f7c15e28", "digest": "a", "boundAt": "26 Sep, 17:40", "staticTokens": 6710, "skills": 6, "agents": 3},
         {"epochId": "ep_c4a8217be03f", "digest": "b", "boundAt": "29 Sep, 11:05", "staticTokens": 7140, "skills": 6, "agents": 4},
         {"epochId": "ep_f2760b9ad113", "digest": "c", "boundAt": "1 Oct, 08:30", "staticTokens": 6980, "skills": 6, "agents": 4}]
        """)
    }

    static func epochDiff() throws -> EpochDiffResponse {
        let a = figures(
            calls: 40, turns: 16, prompt: 12310, completion: 380, cacheRead: 6400, hit: 0.52, cost: 26800, p50: 3900, p95: 9800,
            iterations: 2.6, toolCalls: 1.8, failure: 0.03, parts: [520, 410, 230, 640, 1620, 190, 880, 90]
        )
        return try decode("""
        {"epochA": "ep_c4a8217be03f", "epochB": "ep_f2760b9ad113", "empty": false,
         "layers": [{"layer": "L2 slow", "changed": true, "tokensA": 3050, "tokensB": 2870,
                     "addedLines": ["Skills index: release-checklist (shorter), memory, web-research"],
                     "removedLines": ["Skills index: release-checklist, memory, web-research"]}],
         "skills": {"added": [], "removed": [], "changed": [{"name": "release-checklist", "tokensA": 1480, "tokensB": 1440, "delta": -40}]},
         "agents": {"added": [], "removed": [], "changed": []},
         "toolDigestChanged": false,
         "staticTokens": {"a": 7140, "b": 6980, "delta": -160},
         "agentPromptTokens": {"a": 2980, "b": 2980, "delta": 0},
         "measured": {"promptTokensPerCall": {"a": 4760, "b": 4630, "delta": -130}, "a": \(a), "b": \(a),
                      "delta": {"calls": 0, "turns": 0, "toolCalls": 0,
                                "tokensPerTurn": {"prompt": -690, "completion": 0, "cacheRead": 0, "cacheWrite": 0},
                                "cacheHitRate": 0.02, "costPerTurnMicroUsd": -1600, "latencyP50Ms": 0, "latencyP95Ms": 0,
                                "llmIterationsPerTurn": 0, "toolCallsPerTurn": 0, "failureRate": 0, "failureRateByClass": {}, "meanPromptBreakdown": {}}}}
        """)
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
