import Foundation
import XCTest
@testable import RushDinoCore

/// The create request must match the server's `deny_unknown_fields` shape, and the
/// Experiment payloads the server writes (captured from its integration tests) must decode.
final class ExperimentDraftsTests: XCTestCase {
    private let astra = ExperimentModel(profileId: "mock-a", model: "gpt-6-astra")
    private let sol = ExperimentModel(profileId: "mock-b", model: "gpt-6-sol")

    private func keys(_ value: JSONValue?) -> Set<String> { Set(value?.objectValue?.keys ?? [:].keys) }

    private func fixture<T: Decodable>(_ name: String) throws -> T {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(T.self, from: Data(contentsOf: url))
    }

    func testDraftSendsNameDescriptionAndModelsOnly() {
        var draft = ExperimentDraft(name: "  Two models ", description: " Which edits better? ")
        draft.add(astra)
        draft.add(sol)
        XCTAssertEqual(keys(draft.body), ["name", "description", "models"])
        XCTAssertEqual(draft.body["name"], .string("Two models"))
        XCTAssertEqual(draft.body["description"], .string("Which edits better?"))
        XCTAssertEqual(draft.body["models"], .array([
            .object(["profileId": .string("mock-a"), "model": .string("gpt-6-astra")]),
            .object(["profileId": .string("mock-b"), "model": .string("gpt-6-sol")]),
        ]))
        XCTAssertNil(draft.validationError)
    }

    func testAModelIsListedOnceAndCanBeRemoved() {
        var draft = ExperimentDraft(name: "Once", models: [astra, astra, sol])
        XCTAssertEqual(draft.models, [astra, sol])
        draft.add(sol)
        XCTAssertEqual(draft.models, [astra, sol])
        draft.remove(astra)
        XCTAssertEqual(draft.models, [sol])
    }

    func testValidationMirrorsTheServer() {
        XCTAssertEqual(ExperimentDraft(name: " ", models: [astra]).validationError, "Name the Experiment.")
        XCTAssertEqual(ExperimentDraft(name: "No models").validationError, "Pick at least one model.")
    }

    func testExperimentViewListsItsModelsInOrder() throws {
        let view: ExperimentView = try fixture("experiment_view")
        XCTAssertEqual(view.models.map(\.model), ["llama3.2", "qwen3"])
        XCTAssertEqual(view.experiment.id, view.id)
    }

    func testResultsGroupTrialsByModel() throws {
        let results: ExperimentResults = try fixture("experiment_results")
        XCTAssertEqual(results.models.map(\.model), ["gpt-6-sol", "gpt-6-astra"])
        let input = try XCTUnwrap(results.inputs.first)
        XCTAssertEqual(input.models.map(\.id), results.models.map(\.id))
        for column in input.models {
            XCTAssertTrue(column.trials.allSatisfy { $0.trial.experimentModel.id == column.id })
            XCTAssertNotNil(column.spread["costMicroUsd"])
        }
        XCTAssertTrue(input.trials.allSatisfy { $0.diff != nil && $0.trial.cli != nil })
    }

    func testStoppedTrialsDecodeWithTheirModelAndEpoch() throws {
        let stopped: TrialsResponse = try fixture("trials_stopped")
        XCTAssertTrue(stopped.finished)
        XCTAssertEqual(stopped.completedCount, 1)
        XCTAssertEqual(Set(stopped.trials.map(\.epochId)).count, 1, "one input's Trials share the Epoch")
    }

    func testTrialCliCallsAndMissedFixturesDecode() throws {
        let trial: Trial = try fixture("trial_cli")
        let cli = try XCTUnwrap(trial.cli)
        XCTAssertEqual(cli.calls.map(\.fixture), [0, nil])
        XCTAssertEqual(cli.calls.map(\.exitCode), [0, 1])
        XCTAssertEqual(cli.missed, ["rushdino project spec submit"])
    }
}
