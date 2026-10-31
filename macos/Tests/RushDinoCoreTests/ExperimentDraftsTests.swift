import Foundation
import XCTest
@testable import RushDinoCore

/// The Variant editor's request must match the server's `deny_unknown_fields`
/// shape exactly, and leave untouched fields to the live defaults.
final class ExperimentDraftsTests: XCTestCase {
    private let live = CompactionSettings(maxContextTokens: 200_000, threshold: 0.75, keepRecent: 0.4)
    private let skills = ["alpha-notes", "beta-research", "workflow-orchestration"]
    private let tools = ["read", "request_user_input", "skill_load", "skill_search", "web_fetch", "write"]

    private func keys(_ value: JSONValue?) -> Set<String> { Set(value?.objectValue?.keys ?? [:].keys) }

    func testUntouchedDraftSendsOnlyNameAndModel() {
        var draft = VariantDraft(name: "  Baseline ")
        draft.profileId = "mock-a"
        XCTAssertEqual(draft.body, .object(["name": .string("Baseline"), "spec": .object(["profileId": .string("mock-a")])]))
        XCTAssertNil(draft.validationError(live: live))
    }

    func testEveryEditedFieldUsesTheServerKeys() {
        var draft = VariantDraft(name: "Everything")
        draft.profileId = "mock-b"
        draft.model = "gpt-6-sol"
        draft.setAgentPrompt("Be brief.", live: "Be thorough.")
        draft.setUserPreferences("Numbers first.", live: nil)
        draft.toggle(skill: "beta-research", available: skills)
        draft.toggle(tool: "web_fetch", available: tools)
        draft.maxContextTokens = 64_000
        draft.threshold = 0.6
        draft.keepRecent = 0.3
        let body = draft.body
        XCTAssertEqual(keys(body), ["name", "spec"])
        XCTAssertEqual(keys(body["spec"]), ["profileId", "model", "prompt", "skills", "tools", "compaction"])
        XCTAssertEqual(keys(body["spec"]?["prompt"]), ["agentPrompt", "userPreferences"])
        XCTAssertEqual(keys(body["spec"]?["compaction"]), ["maxContextTokens", "threshold", "keepRecent"])
        XCTAssertEqual(body["spec"]?["skills"], .array([.string("alpha-notes"), .string("workflow-orchestration")]))
        XCTAssertEqual(body["spec"]?["tools"], .array([.string("read"), .string("write")]))
        XCTAssertNil(body["spec"]?["agents"])
        XCTAssertNil(draft.validationError(live: live))
    }

    func testPrefilledPromptLeftAsLiveIsNotSent() {
        var draft = VariantDraft(name: "Same prompt")
        draft.setAgentPrompt("Live prompt", live: "Live prompt")
        draft.setUserPreferences("", live: nil)
        XCTAssertNil(draft.body["spec"]?["prompt"])
        draft.setAgentPrompt("Edited", live: "Live prompt")
        XCTAssertEqual(draft.body["spec"]?["prompt"]?["agentPrompt"], .string("Edited"))
        draft.setAgentPrompt("Live prompt", live: "Live prompt")
        XCTAssertNil(draft.agentPrompt)
    }

    func testTogglingBackToEverySkillMeansAll() {
        var draft = VariantDraft(name: "Skills")
        XCTAssertTrue(draft.includes(skill: "alpha-notes"))
        draft.toggle(skill: "alpha-notes", available: skills)
        XCTAssertFalse(draft.includes(skill: "alpha-notes"))
        XCTAssertEqual(draft.skills, ["beta-research", "workflow-orchestration"])
        draft.toggle(skill: "alpha-notes", available: skills)
        XCTAssertNil(draft.skills, "all skills again is the live default")
    }

    func testToolPickerNeverOffersBlockedTools() {
        XCTAssertEqual(VariantDraft.offeredTools(tools), ["read", "web_fetch", "write"])
        var draft = VariantDraft(name: "Tools")
        draft.toggle(tool: "read", available: tools)
        XCTAssertEqual(draft.tools, ["web_fetch", "write"])
        draft.toggle(tool: "read", available: tools)
        XCTAssertNil(draft.tools)
        draft.tools = ["read", "skill_load"]
        XCTAssertEqual(draft.validationError(live: live), "Blocked in Trials: skill_load.")
    }

