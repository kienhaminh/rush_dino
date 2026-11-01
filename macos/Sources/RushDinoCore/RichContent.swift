import Foundation

/// The server's structured reply. `fallbackText` is plain text with the
/// markdown stripped; the blocks keep it.
public struct RichContent: Decodable, Sendable {
    public struct Link: Decodable, Hashable, Sendable {
        public let label: String
        public let url: String
    }

    public enum Block: Decodable, Hashable, Sendable {
        case text(String)
        case code(String, language: String?)
        case links([Link])
        case image(url: String, alt: String?)
        case buttons([Link])
        case openUI(PanelDocument)
        case unknown

        enum CodingKeys: String, CodingKey {
            case type, text, code, language, items, url, alt, panel
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            switch try c.decode(String.self, forKey: .type) {
            case "formatted_text": self = .text(try c.decode(String.self, forKey: .text))
            case "code_block":
                self = .code(try c.decode(String.self, forKey: .code),
                             language: try c.decodeIfPresent(String.self, forKey: .language))
            case "link_list": self = .links(try c.decode([Link].self, forKey: .items))
            case "image":
                self = .image(url: try c.decode(String.self, forKey: .url),
                              alt: try c.decodeIfPresent(String.self, forKey: .alt))
            case "link_buttons": self = .buttons(try c.decode([Link].self, forKey: .items))
            case "openui": self = .openUI(try c.decode(PanelDocument.self, forKey: .panel))
            default: self = .unknown
            }
        }

        var markdown: String? {
            switch self {
            case .text(let text): text
            case .code(let code, let language): "```\(language ?? "")\n\(code)\n```"
            case .links(let items): items.map { "- [\($0.label)](\($0.url))" }.joined(separator: "\n")
            case .image(let url, let alt): "![\(alt ?? "")](\(url))"
            case .buttons(let items): items.map { "[\($0.label)](\($0.url))" }.joined(separator: "\n")
            case .openUI(let panel): panel.fallbackText
            case .unknown: nil
            }
        }

        var panel: PanelDocument? {
            if case .openUI(let panel) = self { panel } else { nil }
        }
    }

    public let fallbackText: String
    public let blocks: [Block]
    public var panel: PanelDocument? { blocks.compactMap(\.panel).first }

    enum CodingKeys: String, CodingKey {
        case fallbackText, blocks
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        fallbackText = try c.decodeIfPresent(String.self, forKey: .fallbackText) ?? ""
        blocks = try c.decodeIfPresent([Block].self, forKey: .blocks) ?? []
    }

    public var markdown: String {
        if blocks.contains(where: { if case .unknown = $0 { true } else { false } }) {
            return fallbackText
        }
        let parts = blocks.compactMap(\.markdown).filter { !$0.isEmpty }
        return parts.isEmpty ? fallbackText : parts.joined(separator: "\n\n")
    }

    static func decode(_ value: JSONValue?) -> RichContent? {
        guard let value, value != .null,
              let data = try? JSONEncoder().encode(value),
              let content = try? JSONDecoder().decode(RichContent.self, from: data) else { return nil }
        return content
    }

    static func markdown(of value: JSONValue?) -> String? {
        guard let content = decode(value) else { return nil }
        let markdown = content.markdown
        return markdown.isEmpty ? nil : markdown
    }
}
