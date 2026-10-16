import Foundation

/// The kind of a general UI action; the server fixes the tools of its session by it.
public enum BackgroundRunKind: String, Encodable, Sendable {
    case machineReview = "machine_review"
    case diskReview = "disk_review"
    case automationInvestigation = "automation_investigation"
}

public struct BackgroundRunRequest: Encodable, Sendable {
    public let message: String
    public let title: String?
    public let projectId: String?
    public let kind: BackgroundRunKind?

    public init(message: String, title: String? = nil, projectId: String? = nil, kind: BackgroundRunKind? = nil) {
        self.message = message
        self.title = title
        self.projectId = projectId
        self.kind = kind
    }
}

public struct BackgroundRunListResponse: Decodable, Sendable {
    public let items: [BackgroundRun]
}

public struct BackgroundRun: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let kind: String
    public let sessionId: String?
    public let conversationId: String?
    public let state: String
    public let title: String
    public let inputText: String?
    public let outputText: String?
    public let error: String?
    public let traceId: String?
    public let source: String?
    public let createdAt: String
    public let updatedAt: String
    public let parentSessionId: String?
    public let parentRunId: String?
    public let parentTitle: String?

    public init(
        id: String,
        kind: String,
        sessionId: String? = nil,
        conversationId: String? = nil,
        state: String,
        title: String,
        inputText: String? = nil,
        outputText: String? = nil,
        error: String? = nil,
        traceId: String? = nil,
        source: String? = nil,
        createdAt: String,
        updatedAt: String,
        parentSessionId: String? = nil,
        parentRunId: String? = nil,
        parentTitle: String? = nil
    ) {
        self.id = id
        self.kind = kind
        self.sessionId = sessionId
        self.conversationId = conversationId
        self.state = state
        self.title = title
        self.inputText = inputText
        self.outputText = outputText
        self.error = error
        self.traceId = traceId
        self.source = source
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.parentSessionId = parentSessionId
        self.parentRunId = parentRunId
        self.parentTitle = parentTitle
    }
}

extension BackgroundRun {
    public var sourceConversationID: String? {
        source == "project_main" ? parentSessionId : (sessionId ?? conversationId)
    }

    public var isActive: Bool {
        ["queued", "running", "awaiting_input", "awaiting_approval", "blocked", "initializing"].contains(state.lowercased())
    }

    public var isGeneratingSpecs: Bool {
        guard isActive else { return false }
        return (title.localizedCaseInsensitiveContains("Generate") && title.localizedCaseInsensitiveContains("Spec"))
            || inputText?.contains("spec-bootstrap") == true
            || inputText?.contains("Generate Specs") == true
    }

    public func targetsProject(id: String, name: String? = nil) -> Bool {
        if inputText?.contains(id) == true { return true }
        if let name, !name.isEmpty, title.contains(name) { return true }
        return false
    }
}
