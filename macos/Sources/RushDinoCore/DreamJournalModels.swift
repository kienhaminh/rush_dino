import Foundation

/// A derived Memory record or Guidance item; only dreams write them (ADR 0035).
public struct DerivedRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    /// `memory` or `guidance`.
    public let kind: String
    public let subject: String
    public let attribute: String
    public let claimScope: String
    public let polarity: String
    public let conditions: String
    public let target: String?
    public let tier: String
    public let text: String
    public let qualifiers: [String]
    public let evidence: [String]
    /// `waiting`, `proposed`, `active`, `rejected`, `dropped`, `superseded` or `retired`.
    public let status: String
    public let version: Int
    /// What dreams measured of a Guidance item's use.
    public let effect: GuidanceEffect?
}

/// A Guidance item's measured effect: turns where its condition applied, how many of those it
/// was followed on, and the corrections counted against it or flagged for review.
public struct GuidanceEffect: Codable, Hashable, Sendable {
    public let opportunities: Int
    public let complied: Int
    public let harmed: Int
    public let flagged: Int
    /// `insufficient_data`, `harmful`, `low_compliance` or `measured`.
    public let verdict: String

    /// The effect in one line.
    public var summary: String {
        let measured = switch verdict {
        case "insufficient_data" where opportunities == 0: "Not measured yet"
        case "insufficient_data": "Insufficient data: \(opportunities) opportunities so far"
        case "harmful": "Harmful: corrected on \(harmed) followed turns"
        case "low_compliance": "Low compliance: followed on \(complied) of \(opportunities) opportunities"
        default: "Followed on \(complied) of \(opportunities) opportunities"
        }
        return flagged > 0 ? "\(measured); \(flagged) to review" : measured
    }
}

/// One entry of a dream's journal: a proposal, an applied attach, a logged note or a dropped
/// operation with its reason.
public struct DreamChange: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let dreamId: String
    public let operation: String
    public let recordId: String?
    public let inputs: [String]
    /// The record version the change edits; approval sends it back.
    public let baseVersion: Int?
    public let text: String?
    public let detail: JSONValue?
    public let evidence: [String]
    /// `waiting`, `proposed`, `applied`, `approved`, `rejected`, `expired` (unanswered, as not
    /// now), `undone`, `dropped` or `logged`.
    public let status: String
    public let reason: String?
    public let createdAt: String
    public let decidedAt: String?
    /// `auto` when the change applies with undo, `approval` when it waits for the operator.
    public let gate: String?
    /// Why the change waits for approval.
    public let gateReason: String?

    /// Whether Undo can reverse it: it changed records and is not undone yet.
    public var isUndoable: Bool {
        ["applied", "approved"].contains(status) && operation != "near_collision"
    }

    /// Whether it changed or would change what RushDino knows or does, rather than tidy up.
    public var isBehaviorChange: Bool {
        ["add", "merge", "split", "rephrase", "retire", "return"].contains(operation) && status != "dropped"
    }
}

/// Why the operator rejects a proposal or undoes a change.
public enum DreamRejection: String, CaseIterable, Sendable {
    case wrong
    case unclear
    case notNow = "not_now"

    public var title: String {
        switch self {
        case .wrong: "Wrong"
        case .unclear: "Unclear"
        case .notNow: "Not now"
        }
    }
}

/// A comprehension case: a request and whether the item should apply to it.
public struct ComprehensionCase: Hashable, Sendable {
    public let episode: String
    public let applies: Bool
}

/// A journal entry as the Learning page shows it.
public struct JournalEntry: Identifiable, Hashable, Sendable {
    public let change: DreamChange
    public let title: String
    /// The wording the change proposes, a split's parts one per line, or the record's wording
    /// when it proposes none.
    public let text: String
    /// The wording a rephrase replaces, or the items a merge or split replaces, one per line.
    public let replaces: String?
    /// Why it was dropped or retired, or what a reclassify moves it to.
    public let note: String?
    /// The comprehension cases a Guidance item passed.
    public let cases: [ComprehensionCase]
    /// The measured effect of the Guidance item it changes.
    public let effect: String?

