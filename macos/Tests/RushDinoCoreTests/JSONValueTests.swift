import Foundation
import XCTest
@testable import RushDinoCore

final class JSONValueTests: XCTestCase {
    private func json(_ text: String) -> JSONValue { JSONValue.parse(Data(text.utf8)) }

    func testCollectionItemsShapes() {
        XCTAssertEqual(json(#"[1,2]"#).collectionItems.count, 2)
        XCTAssertEqual(json(#"{"items":[{"id":"a"}]}"#).collectionItems.count, 1)
        XCTAssertEqual(json(#"{"pending":[{},{}],"other":1}"#).collectionItems.count, 2)
        XCTAssertEqual(json(#"{"columns":{"b":[{"id":"2"}],"a":[{"id":"1"}]}}"#).collectionItems.map(\.displayTitle), ["1", "2"])
        XCTAssertEqual(json(#"{"solo":true}"#).collectionItems.count, 1)
        XCTAssertTrue(json("null").collectionItems.isEmpty)
    }

    func testNumbersAreNotDecodedAsBools() {
        XCTAssertEqual(json("[1,0,true,2.5]"), .array([.number(1), .number(0), .bool(true), .number(2.5)]))
    }

    func testDisplayTitleAndSubtitlePrecedence() {
        let item = json(#"{"id":"x","name":"","label":"Label","status":"ok","created_at":"t"}"#)
        XCTAssertEqual(item.displayTitle, "Label")
        XCTAssertEqual(item.displaySubtitle, "ok")
        XCTAssertEqual(json("{}").displayTitle, "Item")
        XCTAssertNil(json("{}").displaySubtitle)
    }

    func testChatMessageFillsMissingId() throws {
        let message = try JSONDecoder().decode(ChatMessage.self, from: Data(#"{"role":"assistant","content":"hi"}"#.utf8))
        XCTAssertFalse(message.id.isEmpty)
        XCTAssertEqual(message.role, .assistant)
    }
}
