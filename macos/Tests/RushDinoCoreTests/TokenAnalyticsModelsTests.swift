import Foundation
import XCTest
@testable import RushDinoCore

/// Fixtures are artifacts of the server E2E tests `metrics_compare`,
/// `metrics_bottlenecks` and `epoch_diff`.
final class TokenAnalyticsModelsTests: XCTestCase {
    private func fixture<T: Decodable>(_ name: String, as type: T.Type) throws -> T {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(T.self, from: Data(contentsOf: url))
    }

    func testCompareDecodesBothCohortsAndTheirDelta() throws {
        let response = try fixture("metrics_compare", as: CompareResponse.self)
        let a = try XCTUnwrap(response.a?.figures)
        let b = try XCTUnwrap(response.b?.figures)
        let delta = try XCTUnwrap(response.delta)
        XCTAssertEqual(a.turns, 2)
        XCTAssertEqual(b.calls, 4)
        XCTAssertEqual(b.toolCalls, 2)
        XCTAssertEqual(a.tokensPerTurn.prompt, 1_200)
        XCTAssertEqual(delta.tokensPerTurn.prompt, 2_800)
        XCTAssertEqual(delta.tokensPerTurn.cacheRead, -400)
        XCTAssertEqual(try XCTUnwrap(delta.cacheHitRate), -1.0 / 3.0, accuracy: 1e-9)
        XCTAssertFalse(a.sampleTraceIds.isEmpty)
        XCTAssertNil(response.groups)
        XCTAssertEqual(a.promptBreakdownTotals["l1Static"], a.meanPromptBreakdown["l1Static"].map { $0 * 2 })

        XCTAssertEqual(DeltaFormat.tokens(delta.tokensPerTurn.prompt), "+2,800")
        XCTAssertEqual(DeltaFormat.tokens(delta.tokensPerTurn.cacheRead), "−400")
        XCTAssertEqual(DeltaFormat.points(delta.cacheHitRate), "−33.3 pp")
        XCTAssertEqual(DeltaFormat.decimal(delta.llmIterationsPerTurn), "+1")
        XCTAssertEqual(DeltaFormat.microUsd(delta.costPerTurnMicroUsd), "+$0.0084")
        XCTAssertEqual(DeltaFormat.isImprovement(delta.tokensPerTurn.prompt), false)
        XCTAssertEqual(DeltaFormat.isImprovement(delta.cacheHitRate, lowerIsBetter: false), false)
    }

    func testGroupedCompareDecodesOneGroupPerModel() throws {
        let response = try fixture("metrics_compare_grouped", as: CompareResponse.self)
        XCTAssertEqual(response.groupBy, "model")
        XCTAssertEqual(response.groups?.map(\.id).sorted(), ["gpt-4.1", "gpt-4.1-mini"])
        XCTAssertNil(response.delta)
    }

    func testEmptyCohortDecodesZeroCountsAndNullRates() throws {
        let response = try fixture("metrics_compare_empty", as: CompareResponse.self)
        let a = try XCTUnwrap(response.a?.figures)
        XCTAssertEqual(a.calls, 0)
        XCTAssertEqual(a.turns, 0)
        XCTAssertNil(a.cacheHitRate)
        XCTAssertNil(a.tokensPerTurn.prompt)
        XCTAssertTrue(a.meanPromptBreakdown.isEmpty)
        XCTAssertNil(response.delta?.tokensPerTurn.prompt)
        XCTAssertEqual(DeltaFormat.tokens(response.delta?.tokensPerTurn.prompt), "—")
        XCTAssertEqual(DeltaFormat.points(response.delta?.cacheHitRate), "—")
        XCTAssertEqual(DeltaFormat.milliseconds(response.delta?.latencyP50Ms), "—")
        XCTAssertNil(DeltaFormat.isImprovement(response.delta?.failureRate))
    }

