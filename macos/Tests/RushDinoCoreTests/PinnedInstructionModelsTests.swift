import XCTest
@testable import RushDinoCore

final class PinnedInstructionModelsTests: XCTestCase {
    private func fixture(_ name: String) throws -> PinnedInstructionList {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(PinnedInstructionList.self, from: Data(contentsOf: url))
    }

    /// `Fixtures/pinned_instructions_budget.json` is the list written by the server E2E
    /// `pinned_delivery::pins_reach_main_and_briefs_within_their_scope` once a newer pin used
    /// the budget the older one needed.
    func testPinsLeftOutOfTheBudgetAreMarked() throws {
        let list = try fixture("pinned_instructions_budget")

        XCTAssertEqual(list.budgetChars, 90)
        XCTAssertEqual(list.pins.filter { !$0.delivered }.map(\.text), ["Answer in Vietnamese."])
        XCTAssertEqual(list.pins.map(\.attribute), ["response language", "release notes"])
    }
}
