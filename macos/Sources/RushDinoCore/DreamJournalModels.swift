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
    /// `waiting`, `proposed`, `applied`, `approved`, `rejected`, `dropped` or `logged`.
    public let status: String
    public let reason: String?
    public let createdAt: String
    public let decidedAt: String?
}

/// Why the operator rejects a proposal.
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

    /// Decided, applied and dropped changes, newest first; near-collision notes stay out.
    public var history: [JournalEntry] {
        entries { !["proposed", "waiting", "logged"].contains($0.status) }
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
        case "reclassify": "Reclassify \(kind)"
        case "attach": "More evidence"
        case "flag_conflict": "Conflict"
        default: change.operation
        }
        let note: String? = switch (change.operation, change.status) {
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
            cases: Self.cases(change.detail?["comprehension"])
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
