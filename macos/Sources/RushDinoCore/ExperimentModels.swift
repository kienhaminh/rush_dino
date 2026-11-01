import Foundation

// Payloads of the Experiment and Trial routes (ADR 0007): Trials compare models only.

public struct Experiment: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let description: String
    public let createdAt: String
    public let archivedAt: String?
}

public struct ExperimentList: Decodable, Sendable {
    public let items: [Experiment]
}

/// A model the Experiment compares: a provider profile and one of its models.
public struct ExperimentModel: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let profileId: String
    public let model: String

    public init(profileId: String, model: String) {
        self.profileId = profileId
        self.model = model
    }

    public var id: String { "\(profileId)/\(model)" }

    /// `{"profileId", "model"}` as the create and models routes take it.
    public var body: JSONValue {
        .object(["profileId": .string(profileId), "model": .string(model)])
    }
}

public struct ExperimentView: Decodable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let description: String
    public let createdAt: String
    public let archivedAt: String?
    /// In the order the operator listed them.
    public let models: [ExperimentModel]

    /// The list entry for this Experiment.
    public var experiment: Experiment {
        Experiment(id: id, name: name, description: description, createdAt: createdAt, archivedAt: archivedAt)
    }
}

public struct TrialInput: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let experimentId: String
    public let input: String
    public let projectId: String?
    public let createdAt: String
}

public enum TrialStatus: Equatable, Sendable, Decodable {
    case queued, running, completed, failed, stopped
    case other(String)

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = switch raw {
        case "queued": .queued
        case "running": .running
        case "completed": .completed
        case "failed": .failed
        case "stopped": .stopped
        default: .other(raw)
        }
    }

    public var isFinished: Bool {
        switch self {
        case .queued, .running: false
        case .completed, .failed, .stopped, .other: true
        }
    }

    public var label: String {
        switch self {
        case .queued: "Queued"
        case .running: "Running"
        case .completed: "Completed"
        case .failed: "Failed"
        case .stopped: "Stopped"
        case .other(let raw): raw.capitalized
        }
    }
}

/// One `rushdino` call a Trial made, answered by a CLI fixture or failed closed (ADR 0055).
public struct TrialCliCall: Decodable, Equatable, Sendable {
    public let command: String
    /// The index of the fixture that answered; `nil` for a call no fixture matched.
    public let fixture: Int?
    public let exitCode: Int
}

public struct TrialCliRecord: Decodable, Equatable, Sendable {
    public let calls: [TrialCliCall]
    /// Commands of expected fixtures the agent never ran.
    public let missed: [String]
}

public struct Trial: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let experimentId: String
    public let inputId: String
    public let profileId: String
    public let model: String
    /// The Epoch, current when the Trial was queued, it ran with.
    public let epochId: String
    public let repeatIndex: Int
    public let conversationId: String
    public let traceId: String
    public let status: TrialStatus
    public let output: String?
    public let error: String?
    /// The `rushdino` calls the Trial made; `nil` until it ends.
    public let cli: TrialCliRecord?
    public let createdAt: String
    public let startedAt: String?
    public let finishedAt: String?

    public var experimentModel: ExperimentModel { ExperimentModel(profileId: profileId, model: model) }

    public var workspaceRefusal: WorkspaceRefusal? { error.flatMap(WorkspaceRefusal.init(message:)) }
}

public struct TrialsResponse: Decodable, Equatable, Sendable {
    public let input: TrialInput
    public let trials: [Trial]

    public var finished: Bool { trials.allSatisfy(\.status.isFinished) }
    public var completedCount: Int { trials.filter { $0.status == .completed }.count }
}

public struct ApplyReport: Decodable, Equatable, Sendable {
    public let applied: [String]
    public let unchanged: [String]
    public let conflicts: [String]
}

public struct DiffFile: Decodable, Equatable, Identifiable, Sendable {
    public let path: String
    public let kind: String
    public let binary: Bool
    public let linesAdded: Int?
    public let linesRemoved: Int?
    public var id: String { path }
}

public struct DiffSummary: Decodable, Equatable, Sendable {
    public let filesChanged: Int
    public let linesAdded: Int
    public let linesRemoved: Int
    public let files: [DiffFile]
    public let excludedChanged: [String]
    public let applyPreview: ApplyReport?
}

public struct Spread: Decodable, Equatable, Sendable {
    public let n: Int
    public let mean: Double
    public let min: Double
    public let max: Double
    public let stddev: Double
}

/// A Trial with its figures and, once captured, its diff.
public struct TrialResult: Decodable, Equatable, Identifiable, Sendable {
    public let trial: Trial
    public let figures: CohortFigures
    public let durationMs: Int?
    public let diff: DiffSummary?
    public var id: String { trial.id }

    enum CodingKeys: String, CodingKey { case figures, durationMs, diff }

    public init(from decoder: Decoder) throws {
        trial = try Trial(from: decoder)
        let container = try decoder.container(keyedBy: CodingKeys.self)
        figures = try container.decode(CohortFigures.self, forKey: .figures)
        durationMs = try container.decodeIfPresent(Int.self, forKey: .durationMs)
        diff = try container.decodeIfPresent(DiffSummary.self, forKey: .diff)
    }
}

/// One model's Trials of one input, with the spread over its completed repeats.
public struct InputModelResults: Decodable, Equatable, Identifiable, Sendable {
    public let profileId: String
    public let model: String
    public let statusCounts: [String: Int]
    public let spread: [String: Spread]
    public let trials: [TrialResult]
    public var id: String { "\(profileId)/\(model)" }
}

public struct InputResults: Decodable, Equatable, Identifiable, Sendable {
    public let input: TrialInput
    public let models: [InputModelResults]
    public var id: String { input.id }

    public var trials: [TrialResult] { models.flatMap(\.trials) }
}

/// Figures over every Trial the model ran in the Experiment.
public struct ModelResults: Decodable, Equatable, Identifiable, Sendable {
    public let profileId: String
    public let model: String
    public let trials: Int
    public let figures: CohortFigures
    public var id: String { "\(profileId)/\(model)" }
}

public struct ExperimentResults: Decodable, Equatable, Sendable {
    public let experimentId: String
    public let models: [ModelResults]
    public let inputs: [InputResults]
}

/// `workspace_too_large`, with the measured size and the limit it exceeded.
public struct WorkspaceRefusal: Equatable, Sendable {
    public static let code = "workspace_too_large"

    public let files: Int
    public let bytes: Int64
    public let maxFiles: Int
    public let maxBytes: Int64

    /// Parses `"<path> has <n> files and <n> bytes; the limit is <n> files and <n> bytes"`.
    public init?(message: String) {
        guard message.contains(Self.code) || message.contains("; the limit is ") else { return nil }
        let numbers = Self.numbers(after: " has ", in: message)
        guard numbers.count == 4 else { return nil }
        files = Int(numbers[0])
        bytes = numbers[1]
        maxFiles = Int(numbers[2])
        maxBytes = numbers[3]
    }

    public var summary: String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .file
        return "Workspace too large: \(files.formatted()) files, \(formatter.string(fromByteCount: bytes)); "
            + "limit \(maxFiles.formatted()) files, \(formatter.string(fromByteCount: maxBytes))"
    }

    private static func numbers(after marker: String, in message: String) -> [Int64] {
        guard let start = message.range(of: marker, options: .backwards) else { return [] }
        return message[start.upperBound...]
            .split(whereSeparator: { !$0.isNumber })
            .compactMap { Int64($0) }
    }
}
