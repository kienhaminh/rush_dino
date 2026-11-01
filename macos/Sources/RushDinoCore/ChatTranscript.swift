import Foundation

/// One tool call inside an agent turn.
public struct ToolStep: Identifiable, Hashable, Sendable {
    public enum State: Hashable, Sendable {
        case running, done, failed
    }

    public var id: String
    public let name: String
    public var arguments: JSONValue?
    public var result: String?
    public var state: State

    public init(id: String, name: String, arguments: JSONValue? = nil, result: String? = nil, state: State) {
        self.id = id
        self.name = name
        self.arguments = arguments
        self.result = result
        self.state = state
    }

    /// The most telling argument on one line, e.g. the command or path.
    public var argumentSummary: String? {
        guard var arguments else { return nil }
        if case .string(let raw) = arguments {
            let parsed = JSONValue.parse(Data(raw.utf8))
            guard parsed != .null else { return Self.oneLine(raw) }
            arguments = parsed
        }
        guard let object = arguments.objectValue else { return nil }
        let preferred = ["command", "cmd", "path", "file_path", "query", "url", "pattern", "name"]
        let key = preferred.first { object[$0]?.stringValue != nil }
            ?? object.keys.sorted().first { object[$0]?.stringValue != nil }
        return key.flatMap { object[$0]?.stringValue }.map(Self.oneLine)
    }

    private static func oneLine(_ text: String) -> String {
        text.split(whereSeparator: \.isNewline).first.map(String.init)?
            .trimmingCharacters(in: .whitespaces) ?? ""
    }
}

/// An agent's reply to one operator message: prose interleaved with tool steps.
public struct AgentTurn: Identifiable, Hashable, Sendable {
    public enum Segment: Identifiable, Hashable, Sendable {
        case text(ChatMessage)
        case steps([ToolStep])

        public var id: String {
            switch self {
            case .text(let message): message.id
            case .steps(let steps): "steps-\(steps.first?.id ?? "")"
            }
        }
    }

    public let id: String
    public let createdAt: String?
    /// Timestamp of the turn's last message.
    public internal(set) var repliedAt: String?
    public internal(set) var messageIDs: [String] = []
    public internal(set) var segments: [Segment] = []
    public internal(set) var traceId: String?

    public var text: String {
        segments.compactMap {
            if case .text(let message) = $0 { return message.content }
            return nil
        }
        .joined(separator: "\n\n")
    }

    public var steps: [ToolStep] {
        segments.flatMap {
            if case .steps(let steps) = $0 { return steps }
            return []
        }
    }

    mutating func append(_ step: ToolStep) {
        if case .steps(var steps) = segments.last {
            steps.append(step)
            segments[segments.count - 1] = .steps(steps)
        } else {
            segments.append(.steps([step]))
        }
    }
}

public enum TranscriptTurn: Identifiable, Hashable, Sendable {
    case user(ChatMessage)
    case agent(AgentTurn)

    public var id: String {
        switch self {
        case .user(let message): message.id
        case .agent(let turn): turn.id
        }
    }
}

public enum ChatTranscript {
    /// Groups everything between two operator messages into one agent turn.
    /// History tool results pair with the preceding assistant's calls in order.
    public static func turns(_ messages: [ChatMessage]) -> [TranscriptTurn] {
        var result: [TranscriptTurn] = []
        var agent: AgentTurn?
        var pendingCalls: [ToolCallInfo] = []

        func flush() {
            if let turn = agent { result.append(.agent(turn)) }
            agent = nil
            pendingCalls = []
        }

        for message in messages {
            if message.role == .user {
                flush()
                result.append(.user(message))
                continue
            }
            var turn = agent ?? AgentTurn(id: message.id, createdAt: message.createdAt)
            turn.messageIDs.append(message.id)
            turn.repliedAt = message.createdAt ?? turn.repliedAt
            turn.traceId = turn.traceId ?? message.traceId
            switch message.role {
            case .tool:
                if var step = message.liveStep {
                    step.id = message.id
                    turn.append(step)
                } else {
                    let index = pendingCalls.firstIndex { $0.id == message.id } ?? pendingCalls.indices.first
                    let call = index.map { pendingCalls.remove(at: $0) }
                    turn.append(ToolStep(
                        id: message.id,
                        name: call?.name ?? "tool",
                        arguments: call?.arguments,
                        result: message.content,
                        state: message.content.hasPrefix("[tool_error:") ? .failed : .done
                    ))
                }
            default:
                if !message.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    turn.segments.append(.text(message))
                }
                pendingCalls.append(contentsOf: message.toolCalls ?? [])
            }
            agent = turn
        }
        flush()
        return result
    }

    /// How long each agent turn worked, keyed by turn id: from the operator's message to the
    /// turn's last reply. Turns without both timestamps have none.
    public static func workDurations(_ turns: [TranscriptTurn]) -> [String: TimeInterval] {
        var worked: [String: TimeInterval] = [:]
        for (index, turn) in turns.enumerated() where index > 0 {
            guard case .agent(let agent) = turn, case .user(let question) = turns[index - 1],
                  let start = ServerDate.parse(question.createdAt),
                  let end = ServerDate.parse(agent.repliedAt) else { continue }
            worked[agent.id] = max(end.timeIntervalSince(start), 0)
        }
        return worked
    }

    /// Whole seconds, as the web's "Worked for 8s".
    public static func workedLabel(_ seconds: TimeInterval) -> String {
        "\(Int(max(seconds, 0)))s"
    }

    /// Trace ids of operator turns that got no reply, keyed by message id.
    public static func unansweredTraces(_ turns: [TranscriptTurn]) -> [String: String] {
        var traces: [String: String] = [:]
        for (index, turn) in turns.enumerated() {
            guard case .user(let message) = turn, let traceId = message.traceId else { continue }
            if index + 1 < turns.count, case .agent = turns[index + 1] { continue }
            traces[message.id] = traceId
        }
        return traces
    }
}
