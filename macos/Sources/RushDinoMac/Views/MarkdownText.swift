import RushDinoCore
import SwiftUI

/// Lightweight markdown renderer: fenced code blocks as mono panels,
/// headings, and inline markdown (bold, italics, code, links) per paragraph.
struct MarkdownText: View {
    let source: String

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                switch block {
                case .code(let code):
                    ScrollView(.horizontal, showsIndicators: false) {
                        Text(Self.highlight(code))
                            .font(.system(size: 12, design: .monospaced))
                            .textSelection(.enabled)
                            .padding(10)
                    }
                    .card(fill: Theme.panel)
                case .heading(let text, let level):
                    Text(inline(text))
                        .font(.system(size: level == 1 ? 18 : level == 2 ? 16 : Theme.body, weight: .semibold))
                case .paragraph(let text):
                    Text(inline(text))
                        .font(.system(size: Theme.body))
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private enum Block {
        case code(String)
        case heading(String, Int)
        case paragraph(String)
    }

    private var blocks: [Block] {
        var blocks: [Block] = []
        var paragraph: [String] = []
        var code: [String]?

        func flushParagraph() {
            let text = paragraph.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty { blocks.append(.paragraph(text)) }
            paragraph.removeAll()
        }

        for line in source.components(separatedBy: "\n") {
            if line.trimmingCharacters(in: .whitespaces).hasPrefix("```") {
                if let lines = code {
                    blocks.append(.code(lines.joined(separator: "\n")))
                    code = nil
                } else {
                    flushParagraph()
                    code = []
                }
            } else if code != nil {
                code?.append(line)
            } else if let heading = Self.heading(line) {
                flushParagraph()
                blocks.append(heading)
            } else if line.trimmingCharacters(in: .whitespaces).isEmpty {
                flushParagraph()
            } else {
                paragraph.append(line)
            }
        }
        // An unterminated fence (mid-stream) still renders as code.
        if let lines = code { blocks.append(.code(lines.joined(separator: "\n"))) }
        flushParagraph()
        return blocks
    }

    private static func heading(_ line: String) -> Block? {
        let hashes = line.prefix { $0 == "#" }.count
        guard (1...6).contains(hashes), line.dropFirst(hashes).first == " " else { return nil }
        return .heading(String(line.dropFirst(hashes + 1)), hashes)
    }

    /// Dark code palette over the generic tokenizer.
    static func highlight(_ code: String) -> AttributedString {
        var result = AttributedString()
        for token in SyntaxTokenizer.tokenize(code) {
            var piece = AttributedString(token.text)
            switch token.kind {
            case .plain: piece.foregroundColor = Theme.bone
            case .keyword: piece.foregroundColor = Color(hex: 0xC792EA)
            case .string: piece.foregroundColor = Theme.moss
            case .comment: piece.foregroundColor = Theme.ash
            case .number: piece.foregroundColor = Theme.amber
            }
            result += piece
        }
        return result
    }

    private func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        return (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
    }
}