    public var id: String { change.id }
}

public struct DreamJournalResponse: Decodable, Sendable {
    public let changes: [DreamChange]
}

public struct DerivedRecordsResponse: Decodable, Sendable {
    public let records: [DerivedRecord]
}

/// The scope's journal with the records it names, grouped as the Learning page lists it.
public struct DreamJournal: Sendable {
    public let changes: [DreamChange]
    public let records: [DerivedRecord]

    public init(changes: [DreamChange], records: [DerivedRecord]) {
        self.changes = changes
        self.records = records
    }

    /// Proposals waiting for the operator, newest first.
    public var proposals: [JournalEntry] { entries { $0.status == "proposed" } }

    /// Guidance waiting for a second example before it can be tested.
    public var waiting: [JournalEntry] { entries { $0.status == "waiting" } }

    /// Applied, decided, undone and expired changes to memory and guidance, newest first.
    public var behavior: [JournalEntry] {
        entries { !["proposed", "waiting", "logged"].contains($0.status) && $0.isBehaviorChange }
    }

    /// Evidence attachments, tier changes and dropped operations, newest first; shown collapsed.
    /// Near-collision notes stay out.
    public var housekeeping: [JournalEntry] {
        entries { !["proposed", "waiting", "logged"].contains($0.status) && !$0.isBehaviorChange }
    }

    private func entries(_ include: (DreamChange) -> Bool) -> [JournalEntry] {
        changes.filter(include).map(entry)
    }

    private func entry(_ change: DreamChange) -> JournalEntry {
        let record = change.recordId.flatMap { id in records.first { $0.id == id } }
        let kind = record?.kind == "guidance" ? "guidance" : "memory"
        let title = switch change.operation {
        case "add": "New \(kind)"
        case "rephrase": "Rephrase \(kind)"
        case "merge": "Merge \(change.inputs.count) items"
        case "split": "Split \(kind)"
        case "retire": "Retire \(kind)"
        case "return": "Return \(kind)"
        case "reclassify": "Reclassify \(kind)"
        case "attach": "More evidence"
        case "flag_conflict": "Conflict"
        default: change.operation
        }
        let note: String? = switch (change.operation, change.status) {
        case ("retire", "proposed"), ("return", "proposed"): change.reason ?? change.gateReason
        case (_, "proposed"): change.gateReason
        case (_, "undone"), (_, "rejected"), (_, "expired"):
            change.reason.flatMap(DreamRejection.init(rawValue:)).map { "Reason: \($0.title)" }
        case (_, "dropped"), ("retire", _): change.reason
        case ("reclassify", _):
            change.detail?["tier"]?.stringValue == "long_term" ? "Move to long-term" : "Move to short-term"
        default: nil
        }
        let inputs = change.inputs.compactMap(text(of:)).joined(separator: "\n")
        let replaces: String? = switch change.operation {
        case "rephrase": record?.text != change.text ? record?.text : nil
        case "merge", "split": inputs.isEmpty ? nil : inputs
        default: nil
        }
        let parts = Self.ids(change.detail?["parts"]).compactMap(text(of:))
        let text = change.operation == "split" && !parts.isEmpty
            ? parts.joined(separator: "\n")
            : change.text ?? record?.text ?? ""
        return JournalEntry(
            change: change,
            title: title,
            text: text,
            replaces: replaces,
            note: note,
            cases: Self.cases(change.detail?["comprehension"]),
            effect: record?.kind == "guidance" ? record?.effect?.summary : nil
        )
    }

    private func text(of record: String) -> String? {
        records.first { $0.id == record }?.text
    }

    private static func ids(_ value: JSONValue?) -> [String] {
        guard case .array(let items) = value else { return [] }
        return items.compactMap(\.stringValue)
    }

    private static func cases(_ value: JSONValue?) -> [ComprehensionCase] {
        guard case .array(let items) = value else { return [] }
        return items.compactMap { item in
            guard let episode = item["episode"]?.stringValue,
                  let applies = item["expected"]?.boolValue
            else { return nil }
            return ComprehensionCase(episode: episode, applies: applies)
        }
    }
}
