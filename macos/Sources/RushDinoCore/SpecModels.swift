import Foundation

public struct SpecSummary: Codable, Identifiable, Hashable, Sendable {
    public let slug: String
    public let title: String
    public let current: Int?
    public let openState: String?
    public let path: String
    public let drift: Int
    public let retiredAt: String?

    public var id: String { slug }
    public var awaitsApproval: Bool { openState == "submitted" }
    public var retired: Bool { retiredAt != nil }
}

public struct SpecList: Decodable, Sendable {
    public let items: [SpecSummary]
}

public struct SpecRevision: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let number: Int?
    public let baseNumber: Int?
    public let state: String
    public let content: String
    public let criteria: [String]
    public let author: String
    public let note: String?
    public let submittedAt: String?
    public let decidedBy: String?
    public let decidedAt: String?
    public let createdAt: String
}

public struct SpecDetail: Codable, Sendable {
    public let slug: String
    public let title: String
    public let path: String
    public let revisions: [SpecRevision]
    public let drift: [SpecDrift]
    public let restored: Bool
    public let retiredAt: String?

    public var submitted: SpecRevision? { revisions.first { $0.state == "submitted" } }
    public var approved: SpecRevision? { revisions.first { $0.state == "approved" } }
}

/// Repeated Verifier failures of one criterion without a new revision.
public struct SpecDrift: Codable, Hashable, Sendable {
    public let criterion: String
    public let occurrences: Int
    public let lastSeenAt: String
}

public enum SpecDecision: String, Sendable {
    case approve
    case requestChanges = "request_changes"
    case reject
}

/// One line of a line-level diff between two texts.
public struct DiffLine: Hashable, Sendable {
    public enum Kind: Sendable { case same, added, removed }
    public let kind: Kind
    public let text: String

    public init(kind: Kind, text: String) {
        self.kind = kind
        self.text = text
    }
}

public enum LineDiff {
    /// Longest-common-subsequence diff of `old` and `new` by line.
    public static func lines(from old: String, to new: String) -> [DiffLine] {
        let a = old.components(separatedBy: "\n")
        let b = new.components(separatedBy: "\n")
        var lcs = Array(repeating: Array(repeating: 0, count: b.count + 1), count: a.count + 1)
        for i in stride(from: a.count - 1, through: 0, by: -1) {
            for j in stride(from: b.count - 1, through: 0, by: -1) {
                lcs[i][j] = a[i] == b[j] ? lcs[i + 1][j + 1] + 1 : max(lcs[i + 1][j], lcs[i][j + 1])
            }
        }
        var out: [DiffLine] = []
        var i = 0
        var j = 0
        while i < a.count, j < b.count {
            if a[i] == b[j] {
                out.append(DiffLine(kind: .same, text: a[i])); i += 1; j += 1
            } else if lcs[i + 1][j] >= lcs[i][j + 1] {
                out.append(DiffLine(kind: .removed, text: a[i])); i += 1
            } else {
                out.append(DiffLine(kind: .added, text: b[j])); j += 1
            }
        }
        out += a[i...].map { DiffLine(kind: .removed, text: $0) }
        out += b[j...].map { DiffLine(kind: .added, text: $0) }
        return out
    }
}

public struct PinnedDocuments: Decodable, Sendable {
    public let items: [String]
    public let estimatedTokens: Int
    public let capTokens: Int
}

/// A file the operator added to a Project's Library, with its extracted text beside it.
public struct LibraryUpload: Decodable, Identifiable, Hashable, Sendable {
    public let name: String
    public let path: String
    public let textPath: String
    public let bytes: Int
    public let textBytes: Int
    public let uploadedAt: String

    public var id: String { path }
}

public struct LibraryUploadList: Decodable, Sendable {
    public let items: [LibraryUpload]
}
