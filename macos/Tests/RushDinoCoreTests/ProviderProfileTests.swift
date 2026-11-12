import Foundation
import XCTest
@testable import RushDinoCore

final class ProviderProfileTests: XCTestCase {
    func testConnectionOnlyProfilesDecodeWithoutInventingAModel() throws {
        let profile = try JSONDecoder().decode(ProviderProfileSummary.self, from: Data(
            #"{"id":"local","name":"Local OpenAI","provider_kind":"openai","auth_method":"apikey","base_url":"http://127.0.0.1:9000/v1"}"#.utf8
        ))
        XCTAssertEqual(profile.id, "local")
        XCTAssertEqual(profile.providerKind, "openai")
        XCTAssertEqual(profile.defaultModel, "")
        XCTAssertTrue(profile.modelOptions(catalog: nil).isEmpty)
        XCTAssertEqual(profile.modelOptions(catalog: [AvailableModel(id: "listed", name: nil)]).map(\.id), ["listed"])
    }

    func testLegacyProfileStillKeepsItsModel() throws {
        let profile = try JSONDecoder().decode(ProviderProfileSummary.self, from: Data(
            #"{"id":"old","name":"Old","provider_kind":"ollama","default_model":"legacy-model"}"#.utf8
        ))
        XCTAssertEqual(profile.defaultModel, "legacy-model")
        XCTAssertEqual(profile.modelOptions(catalog: nil).map(\.id), ["legacy-model"])
    }
}
