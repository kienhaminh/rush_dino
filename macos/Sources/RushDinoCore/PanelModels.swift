import CryptoKit
import Foundation

public enum PanelEntityType: String, Codable, Hashable, Sendable {
    case project
    case task
    case workflow
}

public struct PanelRow: Codable, Hashable, Sendable {
    public let id: String
    public let label: String
    public let status: String
}

public struct PanelCount: Codable, Hashable, Sendable {
    public let label: String
    public let value: Double
}

public struct PanelBinding: Codable, Hashable, Sendable {
    public let title: String
    public let entityType: PanelEntityType
    public let rows: [PanelRow]
    public let counts: [PanelCount]
}

public struct PanelAction: Codable, Hashable, Sendable {
    public let id: String
    public let label: String
    public let entityType: PanelEntityType
    public let entityId: String
}

/// A bounded, server-validated OpenUI document and its immutable data snapshot.
public struct PanelDocument: Codable, Hashable, Sendable {
    public let version: Int
    public let libraryId: String
    public let libraryVersion: String
    public let panelId: String
    public let source: String
    public var sourceHash: String
    public let snapshotAt: String
    public let fallbackText: String
    public let scopeProjectId: String?
    public let dataBindings: [String: PanelBinding]
    public let actions: [PanelAction]

    private enum CodingKeys: String, CodingKey {
        case version, libraryId, libraryVersion, panelId, source, sourceHash
        case snapshotAt, fallbackText, scopeProjectId, dataBindings, actions
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(version, forKey: .version)
        try container.encode(libraryId, forKey: .libraryId)
        try container.encode(libraryVersion, forKey: .libraryVersion)
        try container.encode(panelId, forKey: .panelId)
        try container.encode(source, forKey: .source)
        try container.encode(sourceHash, forKey: .sourceHash)
        try container.encode(snapshotAt, forKey: .snapshotAt)
        try container.encode(fallbackText, forKey: .fallbackText)
        if let scopeProjectId {
            try container.encode(scopeProjectId, forKey: .scopeProjectId)
        } else {
            try container.encodeNil(forKey: .scopeProjectId)
        }
        try container.encode(dataBindings, forKey: .dataBindings)
        try container.encode(actions, forKey: .actions)
    }

    /// The agent's text without the server snapshot the message tool appends to it.
    public func explanation(in text: String) -> String {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !fallbackText.isEmpty else { return trimmed }
        if trimmed == fallbackText.trimmingCharacters(in: .whitespacesAndNewlines) { return "" }
        let suffix = "\n\n" + fallbackText
        let body = text.hasSuffix(suffix) ? String(text.dropLast(suffix.count)) : text
        return body.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public var supportsNativeRenderer: Bool {
        guard version == 1, libraryId == "rushdino", libraryVersion == "1",
              !panelId.isEmpty, !fallbackText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              source.utf8.count <= 64 * 1024, dataBindings.count <= 3,
              dataBindings.values.reduce(0, { $0 + $1.rows.count }) <= 200,
              let encoded = try? JSONEncoder().encode(self), encoded.count <= 256 * 1024 else {
            return false
        }
        let digest = SHA256.hash(data: Data(source.utf8))
            .map { String(format: "%02x", $0) }
            .joined()
        guard digest == sourceHash.lowercased() else { return false }

        let actionIDs = Set(actions.map(\.id))
        for (name, binding) in dataBindings {
            guard name.utf8.count <= 32,
                  binding.rows.allSatisfy({ actionIDs.contains("\(name):\($0.id)") }) else {
                return false
            }
        }
        return true
    }
}

public enum PanelSort: String, Codable, Hashable, Sendable {
    case name
    case status
}

public struct PanelState: Codable, Hashable, Sendable {
    public let filter: String
    public let sort: PanelSort
    public let reviewed: Bool

    public init(filter: String, sort: PanelSort, reviewed: Bool) {
        self.filter = filter
        self.sort = sort
        self.reviewed = reviewed
    }

    public static let initial = PanelState(filter: "all", sort: .name, reviewed: false)

    public func isValid(for panel: PanelDocument) -> Bool {
        filter == "all" || panel.dataBindings.values.contains { binding in
            binding.rows.contains { $0.status == filter }
        }
    }
}

public struct PanelStateResponse: Codable, Hashable, Sendable {
    public let sourceHash: String
    public let version: Int
    public let values: PanelState

    public init(sourceHash: String, version: Int, values: PanelState) {
        self.sourceHash = sourceHash
        self.version = version
        self.values = values
    }
}

public struct PanelActionResponse: Codable, Hashable, Sendable {
    public let kind: String
    public let entityType: PanelEntityType
    public let entityId: String

    public init(kind: String, entityType: PanelEntityType, entityId: String) {
        self.kind = kind
        self.entityType = entityType
        self.entityId = entityId
    }
}

public enum PanelBridgeEvent: Equatable, Sendable {
    case ready
    case stateChanged(PanelState)
    case openEntity(actionID: String)
    case fallback(reason: String?)
}

/// Validates the data portion of a WebKit message. The native WebKit delegate
/// separately checks that it came from the current local main frame.
public enum PanelBridgeValidator {
    private static let maximumEventBytes = 8 * 1024

