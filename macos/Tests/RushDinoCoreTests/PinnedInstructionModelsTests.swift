import XCTest
@testable import RushDinoCore

final class PinnedInstructionModelsTests: XCTestCase {
    private func fixture(_ name: String) throws -> PinnedInstructionList {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(PinnedInstructionList.self, from: Data(contentsOf: url))
    }

    /// `Fixtures/pinned_instructions_scoped.json` is the `?scope=all` list written by the server E2E
    /// `pinned_detection::explicit_instructions_in_follow_ups_become_pins_in_their_scope`.
    func testPinsGroupGlobalFirstThenEachProjectByName() throws {
        let list = try fixture("pinned_instructions_scoped")
        let project = try XCTUnwrap(list.pins.compactMap(\.projectId).first)

        let groups = list.groups(projectNames: [project: "atlas"])

        XCTAssertEqual(groups.map(\.title), ["Everywhere", "atlas"])
        XCTAssertEqual(groups.map { $0.pins.map(\.text) }, [
            ["FROM NOW ON answer me in English."],
            ["FROM NOW ON indent with tabs in this repo."],
        ])
        XCTAssertEqual(groups[0].pins[0].attribute, "response language")
    }

    func testProjectsAreOrderedByName() {
        func pin(_ id: String, _ project: String) -> PinnedInstruction {
            PinnedInstruction(
                id: id, projectId: project, text: id, subject: "user", attribute: "a",
                conversationId: nil, sourceMessageId: nil, createdAt: "", updatedAt: "", delivered: true,
                crowdedOutIn: []
            )
        }
        let list = PinnedInstructionList(pins: [pin("z", "p1"), pin("a", "p2")], budgetChars: 100)

        XCTAssertEqual(list.groups(projectNames: ["p1": "Zeta", "p2": "alpha"]).map(\.title), ["alpha", "Zeta"])
    }

    func testAPinOfAProjectTheAppDoesNotKnowStillShows() throws {
        let list = try fixture("pinned_instructions_scoped")

        XCTAssertEqual(list.groups(projectNames: [:]).map(\.title), ["Everywhere", "Unknown Project"])
    }

    /// `Fixtures/pinned_instructions_budget.json` is the global list written by the server E2E
    /// `pinned_delivery::pins_reach_main_and_briefs_within_their_scope` once a newer pin used
    /// the budget the older one needed, and each Project's own pin left the newer one out of its
    /// briefs.
    func testPinsLeftOutOfTheBudgetAreMarked() throws {
        let list = try fixture("pinned_instructions_budget")

        XCTAssertEqual(list.budgetChars, 90)
        XCTAssertEqual(list.pins.filter { !$0.delivered }.map(\.text), ["Answer in Vietnamese."])
        XCTAssertEqual(list.pins.map(\.crowdedOutIn.count), [0, 2])
    }
}
