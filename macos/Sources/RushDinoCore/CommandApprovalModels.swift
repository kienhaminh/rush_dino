import Foundation

/// A durable command approval from `GET /api/approvals` (`commands`),
/// resolved by the signed operator with `approval.resolve` at its version.
public struct CommandApproval: Decodable, Identifiable, Hashable, Sendable {
    public struct Resource: Decodable, Hashable, Sendable {
        public let resource: String
        public let workspaceId: String?
        public let path: String?
        public let capabilities: [String]?
    }

    public let approvalId: String
    public let kind: String
    public let state: String
    public let version: Int
    public let taskId: String
    public let projectId: String
    public let conversationId: String
    public let commandId: String
    public let effects: [String]
    public let resources: [Resource]
    public let arguments: JSONValue?
    public let capabilitiesDelta: [String]
    public let reason: String?
    public let expiresAt: Date?

    public var id: String { approvalId }

    enum CodingKeys: String, CodingKey {
        case approvalId, kind, state, version, taskId, projectId, conversationId, commandId
        case effects, resources, arguments, capabilitiesDelta, reason, expiresAt
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        approvalId = try c.decode(String.self, forKey: .approvalId)
        kind = try c.decode(String.self, forKey: .kind)
        state = try c.decode(String.self, forKey: .state)
        version = try c.decode(Int.self, forKey: .version)
        taskId = try c.decode(String.self, forKey: .taskId)
        projectId = try c.decode(String.self, forKey: .projectId)
        conversationId = try c.decode(String.self, forKey: .conversationId)
        commandId = try c.decode(String.self, forKey: .commandId)
        effects = try c.decodeIfPresent([String].self, forKey: .effects) ?? []
        resources = try c.decodeIfPresent([Resource].self, forKey: .resources) ?? []
        arguments = try c.decodeIfPresent(JSONValue.self, forKey: .arguments)
        capabilitiesDelta = try c.decodeIfPresent([String].self, forKey: .capabilitiesDelta) ?? []
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        let raw = try c.decode(String.self, forKey: .expiresAt)
        expiresAt = ISO8601DateFormatter.fractional.date(from: raw) ?? ISO8601DateFormatter().date(from: raw)
    }

    public var title: String {
        kind == "scope" ? "Grant \(capabilitiesDelta.joined(separator: ", "))" : commandId
    }

    public var effectLabels: [String] {
        effects.map { effect in
            switch effect {
            case "process_execution": "Runs processes"
            case "project_modification": "Modifies project files"
            case "orchestration_mutation": "Changes task state"
            case "external_action": "Acts outside the project"
            case "administration": "Administers the runtime"
            default: effect
            }
        }
    }

    public var resourceLines: [String] {
        resources.map { resource in
            switch resource.resource {
            case "workspace": "Workspace \(resource.path ?? resource.workspaceId ?? "?")"
            case "grant": "Adds \((resource.capabilities ?? capabilitiesDelta).joined(separator: ", ")) to the task grant"
            default: resource.resource
            }
        }
    }

    /// The exact argv a process launch would run, space-joined.
    public var commandLine: String? {
        guard let argv = arguments?["argv"]?.arrayValue else { return nil }
        return argv.compactMap(\.stringValue).joined(separator: " ")
    }

    public func resolveEnvelope(requestID: String, approved: Bool) -> JSONValue {
        .object([
            "protocolVersion": .number(1),
            "commandId": .string("approval.resolve"),
            "contractVersion": .number(1),
            "requestId": .string(requestID),
            "arguments": .object([
                "approvalId": .string(approvalId),
                "expectedVersion": .number(Double(version)),
                "decision": .string(approved ? "approve" : "deny"),
            ]),
        ])
    }
}

extension ISO8601DateFormatter {
    static var fractional: ISO8601DateFormatter {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }
}
