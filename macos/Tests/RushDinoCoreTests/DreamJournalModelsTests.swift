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

        let proposal = try XCTUnwrap(journal.proposals.first)
        XCTAssertEqual(journal.proposals.count, 1)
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

        XCTAssertEqual(journal.proposals, [])
        XCTAssertEqual(journal.waiting.map(\.text), [
            "When writing summaries, write them in English.",
            "When writing summaries, do not write them in English.",
            "When writing summaries, write them in English.",
        ])
        XCTAssertFalse(journal.history.contains { $0.change.operation == "near_collision" })
        XCTAssertEqual(
            journal.history.first { $0.change.status == "dropped" }?.note,
            "Guidance rests only on user or system Observations; this cites third_party"
        )
    }

    /// `dreaming_operations.json`: `dreaming_journal::the_operator_decides_merges_splits_rephrases_and_retirements`.
    func testARephraseShowsTheWordingItReplaces() throws {
        let journal = try fixture("dreaming_operations")

        let rephrase = try XCTUnwrap(journal.proposals.first { $0.change.operation == "rephrase" })
        XCTAssertEqual(rephrase.text, "When replying, always use British spelling.")
        XCTAssertEqual(rephrase.replaces, "When replying, use British spelling.")
    }

    func testProposalsTitleMergesAndExplainRetirements() throws {
        let journal = try fixture("dreaming_operations")

        XCTAssertEqual(journal.proposals.map(\.title), ["Retire memory", "Rephrase guidance", "Merge 2 items"])
        let retire = try XCTUnwrap(journal.proposals.first)
        XCTAssertEqual(retire.text, "The user's laptop is a ThinkPad.")
        XCTAssertEqual(retire.note, "the laptop was replaced")
        XCTAssertEqual(journal.proposals.last?.text, "The user has a dog called Rex.")
    }
}