    public static func validate(
        _ value: JSONValue,
        panel: PanelDocument,
        generationId: String,
        lastEventId: Int
    ) -> PanelBridgeEvent? {
        guard panel.supportsNativeRenderer,
              generationId.utf8.count <= 128,
              let data = try? JSONEncoder().encode(value), data.count <= maximumEventBytes,
              let object = value.objectValue,
              Set(object.keys) == ["protocolVersion", "panelId", "generationId", "eventId", "type", "body"],
              object["protocolVersion"]?.exactInteger == 1,
              object["panelId"]?.stringValue == panel.panelId,
              object["generationId"]?.stringValue == generationId,
              let eventId = object["eventId"]?.exactInteger,
              eventId > lastEventId,
              let type = object["type"]?.stringValue,
              let body = object["body"]?.objectValue else {
            return nil
        }

        switch type {
        case "ready":
            guard body.isEmpty else { return nil }
            return .ready
        case "stateChanged":
            guard Set(body.keys) == ["state"],
                  let state = body["state"]?.objectValue,
                  Set(state.keys) == ["filter", "sort", "reviewed"],
                  let filter = state["filter"]?.stringValue,
                  let rawSort = state["sort"]?.stringValue,
                  let sort = PanelSort(rawValue: rawSort),
                  let reviewed = state["reviewed"]?.boolValue else { return nil }
            let values = PanelState(filter: filter, sort: sort, reviewed: reviewed)
            return values.isValid(for: panel) ? .stateChanged(values) : nil
        case "openEntity":
            guard Set(body.keys) == ["actionId"],
                  let actionID = body["actionId"]?.stringValue,
                  panel.actions.contains(where: { $0.id == actionID }) else { return nil }
            return .openEntity(actionID: actionID)
        case "fallback":
            guard body.keys.allSatisfy({ $0 == "reason" }) else { return nil }
            let reason = body["reason"]?.stringValue
            guard reason.map({ $0.utf8.count <= 512 }) ?? true else { return nil }
            return .fallback(reason: reason)
        default:
            return nil
        }
    }
}

private extension JSONValue {
    var exactInteger: Int? {
        // JavaScript numbers preserve every integer exactly only through 2^53 - 1.
        // Keeping the same bound also ensures conversion to Int cannot trap at Int.max,
        // whose Double representation rounds up to 2^63 on 64-bit platforms.
        let maxSafeInteger = 9_007_199_254_740_991.0
        guard case .number(let number) = self, number.isFinite,
              number.rounded(.towardZero) == number,
              number >= -maxSafeInteger, number <= maxSafeInteger else { return nil }
        return Int(number)
    }
}

public enum PanelStateWriteOutcome: Equatable, Sendable {
    case saved(PanelStateResponse)
    case queued
    case conflict(PanelStateResponse?)
    case failed(String)
}

/// Serializes writes for one panel. Changes received during a request replace
/// each other, while a version conflict reloads the server value and drops the
/// queued local state so it cannot overwrite another client's edit.
public actor PanelStateWriteQueue {
    public typealias Save = @Sendable (Int, PanelState) async throws -> PanelStateResponse
    public typealias Reload = @Sendable () async throws -> PanelStateResponse

    private let panel: PanelDocument
    private let sourceHash: String
    private let save: Save
    private let reload: Reload
    private var version: Int
    private var pending: PanelState?
    private var writing = false
    private var sourceIsCurrent: Bool

    public init(panel: PanelDocument, initial: PanelStateResponse, save: @escaping Save, reload: @escaping Reload) {
        self.panel = panel
        sourceHash = panel.sourceHash
        version = initial.version
        sourceIsCurrent = panel.sourceHash == initial.sourceHash
        self.save = save
        self.reload = reload
    }

    public func enqueue(_ state: PanelState) async -> PanelStateWriteOutcome {
        guard state.isValid(for: panel), sourceIsCurrent else { return .failed("This panel snapshot is out of date.") }
        pending = state
        guard !writing else { return .queued }
        writing = true
        var lastResponse: PanelStateResponse?

        while let next = pending {
            pending = nil
            do {
                let response = try await save(version, next)
                guard response.sourceHash == sourceHash, response.version > version,
                      response.values.isValid(for: panel) else {
                    sourceIsCurrent = false
                    pending = nil
                    writing = false
                    return .conflict(response)
                }
                version = response.version
                lastResponse = response
            } catch let error as APIError where error.statusCode == 409 {
                pending = nil
                let current = try? await reload()
                sourceIsCurrent = current?.sourceHash == sourceHash
                if let current, sourceIsCurrent, current.values.isValid(for: panel) { version = current.version }
                else { sourceIsCurrent = false }
                pending = nil
                writing = false
                return .conflict(current)
            } catch {
                pending = nil
                writing = false
                return .failed(error.localizedDescription)
            }
        }

        writing = false
        return lastResponse.map(PanelStateWriteOutcome.saved) ?? .queued
    }
}
