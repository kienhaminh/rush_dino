import Foundation

/// An agent's reply to one operator message: its delivered messages and how many tools it ran.
public struct AgentTurn: Identifiable, Hashable, Sendable {
    public let id: String
    public let createdAt: String?
    /// Timestamp of the turn's last message.
    public internal(set) var repliedAt: String?
    public internal(set) var messageIDs: [String] = []
    /// Messages with prose, in order.
    public internal(set) var replies: [ChatMessage] = []
    /// Tool results recorded in the turn.
    public internal(set) var stepCount = 0
    public internal(set) var traceId: String?

    public var text: String {
        replies.map(\.content).joined(separator: "\n\n")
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
    public static func turns(_ messages: [ChatMessage]) -> [TranscriptTurn] {
        var result: [TranscriptTurn] = []
        var agent: AgentTurn?

        func flush() {
            if let turn = agent { result.append(.agent(turn)) }
            agent = nil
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
            if message.role == .tool {
                turn.stepCount += 1
            } else if !message.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                turn.replies.append(message)
            }
            agent = turn
        }
        flush()
        return result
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
