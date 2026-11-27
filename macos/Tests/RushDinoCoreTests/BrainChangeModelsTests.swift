import XCTest
@testable import RushDinoCore

/// `GET /api/brain/changes` as the server's `BrainChange` serializes it (camelCase, nulls kept).
final class BrainChangeModelsTests: XCTestCase {
    func testDecodesServerChangelog() throws {
        let json = """
        {"changes":[
          {"id":"c1","at":"2026-11-27T09:12:30.123456789+00:00","actor":"dreamer","kind":"memory",
           "action":"edited","operation":"rephrase","text":"Uses bun","previousText":"Uses npm",
           "originalText":null,"reason":"merged","recordId":"r1","pinId":null,"dreamId":"d1",
           "undoable":true,"undoneAt":null},
          {"id":"p1","at":"2026-11-27T08:00:00+00:00","actor":"main","kind":"pin","action":"added",
           "operation":"pin_add","text":null,"previousText":null,"originalText":null,"reason":null,
           "recordId":null,"pinId":"p1","dreamId":null,"undoable":false,"undoneAt":null}
        ]}
        """
        let response = try JSONDecoder().decode(BrainChangesResponse.self, from: Data(json.utf8))
        XCTAssertEqual(response.changes.map(\.id), ["c1", "p1"])
        XCTAssertEqual(response.changes[0].previousText, "Uses npm")
        XCTAssertNil(response.changes[1].text)
        XCTAssertFalse(response.changes[0].removes)
        XCTAssertEqual(response.changes.map(\.undoable), [true, false])
        XCTAssertNil(response.changes[0].undoneAt)
        // The undo route takes these exact reason strings.
        XCTAssertEqual(UndoReason.allCases.map(\.rawValue), ["wrong", "unclear", "not_now"])
        for change in response.changes {
            XCTAssertNotNil(ServerDate.parse(change.at), "unparsed timestamp \(change.at)")
        }
    }
}
