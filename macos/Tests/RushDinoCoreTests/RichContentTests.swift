import Foundation
import XCTest
@testable import RushDinoCore

final class RichContentTests: XCTestCase {
    private let rich = #"""
    {"fallbackText":"Today, 16/6. Highlights:\n- Iran talks: plain",
     "blocks":[
       {"type":"formatted_text","format":"markdown","text":"Today, **16/6**. Highlights:\n\n- **Iran talks:** _plain_"},
       {"type":"code_block","code":"let x = 1","language":"swift"},
       {"type":"code_block","code":"ls","language":null},
       {"type":"link_list","items":[{"label":"Docs","url":"https://a.example"}]},
       {"type":"image","url":"https://img.example/x.png","alt":"chart"},
       {"type":"link_buttons","items":[{"label":"Open","url":"https://b.example"}]},
       {"type":"formatted_text","format":"plain_text","text":"Plain tail"}]}
    """#

    private let expected = """
    Today, **16/6**. Highlights:

    - **Iran talks:** _plain_

    ```swift
    let x = 1
    ```

    ```
    ls
    ```

    - [Docs](https://a.example)

    ![chart](https://img.example/x.png)

    [Open](https://b.example)

    Plain tail
    """

    func testBlocksRebuildTheMarkdown() throws {
        let content = try JSONDecoder().decode(RichContent.self, from: Data(rich.utf8))
        XCTAssertEqual(content.markdown, expected)
    }

    func testUnknownBlockIsSkippedAndEmptyBlocksFallBack() throws {
        let unknown = #"{"fallbackText":"x","blocks":[{"type":"chart","data":[1]},{"type":"formatted_text","format":"markdown","text":"**kept**"}]}"#
        XCTAssertEqual(try JSONDecoder().decode(RichContent.self, from: Data(unknown.utf8)).markdown, "**kept**")
        let empty = #"{"fallbackText":"only fallback"}"#
        XCTAssertEqual(try JSONDecoder().decode(RichContent.self, from: Data(empty.utf8)).markdown, "only fallback")
    }

    func testHistoryMessagePrefersRichContentOverPlainFallback() throws {
        let json = #"{"id":"m1","role":"assistant","content":"Today, 16/6. Highlights:","rich_content":"# + rich + "}"
        let message = try JSONDecoder().decode(ChatMessage.self, from: Data(json.utf8))
        XCTAssertEqual(message.content, expected)

        let plain = #"{"id":"m2","role":"assistant","content":"no rich"}"#
        XCTAssertEqual(try JSONDecoder().decode(ChatMessage.self, from: Data(plain.utf8)).content, "no rich")

        let broken = #"{"id":"m3","role":"assistant","content":"kept","rich_content":{"blocks":"nope"}}"#
        XCTAssertEqual(try JSONDecoder().decode(ChatMessage.self, from: Data(broken.utf8)).content, "kept")
    }

    func testCompletedFramePrefersRichContent() {
        let frame = #"{"type":"assistant_message","run_id":"r1","content":"Today, 16/6.","rich_content":"# + rich + "}"
        XCTAssertEqual(ChatSocket.parse(Data(frame.utf8)), .completed(content: expected, runId: "r1"))

        let nullRich = #"{"type":"assistant_message","content":"done","rich_content":null}"#
        XCTAssertEqual(ChatSocket.parse(Data(nullRich.utf8)), .completed(content: "done", runId: nil))
    }
}