    func testBottlenecksDecodeWithTraceLinks() throws {
        let ranked = try fixture("metrics_bottlenecks", as: BottlenecksResponse.self)
        XCTAssertEqual(ranked.tools.first?.name, "web_fetch")
        XCTAssertEqual(ranked.tools.first?.carriedTokens, ranked.tools.first?.resultTokens)
        XCTAssertEqual(ranked.skills.items.first?.name, "release-notes")
        XCTAssertTrue(ranked.skills.note.hasPrefix("Correlation, not cause"))
        XCTAssertEqual(ranked.cacheBreaks.first?.conversationId, "desktop")
        XCTAssertEqual(ranked.promptParts.first { $0.part == "skillIndex" }?.within, "l2Slow")
        let links = ranked.promptParts.map(\.traceIds) + ranked.tools.map(\.traceIds)
            + ranked.skills.items.map(\.traceIds) + ranked.cacheBreaks.map(\.traceIds)
        XCTAssertTrue(links.allSatisfy { !$0.isEmpty })
        XCTAssertEqual(ranked.loops.first?.toolCalls, 2)
    }

    func testEpochDiffAndHistoryDecode() throws {
        let diff = try fixture("epoch_diff", as: EpochDiffResponse.self)
        XCTAssertFalse(diff.empty)
        XCTAssertEqual(diff.skills.changed.map(\.name), ["diff-probe"])
        XCTAssertGreaterThan(diff.skills.changed[0].delta, 0)
        XCTAssertEqual(diff.staticTokens.delta, diff.staticTokens.b - diff.staticTokens.a)
        XCTAssertEqual(diff.layers.filter(\.changed).map(\.layer), ["l2Slow"])
        XCTAssertFalse(diff.toolDigestChanged)
        XCTAssertNotNil(diff.measured?.promptTokensPerCall.delta)
        XCTAssertEqual(DeltaFormat.tokens(Double(diff.staticTokens.delta)), "+\(diff.staticTokens.delta)")

        let history = try fixture("epoch_history", as: EpochListResponse.self)
        XCTAssertEqual(history.items.map(\.epochId), [diff.epochA, diff.epochB])
        XCTAssertLessThan(history.items[0].boundAt, history.items[1].boundAt)
    }

    func testQueriesPrefixCohortsAndEncodeValues() {
        let shared = CohortFilter(purposes: ["chat", "tool_loop"])
        let path = MetricsQueries.compare(
            shared: shared,
            a: CohortFilter(model: "gpt-4.1-mini"),
            b: CohortFilter(model: "gpt-4.1", agentId: "software engineer")
        )
        XCTAssertEqual(
            path,
            "/api/metrics/compare?purpose=chat%2Ctool_loop&a.model=gpt-4.1-mini&b.model=gpt-4.1&b.agentId=software%20engineer"
        )
        XCTAssertEqual(
            MetricsQueries.groups(by: .epoch, filter: CohortFilter(conversationId: "desktop")),
            "/api/metrics/compare?conversationId=desktop&groupBy=epoch"
        )
        XCTAssertEqual(MetricsQueries.bottlenecks(filter: CohortFilter()), "/api/metrics/bottlenecks")
        let from = Date(timeIntervalSince1970: 1_790_000_000)
        XCTAssertEqual(
            MetricsQueries.bottlenecks(filter: CohortFilter(model: "", from: from)),
            "/api/metrics/bottlenecks?from=\(APIClient.pathSegment(from.ISO8601Format()))"
        )
    }

    func testDeltaFormatSignsAndRounds() {
        XCTAssertEqual(DeltaFormat.tokens(0.4), "0")
        XCTAssertEqual(DeltaFormat.tokens(-1_234_567), "−1,234,567")
        XCTAssertEqual(DeltaFormat.decimal(-1.5), "−1.5")
        XCTAssertEqual(DeltaFormat.decimal(0.04), "0")
        XCTAssertEqual(DeltaFormat.points(0.125), "+12.5 pp")
        XCTAssertEqual(DeltaFormat.points(0), "0 pp")
        XCTAssertEqual(DeltaFormat.microUsd(-2_500), "−$0.0025")
        XCTAssertEqual(DeltaFormat.milliseconds(12), "+12 ms")
        XCTAssertEqual(DeltaFormat.isImprovement(-3), true)
        XCTAssertEqual(DeltaFormat.isImprovement(3), false)
        XCTAssertNil(DeltaFormat.isImprovement(0))
    }

    func testRangeStartsAtItsWindow() {
        let now = Date(timeIntervalSince1970: 1_790_000_000)
        XCTAssertEqual(MetricsRange.day.since(now), now.addingTimeInterval(-86_400))
        XCTAssertEqual(MetricsRange.month.since(now), now.addingTimeInterval(-30 * 86_400))
    }
}
