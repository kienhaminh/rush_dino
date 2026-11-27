import XCTest
@testable import RushDinoCore

/// The fixtures are the journal and records written by the server dreaming E2Es.
final class DreamJournalModelsTests: XCTestCase {
    private struct Artifact: Decodable {
        let journal: DreamJournalResponse
        let records: [DerivedRecord]
    }

    private func fixture(_ name: String) throws -> DreamJournal {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        let artifact = try JSONDecoder().decode(Artifact.self, from: Data(contentsOf: url))
        return DreamJournal(changes: artifact.journal.changes, records: artifact.records)
    }

    /// `dreaming_comprehension.json`: `dreaming_comprehension::guidance_waits_for_a_second_episode_then_passes_its_comprehension_test`.
    func testAProposalShowsTheComprehensionCasesItPassed() throws {
        let journal = try fixture("dreaming_comprehension")

        let proposal = try XCTUnwrap(journal.entries { $0.status == "proposed" }.first)
        XCTAssertEqual(journal.entries { $0.status == "proposed" }.count, 1)
        XCTAssertEqual(proposal.title, "Rephrase guidance")
        XCTAssertEqual(proposal.text, "When writing summaries, write them in English.")
        XCTAssertNil(proposal.replaces, "a rephrase back to the record's wording replaces nothing")
        XCTAssertEqual(proposal.cases, [
            ComprehensionCase(episode: "Actually, summaries in English please.", applies: true),
            ComprehensionCase(episode: "Translate the note into French", applies: false),
        ])
    }

    /// `dreaming_journal.json`: `dreaming_journal::a_dream_proposes_records_and_attaches_repeated_claims`.
    func testGuidanceWithOneEpisodeWaitsAndIsNotAProposal() throws {
        let journal = try fixture("dreaming_journal")

        XCTAssertEqual(journal.entries { $0.status == "proposed" }, [])
        XCTAssertEqual(journal.waiting.map(\.text), [
            "When writing summaries, write them in English.",
            "When writing summaries, do not write them in English.",
            "When writing summaries, write them in English.",
        ])
        XCTAssertFalse(journal.housekeeping.contains { $0.change.operation == "near_collision" })
        XCTAssertEqual(
            journal.housekeeping.first { $0.change.status == "dropped" }?.note,
            "Guidance rests only on user or system Observations; this cites third_party"
        )
    }

    /// `dreaming_operations.json`: `dreaming_journal::the_operator_decides_merges_splits_rephrases_and_retirements`.
    func testARephraseShowsTheWordingItReplaces() throws {
        let journal = try fixture("dreaming_operations")

        let rephrase = try XCTUnwrap(journal.entries { $0.status == "proposed" }.first { $0.change.operation == "rephrase" })
        XCTAssertEqual(rephrase.text, "When replying, always use British spelling.")
        XCTAssertEqual(rephrase.replaces, "When replying, use British spelling.")
    }

    func testProposalsTitleMergesAndExplainRetirements() throws {
        let journal = try fixture("dreaming_operations")

        XCTAssertEqual(journal.entries { $0.status == "proposed" }.map(\.title), ["Retire memory", "Rephrase guidance", "Merge 2 items"])
        let retire = try XCTUnwrap(journal.entries { $0.status == "proposed" }.first)
        XCTAssertEqual(retire.text, "The user's laptop is a ThinkPad.")
        XCTAssertEqual(retire.note, "the laptop was replaced")
        XCTAssertEqual(journal.entries { $0.status == "proposed" }.last?.text, "The user has a dog called Rex.")
    }

    /// `dreaming_undo.json`: `dreaming_gate::undo_restores_a_record_and_its_claim_waits_for_two_root_runs`.
    func testAppliedChangesComeFirstAndBlockedOnesAreHousekeeping() throws {
        let journal = try fixture("dreaming_undo")

        XCTAssertEqual(journal.entries { $0.status == "proposed" }, [])
        XCTAssertEqual(journal.behavior.map(\.change.status), ["applied", "undone", "applied"])
        XCTAssertEqual(journal.behavior[1].note, "Reason: Wrong")
        XCTAssertEqual(journal.housekeeping.map(\.change.operation), ["rephrase"])
        XCTAssertEqual(journal.housekeeping.first?.change.status, "dropped")
    }

    /// `dreaming_gate.json`: `dreaming_gate::scoped_changes_apply_and_team_wide_guidance_waits_until_it_expires`.
    func testUnansweredProposalsShowAsExpiredNotNow() throws {
        let journal = try fixture("dreaming_gate")

        let expired = journal.behavior.filter { $0.change.status == "expired" }
        XCTAssertEqual(expired.count, 3)
        XCTAssertEqual(Set(expired.map(\.note)), ["Reason: Not now"])
    }

    /// `dreaming_measurement.json`: `dreaming_measurement::a_shared_correction_reverts_no_item_and_two_harms_revert_one`.
    func testGuidanceEntriesShowTheirMeasuredEffect() throws {
        let journal = try fixture("dreaming_measurement")

        let english = try XCTUnwrap(journal.behavior.first {
            $0.change.operation == "add" && $0.text == "When writing summaries, write them in English."
        })
        XCTAssertEqual(english.change.status, "undone")
        XCTAssertEqual(english.effect, "Harmful: corrected on 2 followed turns; 1 to review")
        let title = try XCTUnwrap(journal.behavior.first {
            $0.change.operation == "add" && $0.text == "When writing summaries, start them with a title."
        })
        XCTAssertEqual(title.effect, "Insufficient data: 1 opportunities so far; 1 to review")
    }

    /// `dreaming_return.json`: `dreaming_measurement::a_low_compliance_item_retires_and_returns_when_its_issue_recurs`.
    func testAReturningItemIsAProposalWithItsIssue() throws {
        let journal = try fixture("dreaming_return")

        let proposal = try XCTUnwrap(journal.entries { $0.status == "proposed" }.first)
        XCTAssertEqual(journal.entries { $0.status == "proposed" }.count, 1)
        XCTAssertEqual(proposal.title, "Return guidance")
        XCTAssertEqual(proposal.note, "its Issue recurs: summaries in the wrong language")
        XCTAssertEqual(proposal.effect, "Not measured yet")
        let retire = try XCTUnwrap(journal.behavior.first { $0.change.operation == "retire" })
        XCTAssertEqual(retire.note, "low compliance: complied on 0 of 2 opportunities")
    }
}
