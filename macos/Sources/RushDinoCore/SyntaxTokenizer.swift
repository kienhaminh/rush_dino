import Foundation

/// Language-agnostic code tokenizer for fenced code blocks: comments,
/// strings, numbers, and a shared keyword set across common languages.
public enum SyntaxTokenizer {
    public enum Kind: Equatable, Sendable {
        case plain, keyword, string, comment, number
    }

    public struct Token: Equatable, Sendable {
        public let text: String
        public let kind: Kind
    }

    static let keywords: Set<String> = [
        "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "def", "default",
        "defer", "do", "elif", "else", "enum", "export", "extends", "false", "fn", "for", "from", "func",
        "function", "guard", "if", "impl", "import", "in", "interface", "let", "match", "mod", "mut",
        "new", "nil", "None", "null", "package", "private", "pub", "public", "return", "self", "Self",
        "static", "struct", "super", "switch", "this", "throw", "throws", "trait", "true", "True",
        "False", "try", "type", "use", "var", "where", "while", "with", "yield",
    ]

    public static func tokenize(_ code: String) -> [Token] {
        let chars = Array(code)
        var tokens: [Token] = []
        var plain = ""
        var index = 0

        func flushPlain() {
            if !plain.isEmpty { tokens.append(Token(text: plain, kind: .plain)) }
            plain = ""
        }
        func emit(_ end: Int, _ kind: Kind) {
            flushPlain()
            tokens.append(Token(text: String(chars[index..<end]), kind: kind))
            index = end
        }
        func lineEnd(from start: Int) -> Int {
            var end = start
            while end < chars.count, chars[end] != "\n" { end += 1 }
            return end
        }

        while index < chars.count {
            let char = chars[index]
            let next: Character? = index + 1 < chars.count ? chars[index + 1] : nil
            let atLineStart = index == 0 || chars[index - 1] == "\n"
                || chars[..<index].reversed().prefix { $0 != "\n" }.allSatisfy(\.isWhitespace)

            if char == "/" && next == "/" {
                emit(lineEnd(from: index), .comment)
            } else if char == "#" && (atLineStart || index > 0 && chars[index - 1] == " ") && next != "[" {
                emit(lineEnd(from: index), .comment)
            } else if char == "/" && next == "*" {
                var end = index + 2
                while end + 1 < chars.count, !(chars[end] == "*" && chars[end + 1] == "/") { end += 1 }
                emit(min(end + 2, chars.count), .comment)
            } else if char == "\"" || char == "'" || char == "`" {
                var end = index + 1
                while end < chars.count, chars[end] != char, chars[end] != "\n" {
                    end += chars[end] == "\\" ? 2 : 1
                }
                emit(min(end + 1, chars.count), .string)
            } else if char.isNumber && (index == 0 || !(chars[index - 1].isLetter || chars[index - 1] == "_")) {
                var end = index + 1
                while end < chars.count, chars[end].isNumber || chars[end] == "." || chars[end] == "_"
                    || chars[end].isHexDigit && chars[index] == "0" { end += 1 }
                emit(end, .number)
            } else if char.isLetter || char == "_" {
                var end = index + 1
                while end < chars.count, chars[end].isLetter || chars[end].isNumber || chars[end] == "_" { end += 1 }
                let word = String(chars[index..<end])
                if keywords.contains(word) {
                    emit(end, .keyword)
                } else {
                    plain += word
                    index = end
                }
            } else {
                plain.append(char)
                index += 1
            }
        }
        flushPlain()
        return tokens
    }
}
