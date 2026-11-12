import Foundation
import XCTest
import RushDinoCore
@testable import RushDinoMac

final class SmokeMockProviderTests: XCTestCase {
    func testResponsesToolRoundTripPreservesArgumentsTextAndUsage() async throws {
        let arguments = #"{"path":"notes.md","content":"line one\nline two"}"#
        let mock = try SmokeMockProvider { request in
            let messages = request["messages"]?.arrayValue ?? []
            let delta: JSONValue
            if messages.last?["role"]?.stringValue == "tool" {
                delta = .object(["content": .string("Saved: \(messages.last?["content"]?.stringValue ?? "missing")")])
            } else {
                guard messages.last?["content"]?.stringValue == "Write notes",
                      request["tools"]?.arrayValue?.first?["function"]?["name"]?.stringValue == "write" else {
                    return "data: [DONE]\n\n"
                }
                delta = .object(["tool_calls": .array([.object([
                    "index": .number(0), "id": .string("call_notes"), "type": .string("function"),
                    "function": .object(["name": .string("write"), "arguments": .string(arguments)]),
                ])])])
            }
            let chunk: JSONValue = .object(["choices": .array([.object([
                "index": .number(0), "delta": delta, "finish_reason": .string("stop"),
            ])])])
            return SmokeMockProvider.events(delta: String(decoding: try! JSONEncoder().encode(chunk), as: UTF8.self),
                                            prompt: 120, completion: 7, cached: 40)
        }
        let port = try await mock.start()
        defer { mock.stop() }
        func send(_ input: JSONValue) async throws -> [JSONValue] {
            var request = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/v1/responses")!)
            request.httpMethod = "POST"
            request.httpBody = try JSONEncoder().encode(JSONValue.object([
                "model": .string("gpt-6.1-terra"), "input": input,
                "tools": .array([.object(["type": .string("function"), "name": .string("write")])]),
            ]))
            let (data, response) = try await URLSession.shared.data(for: request)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
            return String(decoding: data, as: UTF8.self).components(separatedBy: "\n").compactMap {
                $0.hasPrefix("data: ") ? JSONValue.parse(Data($0.dropFirst(6).utf8)) : nil
            }
        }
        let first = try await send(.array([.object([
            "role": .string("user"), "content": .array([.object([
                "type": .string("input_text"), "text": .string("Write notes"),
            ])]),
        ])]))
        let call = first.first { $0["type"]?.stringValue == "response.output_item.done" }?["item"]
        XCTAssertEqual(call?["name"]?.stringValue, "write")
        XCTAssertEqual(call?["call_id"]?.stringValue, "call_notes")
        XCTAssertEqual(call?["arguments"]?.stringValue, arguments)
        let second = try await send(.array([.object([
            "type": .string("function_call_output"), "call_id": .string("call_notes"), "output": .string("two lines"),
        ])]))
        XCTAssertEqual(second.first?["type"]?.stringValue, "response.output_text.delta")
        XCTAssertEqual(second.first?["delta"]?.stringValue, "Saved: two lines")
        XCTAssertEqual(second.last?["type"]?.stringValue, "response.completed")
        let usage = second.last?["response"]?["usage"]
        XCTAssertEqual(usage?["input_tokens"]?.intValue, 120)
        XCTAssertEqual(usage?["output_tokens"]?.intValue, 7)
        XCTAssertEqual(usage?["input_tokens_details"]?["cached_tokens"]?.intValue, 40)
        XCTAssertEqual(mock.requests, 2)
    }
}
