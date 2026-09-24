import XCTest
@testable import RushDinoCore

final class SyntaxTokenizerTests: XCTestCase {
    private func kinds(_ code: String) -> [(String, SyntaxTokenizer.Kind)] {
        SyntaxTokenizer.tokenize(code).filter { $0.kind != .plain }.map { ($0.text, $0.kind) }
    }

    func testClassifiesCommonTokens() {
        let found = kinds("let x = \"hi\" // note\nreturn 42")
        XCTAssertEqual(found.map(\.0), ["let", "\"hi\"", "// note", "return", "42"])
        XCTAssertEqual(found.map(\.1), [.keyword, .string, .comment, .keyword, .number])
    }

    func testRoundTripsSourceText() {
        let code = "fn main() {\n    # not a comment? x#y\n    let s = 'a\\'b'; /* c */ v2 = 0x1F\n}"
        XCTAssertEqual(SyntaxTokenizer.tokenize(code).map(\.text).joined(), code)
    }

    func testIdentifiersWithDigitsAreNotNumbers() {
        XCTAssertTrue(kinds("v2 x_3").isEmpty)
    }
}
