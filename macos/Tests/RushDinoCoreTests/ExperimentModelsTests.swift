import Foundation
import XCTest
@testable import RushDinoCore

/// Fixtures are artifacts of the server E2E tests `trial_results`,
/// `experiment_variants`, `experiment_stop`, `trial_workspace` and
/// `variant_promotion`; `experiment_results` adds a no-project input whose
/// only Trial was stopped before it ran.
final class ExperimentModelsTests: XCTestCase {
    private func fixture<T: Decodable>(_ name: String, as type: T.Type = T.self) throws -> T {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(T.self, from: Data(contentsOf: url))
    }

    func testResultsDecodeFiguresDiffsVerdictAndJudgements() throws {
        let results: ExperimentResults = try fixture("experiment_results")
        XCTAssertEqual(results.variants.count, 2)
        let first = try XCTUnwrap(results.inputs.first)
        XCTAssertNotNil(first.input.projectId)
        let trial = try XCTUnwrap(first.trials.first)
        XCTAssertEqual(trial.trial.status, .completed)
        XCTAssertEqual(trial.figures.calls, 2)
        XCTAssertEqual(trial.figures.toolCalls, 1)
        XCTAssertFalse(trial.figures.meanPromptBreakdown.isEmpty)
        let diff = try XCTUnwrap(trial.diff)
        XCTAssertEqual(diff.filesChanged, diff.files.count)
        XCTAssertEqual(diff.files.first?.linesAdded, 2)
        XCTAssertNotNil(diff.applyPreview)
        XCTAssertEqual(first.variants.first?.spread["costMicroUsd"]?.n, 1)

        let verdict = try XCTUnwrap(first.verdict)
        XCTAssertEqual(verdict.winnerVariantId.map { id in first.variants.contains { $0.variantId == id } }, true)
        XCTAssertEqual(first.trial(try XCTUnwrap(verdict.winnerTrialId))?.trial.variantId, verdict.winnerVariantId)
        let judgement = try XCTUnwrap(first.judgements.first)
        XCTAssertEqual(judgement.status, "completed")
        XCTAssertNil(judgement.flag)
    }

    func testStoppedTrialWithoutProjectDecodesWithoutDiffOrOutput() throws {
        let results: ExperimentResults = try fixture("experiment_results")
        let stopped = try XCTUnwrap(results.inputs.first { $0.input.projectId == nil })
        let trial = try XCTUnwrap(stopped.trials.first)
        XCTAssertEqual(trial.trial.status, .stopped)
        XCTAssertNil(trial.trial.output)
        XCTAssertNil(trial.diff)
        XCTAssertNil(trial.durationMs)
        XCTAssertNil(trial.figures.cacheHitRate)
        XCTAssertTrue(stopped.variants[0].spread.isEmpty)
    }

    func testTrialsProgressAfterAStop() throws {
        let response: TrialsResponse = try fixture("trials_stopped")
        XCTAssertTrue(response.finished)
        XCTAssertEqual(response.completedCount, 1)
        let stopped = response.trials.filter { $0.status == .stopped }
        XCTAssertEqual(stopped.count, 2)
        XCTAssertTrue(stopped.allSatisfy { $0.error == "operator_stopped" })
        XCTAssertNil(stopped.first?.workspaceRefusal)
    }

    func testUnknownTrialStatusIsFinished() throws {
        let status = try JSONDecoder().decode(TrialStatus.self, from: Data(#""paused""#.utf8))
        XCTAssertEqual(status, .other("paused"))
        XCTAssertTrue(status.isFinished)
        XCTAssertFalse(try JSONDecoder().decode(TrialStatus.self, from: Data(#""running""#.utf8)).isFinished)
    }

    func testVariantSavedDecodesDeltas() throws {
        let saved: VariantSaved = try fixture("variant_saved")
        XCTAssertFalse(saved.created)
        XCTAssertLessThan(saved.deltaFromDefault.total, 0, "a skill and tool subset trims the prompt")
        XCTAssertEqual(saved.deltaFromDefault.parts.count, 6)
        XCTAssertLessThan(try XCTUnwrap(saved.deltas.first?.tokens.total), 0)
        XCTAssertEqual(saved.variant.spec.compaction.threshold, 0.75)

        let view: ExperimentView = try fixture("experiment_view")
        XCTAssertEqual(view.activeVariants.count, view.variants.filter { $0.archivedAt == nil }.count)
    }

    func testVerdictSavedCarriesTheOffer() throws {
        let saved: VerdictSaved = try fixture("verdict_saved")
        XCTAssertEqual(saved.offer?.trialId, saved.verdict.winnerTrialId)
        XCTAssertEqual(saved.offer?.promoteVariantId, saved.verdict.winnerVariantId)
        XCTAssertEqual(saved.offer?.applyPreview?.applied, ["notes.md"])
    }

    func testPromotionSummarisesChanges() throws {
        let promotion: Promotion = try fixture("promotion_applied")
        XCTAssertEqual(promotion.tier, "low")
        XCTAssertEqual(promotion.status, "applied")
        XCTAssertNotNil(promotion.liveDigest)
        XCTAssertEqual(promotion.changes.map(\.summary), ["Skills: −plan-orchestration", "User preferences (USER.md)"])
    }

    func testWorkspaceRefusalParsesTheServerMessage() throws {
        let body: JSONValue = try fixture("workspace_refused")
        XCTAssertEqual(body["code"]?.stringValue, WorkspaceRefusal.code)
        let refusal = try XCTUnwrap(WorkspaceRefusal(message: try XCTUnwrap(body["error"]?.stringValue)))
        XCTAssertEqual(refusal, WorkspaceRefusal(message: "x has 3 files and 26 bytes; the limit is 2 files and 1073741824 bytes"))
        XCTAssertEqual(refusal.files, 3)
        XCTAssertEqual(refusal.bytes, 26)
        XCTAssertEqual(refusal.maxFiles, 2)
        XCTAssertEqual(refusal.maxBytes, 1 << 30)
        XCTAssertTrue(refusal.summary.contains("limit 2 files"))
        let spaced = WorkspaceRefusal(message: "workspace_too_large: /tmp/a has b/c has 5 files and 9 bytes; the limit is 1 files and 2 bytes")
        XCTAssertEqual(spaced?.files, 5)
        XCTAssertNil(WorkspaceRefusal(message: "operator_stopped"))
        XCTAssertNil(WorkspaceRefusal(message: "workspace_too_large: unreadable"))
    }

    func testRefusedWorkspaceKeepsOnlyItsOwnDetail() throws {
        let body = try XCTUnwrap(Bundle.module.url(forResource: "workspace_refused", withExtension: "json", subdirectory: "Fixtures"))
        XCTAssertEqual(APIError.code(from: try Data(contentsOf: body)), WorkspaceRefusal.code)
        XCTAssertEqual(APIError.code(from: Data(#"{"error": "variant_in_use: var_1 is used"}"#.utf8)), "variant_in_use")
    }
}
