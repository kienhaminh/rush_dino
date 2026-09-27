import Foundation

// Payloads of the Experiment, Trial, verdict and promotion routes (ADR 0007).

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

public struct VariantModel: Codable, Equatable, Hashable, Sendable {
    public let profileId: String
    public let model: String

    public init(profileId: String, model: String) {
        self.profileId = profileId
        self.model = model
    }
}

public struct PromptOverrides: Decodable, Equatable, Sendable {
    public let agentPrompt: String?
    public let userPreferences: String?
}

public struct CompactionSettings: Decodable, Equatable, Sendable {
    public let maxContextTokens: Int
    public let threshold: Double
    public let keepRecent: Double

    public init(maxContextTokens: Int, threshold: Double, keepRecent: Double) {
        self.maxContextTokens = maxContextTokens
        self.threshold = threshold
        self.keepRecent = keepRecent
    }

    /// The live defaults from `GET /api/config`.
    public init(config: JSONValue) {
        maxContextTokens = config["agent"]?["max_context_tokens"]?.intValue ?? 200_000
        threshold = config["compaction"]?["threshold"]?.doubleValue ?? 0.75
        keepRecent = config["compaction"]?["keep_recent"]?.doubleValue ?? 0.40
    }
}

/// A Variant with every default resolved.
public struct VariantSpec: Decodable, Equatable, Sendable {
    public let model: VariantModel
    public let prompt: PromptOverrides
    public let skills: [String]
    public let tools: [String]
    public let agents: [String]
    public let compaction: CompactionSettings
}

/// Static prompt tokens per layer, or their difference between two prompts.
public struct PrefixTokens: Decodable, Equatable, Sendable {
    public let l1Static: Int
    public let l2Slow: Int
    public let l3Fast: Int
    public let skillIndex: Int
    public let agentIndex: Int
    public let toolDefinitions: Int
    public let total: Int

    public var parts: [(label: String, tokens: Int)] {
        [
            ("Static", l1Static), ("Slow", l2Slow), ("Fast", l3Fast),
            ("Skills", skillIndex), ("Agents", agentIndex), ("Tools", toolDefinitions),
        ]
    }
}

public struct VariantView: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let digest: String
    public let epochId: String
    public let spec: VariantSpec
    public let tokens: PrefixTokens
    public let usedAt: String?
    public let archivedAt: String?
    public let createdAt: String

    public var isActive: Bool { archivedAt == nil }
}

public struct VariantDelta: Decodable, Equatable, Sendable {
    public let variantId: String
    public let name: String
    public let tokens: PrefixTokens
}

public struct VariantSaved: Decodable, Equatable, Sendable {
    public let variant: VariantView
    public let created: Bool
    public let deltaFromDefault: PrefixTokens
    public let deltas: [VariantDelta]
}

public struct ExperimentView: Decodable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let description: String
    public let createdAt: String
    public let archivedAt: String?
    public let variants: [VariantView]

    public var activeVariants: [VariantView] { variants.filter(\.isActive) }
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

public struct Trial: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let experimentId: String
    public let inputId: String
    public let variantId: String
    public let repeatIndex: Int
    public let conversationId: String
    public let traceId: String
    public let status: TrialStatus
    public let output: String?
    public let error: String?
    public let createdAt: String
    public let startedAt: String?
    public let finishedAt: String?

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

public struct InputVariantResults: Decodable, Equatable, Identifiable, Sendable {
    public let variantId: String
    public let name: String
    public let statusCounts: [String: Int]
    public let spread: [String: Spread]
    public let trials: [TrialResult]
    public var id: String { variantId }
}

public struct Verdict: Decodable, Equatable, Sendable {
    public let inputId: String
    public let experimentId: String
    public let winnerTrialId: String?
    public let winnerVariantId: String?
    public let tie: Bool
    public let rejectedTrialIds: [String]
    public let note: String
    public let decidedAt: String
}

/// An advisory blind comparison by a judge model; never a verdict.
public struct Judgement: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let inputId: String
    public let profileId: String
    public let model: String
    /// Set when the judge shares a model with a compared Variant.
    public let flag: String?
    public let order: [String]
    public let preferredTrialId: String?
    public let tie: Bool
    public let reason: String?
    public let status: String
    public let error: String?
    public let traceId: String
    public let createdAt: String
}

public struct InputResults: Decodable, Equatable, Identifiable, Sendable {
    public let input: TrialInput
    public let verdict: Verdict?
    public let judgements: [Judgement]
    public let variants: [InputVariantResults]
    public var id: String { input.id }

    public var trials: [TrialResult] { variants.flatMap(\.trials) }

    public func trial(_ id: String) -> TrialResult? { trials.first { $0.id == id } }
}

public struct VariantResults: Decodable, Equatable, Identifiable, Sendable {
    public let variantId: String
    public let name: String
    public let model: VariantModel
    public let trials: Int
    public let figures: CohortFigures
    public var id: String { variantId }
}

public struct ExperimentResults: Decodable, Equatable, Sendable {
    public let experimentId: String
    public let variants: [VariantResults]
    public let inputs: [InputResults]
}

public struct WinnerOffer: Decodable, Equatable, Sendable {
    public let trialId: String
    public let applyPreview: ApplyReport?
    public let promoteVariantId: String
}

public struct VerdictSaved: Decodable, Equatable, Sendable {
    public let verdict: Verdict
    public let offer: WinnerOffer?
}

public struct PromotionChange: Decodable, Equatable, Sendable {
    public let kind: String
    public let enable: [String]?
    public let disable: [String]?

    public var summary: String {
        switch kind {
        case "model": "Default model"
        case "compaction": "Compaction settings"
        case "skills": "Skills: \(switches)"
        case "tools": "Tools: \(switches)"
        case "agentPrompt": "Main prompt (AGENTS.md)"
        case "userPreferences": "User preferences (USER.md)"
        default: kind
        }
    }

    private var switches: String {
        let on = (enable ?? []).map { "+\($0)" }
        let off = (disable ?? []).map { "−\($0)" }
        return (on + off).joined(separator: ", ")
    }
}

public struct Promotion: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let experimentId: String
    public let variantId: String
    /// `low` applies at once; `high` waits for approval.
    public let tier: String
    /// `pending`, `applied`, `rejected` or `reverted`.
    public let status: String
    public let changes: [PromotionChange]
    public let verdictInputIds: [String]
    public let createdAt: String
    public let liveDigest: String?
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
