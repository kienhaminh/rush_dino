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
    }

    func testLegacyProfileStillKeepsItsModel() throws {
        let profile = try JSONDecoder().decode(ProviderProfileSummary.self, from: Data(
            #"{"id":"old","name":"Old","provider_kind":"openai","default_model":"legacy-model"}"#.utf8
        ))
        XCTAssertEqual(profile.defaultModel, "legacy-model")
    }
}
