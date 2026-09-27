import Foundation

/// Arbitrary JSON payload, used for loosely-typed server resources.
public enum JSONValue: Codable, Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Double.self) {
            self = .number(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([JSONValue].self) {
            self = .array(value)
        } else {
            self = .object(try container.decode([String: JSONValue].self))
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null: try container.encodeNil()
        case .bool(let value): try container.encode(value)
        case .number(let value): try container.encode(value)
        case .string(let value): try container.encode(value)
        case .array(let value): try container.encode(value)
        case .object(let value): try container.encode(value)
        }
    }

    public subscript(key: String) -> JSONValue? {
        if case .object(let object) = self { return object[key] }
        return nil
    }

    public var stringValue: String? {
        if case .string(let value) = self { return value }
        return nil
    }

    public var boolValue: Bool? {
        if case .bool(let value) = self { return value }
        return nil
    }

    public var doubleValue: Double? {
        if case .number(let value) = self { return value }
        return nil
    }

    public var intValue: Int? { doubleValue.map { Int($0) } }

    public var arrayValue: [JSONValue]? {
        if case .array(let value) = self { return value }
        return nil
    }

    public var objectValue: [String: JSONValue]? {
        if case .object(let value) = self { return value }
        return nil
    }

    public static func parse(_ data: Data) -> JSONValue {
        (try? JSONDecoder().decode(JSONValue.self, from: data)) ?? .null
    }

    /// Pretty-printed, key-sorted JSON text.
    public var pretty: String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(self) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}

// MARK: - Resource display helpers

extension JSONValue {
    /// Human-friendly title for an arbitrary item.
    public var displayTitle: String {
        for key in ["title", "name", "label", "message", "tool", "id"] {
            if let value = self[key]?.stringValue, !value.isEmpty { return value }
        }
        return "Item"
    }

    /// Human-friendly subtitle for an arbitrary item.
    public var displaySubtitle: String? {
        for key in ["description", "status", "state", "target", "updated_at", "created_at"] {
            if let value = self[key]?.stringValue, !value.isEmpty { return value }
        }
        return nil
    }

    /// Pull the collection of items out of an arbitrary payload.
    public var collectionItems: [JSONValue] {
        if let array = arrayValue { return array }
        for key in ["items", "pending", "recent", "facts", "profiles"] {
            if let array = self[key]?.arrayValue { return array }
        }
        if let columns = self["columns"]?.objectValue {
            return columns.keys.sorted().flatMap { columns[$0]?.arrayValue ?? [] }
        }
        if objectValue != nil { return [self] }
        return []
    }
}
