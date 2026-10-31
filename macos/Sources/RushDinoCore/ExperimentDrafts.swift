import Foundation

/// A Variant being built against the live configuration. Anything left
/// untouched is omitted from the request, so the server fills in the live
/// default: `nil` subsets mean every skill or tool.
public struct VariantDraft: Equatable, Sendable {
    /// Tools ADR 0007 blocks in Trials; the server refuses Variants naming them.
    public static let trialBlockedTools: Set<String> = ["request_user_input", "skill_search", "skill_load"]

    public var name: String
    public var profileId: String?
    public var model: String?
    public private(set) var agentPrompt: String?
    public private(set) var userPreferences: String?
    public var skills: Set<String>?
    public var tools: Set<String>?
    public var maxContextTokens: Int?
    public var threshold: Double?
    public var keepRecent: Double?
    /// The unused Variant a save replaces; a used one is saved as a new Variant.
    public var replacing: String?

    public init(name: String = "") {
        self.name = name
    }

    /// Edits `variant`: an unused one is replaced, a used one copied.
    public init(editing variant: VariantView) {
        let spec = variant.spec
        name = variant.name
        profileId = spec.model.profileId
        model = spec.model.model
        agentPrompt = spec.prompt.agentPrompt
        userPreferences = spec.prompt.userPreferences
        skills = Set(spec.skills)
        tools = Set(spec.tools)
        maxContextTokens = spec.compaction.maxContextTokens
        threshold = spec.compaction.threshold
        keepRecent = spec.compaction.keepRecent
        replacing = variant.usedAt == nil ? variant.id : nil
        if variant.usedAt != nil { name += " (copy)" }
    }

    /// Keeps `text` only when it differs from the live prompt it was pre-filled with.
    public mutating func setAgentPrompt(_ text: String, live: String?) {
        agentPrompt = text == (live ?? "") ? nil : text
    }

    public mutating func setUserPreferences(_ text: String, live: String?) {
        userPreferences = text == (live ?? "") ? nil : text
    }

    public func includes(skill: String) -> Bool { skills?.contains(skill) ?? true }
    public func includes(tool: String) -> Bool { tools?.contains(tool) ?? true }

    /// Switches one skill, starting from every `available` one when untouched.
    public mutating func toggle(skill: String, available: [String]) {
        var set = skills ?? Set(available)
        if set.contains(skill) { set.remove(skill) } else { set.insert(skill) }
        skills = set == Set(available) ? nil : set
    }

    public mutating func toggle(tool: String, available: [String]) {
        let offered = available.filter { !Self.trialBlockedTools.contains($0) }
        var set = tools ?? Set(offered)
        if set.contains(tool) { set.remove(tool) } else { set.insert(tool) }
        tools = set == Set(offered) ? nil : set
    }

    /// Tools the editor offers: every live tool but those blocked in Trials.
    public static func offeredTools(_ live: [String]) -> [String] {
        live.filter { !trialBlockedTools.contains($0) }.sorted()
    }

    /// The first rule the draft breaks, mirroring the server's checks.
    public func validationError(live: CompactionSettings) -> String? {
        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Name the Variant." }
        if let blocked = tools?.intersection(Self.trialBlockedTools), !blocked.isEmpty {
            return "Blocked in Trials: \(blocked.sorted().joined(separator: ", "))."
        }
        if (maxContextTokens ?? live.maxContextTokens) < 1_000 {
            return "Max context tokens must be at least 1,000."
        }
        let threshold = self.threshold ?? live.threshold
        if !(threshold > 0 && threshold <= 1) { return "Threshold must be above 0 and at most 1." }
        let keepRecent = self.keepRecent ?? live.keepRecent
        if !(keepRecent > 0 && keepRecent < threshold) {
            return "Keep recent must be above 0 and below the threshold."
        }
        return nil
    }

    /// `{"name", "spec"}` for `POST` or `PUT` of a Variant.
    public var body: JSONValue {
        var spec: [String: JSONValue] = [:]
        if let profileId { spec["profileId"] = .string(profileId) }
        if let model { spec["model"] = .string(model) }
        var prompt: [String: JSONValue] = [:]
        if let agentPrompt { prompt["agentPrompt"] = .string(agentPrompt) }
        if let userPreferences { prompt["userPreferences"] = .string(userPreferences) }
        if !prompt.isEmpty { spec["prompt"] = .object(prompt) }
        if let skills { spec["skills"] = .array(skills.sorted().map(JSONValue.string)) }
        if let tools { spec["tools"] = .array(tools.sorted().map(JSONValue.string)) }
        var compaction: [String: JSONValue] = [:]
        if let maxContextTokens { compaction["maxContextTokens"] = .number(Double(maxContextTokens)) }
        if let threshold { compaction["threshold"] = .number(threshold) }
        if let keepRecent { compaction["keepRecent"] = .number(keepRecent) }
        if !compaction.isEmpty { spec["compaction"] = .object(compaction) }
        return .object([
            "name": .string(name.trimmingCharacters(in: .whitespacesAndNewlines)),
            "spec": .object(spec),
        ])
    }
}

/// The operator's verdict on one input while it is being edited. A winner
/// and a tie exclude each other, and a winner cannot also get a 👎.
public struct VerdictState: Equatable, Sendable {
    public private(set) var winnerTrialId: String?
    public private(set) var tie = false
    public private(set) var rejected: Set<String> = []
    public var note = ""

    public init(verdict: Verdict? = nil) {
        guard let verdict else { return }
        winnerTrialId = verdict.winnerTrialId
        tie = verdict.tie
        rejected = Set(verdict.rejectedTrialIds)
        note = verdict.note
    }

    /// Only a completed Trial can win.
    public static func canWin(_ trial: Trial) -> Bool { trial.status == .completed }

    /// Picks `trial` as the winner, or clears it when it already is.
    public mutating func pickWinner(_ trial: Trial) {
        guard Self.canWin(trial) else { return }
        if winnerTrialId == trial.id {
            winnerTrialId = nil
            return
        }
        winnerTrialId = trial.id
        tie = false
        rejected.remove(trial.id)
    }

    public mutating func toggleTie() {
        tie.toggle()
        if tie { winnerTrialId = nil }
    }

    public mutating func toggleRejected(_ trialID: String) {
        if rejected.remove(trialID) == nil {
            rejected.insert(trialID)
            if winnerTrialId == trialID { winnerTrialId = nil }
        }
    }

    /// The server needs a winner, a tie or at least one 👎.
    public var canSave: Bool { winnerTrialId != nil || tie || !rejected.isEmpty }

    public func matches(_ verdict: Verdict?) -> Bool { self == VerdictState(verdict: verdict) }

    public var body: JSONValue {
        .object([
            "winnerTrialId": winnerTrialId.map(JSONValue.string) ?? .null,
            "tie": .bool(tie),
            "rejectedTrialIds": .array(rejected.sorted().map(JSONValue.string)),
            "note": .string(note),
        ])
    }
}
