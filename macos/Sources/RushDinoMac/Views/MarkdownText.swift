import RushDinoCore
import SwiftUI

/// Lightweight markdown renderer: fenced code, headings, lists, quotes,
/// tables, and rules as blocks; inline markdown (bold, italics, code, links) inside each.
struct MarkdownText: View {
    let source: String
    var bodySize: CGFloat = Theme.body

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                switch block {
                case .code(let code):
                    ScrollView(.horizontal, showsIndicators: false) {
                        Text(code)
                            .font(.mono(12))
                            .textSelection(.enabled)
                            .padding(10)
                    }
                    .card(fill: Theme.canvas, radius: Theme.Radius.md)
                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md).strokeBorder(Theme.hair))
                case .heading(let text, let level):
                    Text(text)
                        .font(.ui(level == 1 ? bodySize + 3 : level == 2 ? bodySize + 1 : bodySize, .semibold))
                        .textSelection(.enabled)
                case .paragraph(let text):
                    prose(text)
                case .list(let items):
                    list(items)
                case .quote(let text):
                    prose(text)
                        .foregroundStyle(Theme.textMuted)
                        .padding(.leading, 12)
                        .overlay(alignment: .leading) {
                            Rectangle().fill(Theme.hair2).frame(width: 3)
                        }
                case .table(let table):
                    tableView(table)
                case .rule:
                    Rectangle().fill(Theme.hair).frame(height: 1).padding(.vertical, 4)
                }
            }
        }
    }

    private func prose(_ text: AttributedString) -> some View {
        Text(text)
            .font(.ui(bodySize))
            .lineSpacing(bodySize > 14 ? 3 : 4)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func list(_ items: [ListLine]) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(item.marker)
                        .font(.ui(bodySize).monospacedDigit())
                        .foregroundStyle(Theme.textMuted)
                    prose(item.text)
                }
                .padding(.leading, CGFloat(item.depth) * 18)
            }
        }
    }

    private func tableView(_ table: Table) -> some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 7) {
            GridRow {
                ForEach(Array(table.header.enumerated()), id: \.offset) { column, cell in
                    Text(cell)
                        .font(.ui(Theme.secondary, .semibold))
                        .gridColumnAlignment(table.alignment(column))
                }
            }
            ForEach(Array(table.rows.enumerated()), id: \.offset) { _, row in
                Rectangle().fill(Theme.hair).frame(height: 1).gridCellUnsizedAxes(.horizontal)
                GridRow {
                    ForEach(0..<table.header.count, id: \.self) { column in
                        Text(column < row.count ? row[column] : AttributedString())
                            .font(.ui(Theme.secondary))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .textSelection(.enabled)
        .padding(10)
        .card()
    }

    private struct ListItem {
        let depth: Int
        let marker: String
        var text: String
    }

    private struct ListLine {
        let depth: Int
        let marker: String
        let text: AttributedString
    }

    private struct Table {
        let header: [AttributedString]
        let alignments: [HorizontalAlignment]
        let rows: [[AttributedString]]

        func alignment(_ column: Int) -> HorizontalAlignment {
            column < alignments.count ? alignments[column] : .leading
        }
    }

    private enum Block {
        case code(AttributedString)
        case heading(AttributedString, Int)
        case paragraph(AttributedString)
        case list([ListLine])
        case quote(AttributedString)
        case table(Table)
        case rule
    }

    private static var cache: [String: [Block]] = [:]
    private static let cacheLimit = 512

    private var blocks: [Block] {
        if let cached = Self.cache[source] { return cached }
        let blocks = Self.parse(source)
        if Self.cache.count >= Self.cacheLimit { Self.cache.removeAll() }
        Self.cache[source] = blocks
        return blocks
    }

    private static func parse(_ source: String) -> [Block] {
        var blocks: [Block] = []
        var paragraph: [String] = []
        var items: [ListItem] = []
        var quote: [String] = []
        var code: [String]?
        var fence = ""

        func flush() {
            let text = paragraph.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty { blocks.append(.paragraph(inline(text))) }
            paragraph.removeAll()
            if !items.isEmpty {
                blocks.append(.list(items.map { ListLine(depth: $0.depth, marker: $0.marker, text: inline($0.text)) }))
            }
            items.removeAll()
            if !quote.isEmpty { blocks.append(.quote(inline(quote.joined(separator: "\n")))) }
            quote.removeAll()
        }

        let lines = source.components(separatedBy: "\n")
        var index = 0
        while index < lines.count {
            let line = lines[index]
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            index += 1

            if code != nil {
                if trimmed.hasPrefix(fence) {
                    blocks.append(.code(highlight(code!.joined(separator: "\n"))))
                    code = nil
                } else {
                    code!.append(line)
                }
            } else if trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~") {
                flush()
                fence = String(trimmed.prefix(3))
                code = []
            } else if trimmed.isEmpty {
                flush()
            } else if let heading = Self.heading(trimmed) {
                flush()
                blocks.append(heading)
            } else if isRule(trimmed) {
                flush()
                blocks.append(.rule)
            } else if trimmed.hasPrefix(">") {
                if quote.isEmpty { flush() }
                var body = trimmed.dropFirst()
                if body.first == " " { body = body.dropFirst() }
                quote.append(String(body))
            } else if let item = listItem(line) {
                if items.isEmpty { flush() }
                items.append(item)
            } else if !items.isEmpty, line.first == " " || line.first == "\t" {
                items[items.count - 1].text += "\n" + trimmed
            } else if index < lines.count, trimmed.contains("|"),
                      let alignments = tableSeparator(lines[index]) {
                flush()
                index += 1
                var rows: [[AttributedString]] = []
                while index < lines.count, lines[index].contains("|"),
                      !lines[index].trimmingCharacters(in: .whitespaces).isEmpty {
                    rows.append(cells(lines[index]).map(inline))
                    index += 1
                }
                blocks.append(.table(Table(header: cells(line).map(inline), alignments: alignments, rows: rows)))
            } else {
                if !items.isEmpty || !quote.isEmpty { flush() }
                paragraph.append(line)
            }
        }
        // An unterminated fence (mid-stream) still renders as code.
        if let code { blocks.append(.code(highlight(code.joined(separator: "\n")))) }
        flush()
        return blocks
    }

    private static func heading(_ line: String) -> Block? {
        let hashes = line.prefix { $0 == "#" }.count
        guard (1...6).contains(hashes), line.dropFirst(hashes).first == " " else { return nil }
        var text = line.dropFirst(hashes + 1).trimmingCharacters(in: .whitespaces)
        if let closing = text.range(of: #"\s+#+$"#, options: .regularExpression) {
            text.removeSubrange(closing)
        }
        return .heading(inline(text), hashes)
    }

    private static func isRule(_ line: String) -> Bool {
        line.range(of: #"^([-*_])( *\1){2,}$"#, options: .regularExpression) != nil
    }

    private static func listItem(_ line: String) -> ListItem? {
        guard let match = line.firstMatch(of: #/^([ \t]*)([-*+]|\d{1,9}[.)])[ \t]+(.*)$/#) else { return nil }
        let indent = match.1.reduce(0) { $0 + ($1 == "\t" ? 4 : 1) }
        let bullet = "-*+".contains(match.2)
        var marker = bullet ? "•" : String(match.2)
        var text = String(match.3)
        if let task = text.firstMatch(of: #/^\[([ xX])\][ \t]+/#) {
            marker = task.1 == " " ? "☐" : "☑"
            text.removeSubrange(task.range)
        }
        return ListItem(depth: indent / 2, marker: marker, text: text)
    }

    private static func tableSeparator(_ line: String) -> [HorizontalAlignment]? {
        guard line.contains("-") else { return nil }
        let specs = cells(line)
        guard !specs.isEmpty, specs.allSatisfy({ $0.wholeMatch(of: #/:?-+:?/#) != nil }) else { return nil }
        return specs.map { spec in
            switch (spec.hasPrefix(":"), spec.hasSuffix(":")) {
            case (true, true): .center
            case (false, true): .trailing
            default: .leading
            }
        }
    }

    /// Splits a table row on pipes outside code spans, honoring `\|`.
    private static func cells(_ line: String) -> [String] {
        var row = line.trimmingCharacters(in: .whitespaces)
        if row.hasPrefix("|") { row.removeFirst() }
        if row.hasSuffix("|"), !row.hasSuffix("\\|") { row.removeLast() }
        var cells: [String] = []
        var cell = ""
        var inCode = false
        var escaped = false
        for char in row {
            if escaped {
                cell.append(char)
                escaped = false
            } else if char == "\\" {
                escaped = true
            } else if char == "`" {
                inCode.toggle()
                cell.append(char)
            } else if char == "|", !inCode {
                cells.append(cell.trimmingCharacters(in: .whitespaces))
                cell = ""
            } else {
                cell.append(char)
            }
        }
        if escaped { cell.append("\\") }
        cells.append(cell.trimmingCharacters(in: .whitespaces))
        return cells
    }

    /// Code palette over the generic tokenizer.
    static func highlight(_ code: String) -> AttributedString {
        var result = AttributedString()
        for token in SyntaxTokenizer.tokenize(code) {
            var piece = AttributedString(token.text)
            switch token.kind {
            case .plain: piece.foregroundColor = Theme.text
            case .keyword: piece.foregroundColor = Theme.syntaxKeyword
            case .string: piece.foregroundColor = Theme.syntaxString
            case .comment: piece.foregroundColor = Theme.textMuted
            case .number: piece.foregroundColor = Theme.syntaxNumber
            }
            result += piece
        }
        return result
    }

    private static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        guard var result = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        for run in result.runs where run.inlinePresentationIntent?.contains(.code) == true {
            result[run.range].foregroundColor = Theme.accentText
            result[run.range].backgroundColor = Theme.fill
        }
        return result
    }
}