    func testCompactionRulesMirrorTheServer() {
        var draft = VariantDraft(name: "Compaction")
        draft.maxContextTokens = 999
        XCTAssertNotNil(draft.validationError(live: live))
        draft.maxContextTokens = 1_000
        draft.threshold = 1.2
        XCTAssertNotNil(draft.validationError(live: live))
        draft.threshold = 0.35
        XCTAssertNotNil(draft.validationError(live: live), "live keepRecent 0.4 is not below 0.35")
        draft.keepRecent = 0.2
        XCTAssertNil(draft.validationError(live: live))
        draft.keepRecent = 0
        XCTAssertNotNil(draft.validationError(live: live))
        XCTAssertEqual(VariantDraft(name: " ").validationError(live: live), "Name the Variant.")
    }

    func testEditingReplacesUnusedAndCopiesUsedVariants() throws {
        let url = try XCTUnwrap(Bundle.module.url(forResource: "variant_saved", withExtension: "json", subdirectory: "Fixtures"))
        let variant = try JSONDecoder().decode(VariantSaved.self, from: Data(contentsOf: url)).variant
        let edit = VariantDraft(editing: variant)
        XCTAssertEqual(edit.replacing, variant.id)
        XCTAssertEqual(edit.name, variant.name)
        XCTAssertEqual(edit.skills, Set(variant.spec.skills))
        XCTAssertEqual(edit.body["spec"]?["profileId"], .string(variant.spec.model.profileId))

        var used = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: url))["variant"]!.objectValue!
        used["usedAt"] = .string("2026-09-27T00:00:00Z")
        let usedVariant = try JSONDecoder().decode(VariantView.self, from: JSONEncoder().encode(JSONValue.object(used)))
        let copy = VariantDraft(editing: usedVariant)
        XCTAssertNil(copy.replacing)
        XCTAssertEqual(copy.name, "\(variant.name) (copy)")
    }

    // MARK: Verdict state

    private func trial(_ id: String, _ status: String = "completed") throws -> Trial {
        try JSONDecoder().decode(Trial.self, from: Data("""
        {"id": "\(id)", "experimentId": "exp", "inputId": "inp", "variantId": "var_\(id)", "repeatIndex": 0,
         "conversationId": "trial:\(id)", "traceId": "t_\(id)", "status": "\(status)", "output": null,
         "error": null, "createdAt": "2026-09-27T00:00:00Z", "startedAt": null, "finishedAt": null}
        """.utf8))
    }

    func testWinnerTieAndRejectionsExcludeEachOther() throws {
        let (a, b) = (try trial("a"), try trial("b"))
        var state = VerdictState()
        XCTAssertFalse(state.canSave)
        state.pickWinner(a)
        XCTAssertEqual(state.winnerTrialId, "a")
        state.toggleTie()
        XCTAssertTrue(state.tie)
        XCTAssertNil(state.winnerTrialId, "a tie clears the winner")
        state.pickWinner(b)
        XCTAssertFalse(state.tie, "a winner clears the tie")
        state.toggleRejected("b")
        XCTAssertNil(state.winnerTrialId, "a 👎 on the winner clears it")
        XCTAssertTrue(state.canSave)
        state.toggleRejected("a")
        state.pickWinner(a)
        XCTAssertEqual(state.rejected, ["b"], "picking a rejected Trial clears its 👎")
        state.pickWinner(a)
        XCTAssertNil(state.winnerTrialId, "picking the winner again clears it")
    }

    func testOnlyCompletedTrialsWin() throws {
        var state = VerdictState()
        state.pickWinner(try trial("s", "stopped"))
        XCTAssertNil(state.winnerTrialId)
        XCTAssertFalse(VerdictState.canWin(try trial("f", "failed")))
    }

    func testVerdictRoundTripsThroughTheSavedVerdict() throws {
        let url = try XCTUnwrap(Bundle.module.url(forResource: "verdict_saved", withExtension: "json", subdirectory: "Fixtures"))
        let saved = try JSONDecoder().decode(VerdictSaved.self, from: Data(contentsOf: url))
        var state = VerdictState(verdict: saved.verdict)
        XCTAssertTrue(state.matches(saved.verdict))
        XCTAssertEqual(state.body["winnerTrialId"], saved.verdict.winnerTrialId.map(JSONValue.string))
        XCTAssertEqual(state.body["rejectedTrialIds"], .array(saved.verdict.rejectedTrialIds.map(JSONValue.string)))
        XCTAssertEqual(state.body["note"], .string("B keeps the README"))
        state.note = "changed"
        XCTAssertFalse(state.matches(saved.verdict))
        XCTAssertEqual(keys(state.body), ["winnerTrialId", "tie", "rejectedTrialIds", "note"])
    }
}
