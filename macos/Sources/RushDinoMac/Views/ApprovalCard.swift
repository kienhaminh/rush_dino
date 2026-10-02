import RushDinoCore
import SwiftUI

/// Pending tool approval and the exact requested arguments.
struct ApprovalCard: View {
    let tool: String
    let arguments: JSONValue
    /// Conversation or channel the request came from.
    let source: String
    let decide: (Bool) -> Void

    @State private var showsDetails = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                AppIcon(.hand, size: 14).foregroundStyle(Theme.attentionFill)
                Text("Tool request")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                Text(source)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
            }
            Text(tool)
                .font(.system(size: 13, weight: .bold, design: .monospaced))
                .lineLimit(1)
            argumentPreview
            Button {
                withAnimation(.easeInOut(duration: 0.15)) { showsDetails.toggle() }
            } label: {
                HStack(spacing: 6) {
                    AppIcon(.chevD, size: 12)
                    Text(showsDetails ? "Hide details" : "Show details")
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
            }
            .buttonStyle(.ghost)
            .controlSize(.small)
            .frame(maxWidth: .infinity, alignment: .leading)
            if showsDetails {
                ScrollView {
                    Text(arguments.pretty)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                }
                .frame(height: 140)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 1))
            }
            HStack(spacing: 6) {
                Spacer()
                Button("Deny", role: .destructive) { decide(false) }
                    .buttonStyle(.ghost)
                Button("Approve") { decide(true) }
                    .buttonStyle(.primary)
            }
            .controlSize(.regular)
            .padding(.top, 2)
        }
        .padding(14)
        .fixedSize(horizontal: false, vertical: true)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 14))
    }

    private var argumentPreview: some View {
        Text(highlightedArguments)
            .font(.system(size: 11.5, design: .monospaced))
            .lineSpacing(3)
            .lineLimit(3)
            .textSelection(.enabled)
            .padding(.horizontal, 11)
            .padding(.vertical, 9)
            .frame(maxWidth: .infinity, minHeight: 73, maxHeight: 73, alignment: .topLeading)
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 1))
    }

    private var highlightedArguments: AttributedString {
        let source = arguments.pretty.replacingOccurrences(of: #"\n\s*"#, with: " ", options: .regularExpression)
        var result = AttributedString()
        var plain = ""
        var index = source.startIndex

        func flushPlain() {
            guard !plain.isEmpty else { return }
            var text = AttributedString(plain)
            text.foregroundColor = Theme.textMuted
            result += text
            plain = ""
        }

        while index < source.endIndex {
            guard source[index] == "\"" else {
                plain.append(source[index])
                index = source.index(after: index)
                continue
            }

            let start = index
            var end = source.index(after: index)
            var escaped = false
            while end < source.endIndex {
                let character = source[end]
                if escaped {
                    escaped = false
                } else if character == "\\" {
                    escaped = true
                } else if character == "\"" {
                    break
                }
                end = source.index(after: end)
            }
            guard end < source.endIndex else {
                plain.append(contentsOf: source[start...])
                break
            }

            let tokenEnd = source.index(after: end)
            var lookahead = tokenEnd
            while lookahead < source.endIndex, source[lookahead].isWhitespace {
                lookahead = source.index(after: lookahead)
            }
            if lookahead < source.endIndex, source[lookahead] == ":" {
                flushPlain()
                var key = AttributedString(source[start..<tokenEnd])
                key.foregroundColor = Theme.accentText
                result += key
            } else {
                plain.append(contentsOf: source[start..<tokenEnd])
            }
            index = tokenEnd
        }

        flushPlain()
        return result
    }
}
