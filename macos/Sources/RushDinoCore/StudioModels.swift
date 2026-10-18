import Foundation

/// Studios: sandboxed apps agents build and operators permit (ADR 0035).
public struct StudioPermissions: Codable, Equatable, Sendable {
    public let network: [String]

    public init(network: [String]) { self.network = network }
}

public enum StudioRevisionStatus: String, Codable, Sendable {
    case ready
    case awaitingApproval = "awaiting_approval"
    case rejected

    public var title: String {
        switch self {
        case .ready: "Ready"
        case .awaitingApproval: "Awaiting approval"
        case .rejected: "Rejected"
        }
    }
}

public enum StudioDecision: String, Sendable {
    case approve, reject
}

public struct StudioSummary: Decodable, Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let description: String?
    public let activeRevision: Int?
    public let entry: String?
    public let latestRevision: Int
    public let awaitingApproval: Bool
    public let updatedAt: String
}

public struct StudioListResponse: Decodable, Sendable {
    public let studios: [StudioSummary]
}

public struct StudioRevision: Decodable, Identifiable, Equatable, Sendable {
    public let studioId: String
    public let revision: Int
    public let status: StudioRevisionStatus
    public let active: Bool
    public let permissions: StudioPermissions
    public let fileCount: Int
    public let byteSize: Int
    public let bundleHash: String
    public let author: String
    public let decidedBy: String?
    public let decidedAt: String?
    public let createdAt: String

    public var id: Int { revision }

    /// Rollback may switch to any ready revision that is not already running.
    public var canActivate: Bool { status == .ready && !active }
    /// `agent:main` reads as "Agent main"; operators keep their own name.
    public var authorLabel: String {
        author.hasPrefix("agent:") ? "Agent \(author.dropFirst("agent:".count))" : author
    }

    /// Network domains this revision asks for beyond what the operator approved.
    public func requestedDomains(beyond approved: StudioPermissions) -> [String] {
        let granted = Set(approved.network)
        return permissions.network.filter { !granted.contains($0) }
    }
}

public struct StudioDetail: Decodable, Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let description: String?
    public let activeRevision: Int?
    public let entry: String?
    public let approvedPermissions: StudioPermissions
    public let revisions: [StudioRevision]

    public var pendingRevision: StudioRevision? {
        revisions.first { $0.status == .awaitingApproval }
    }
}

/// A file of one Studio revision, as it is served to the native frame.
public struct StudioFile: Sendable {
    /// Internal header the server uses to hand the policy to its hosts.
    public static let policyHeader = "x-rushdino-studio-csp"

    public let bytes: Data
    public let contentType: String
    /// The revision's policy from `x-rushdino-studio-csp`, if the server sent one.
    public let contentSecurityPolicy: String?
}

/// One file of one revision in the native frame scheme,
/// `rushdino-studio://<studio>/<revision>/<path>`.
public struct StudioAddress: Equatable, Sendable {
    public static let scheme = "rushdino-studio"
    /// For a Studio response that carries no policy of its own, such as an error.
    public static let fallbackPolicy = "sandbox; default-src 'none'"

    public let studioID: String
    public let revision: Int
    /// Decoded bundle path, `/`-separated.
    public let path: String

    public init?(studioID: String, revision: Int, path: String) {
        let segments = path.components(separatedBy: "/")
        guard Self.isStudioID(studioID), revision > 0, segments.allSatisfy(Self.isSegment) else { return nil }
        self.studioID = studioID
        self.revision = revision
        self.path = path
    }

    public init?(url: URL) {
        guard url.scheme?.lowercased() == Self.scheme,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: true),
              components.user == nil, components.password == nil, components.port == nil,
              let host = components.percentEncodedHost else { return nil }
        let encoded = components.percentEncodedPath.components(separatedBy: "/")
        guard encoded.count >= 3, encoded[0].isEmpty,
              encoded[1].allSatisfy(\.isASCII), encoded[1].allSatisfy(\.isNumber),
              !encoded[1].hasPrefix("0"), let revision = Int(encoded[1]) else { return nil }
        var segments: [String] = []
        for part in encoded.dropFirst(2) {
            guard let segment = part.removingPercentEncoding else { return nil }
            segments.append(segment)
        }
        self.init(studioID: host, revision: revision, path: segments.joined(separator: "/"))
        // A decoded `/` inside a segment would change the path's shape.
        guard self.path.components(separatedBy: "/").count == segments.count else { return nil }
    }

    public var url: URL {
        URL(string: "\(Self.scheme)://\(studioID)/\(revision)/\(encodedPath)")!
    }

    /// The operator file route that serves this address.
    public var apiPath: String {
        "/api/studios/\(APIClient.pathSegment(studioID))/revisions/\(revision)/files/\(encodedPath)"
    }

    public func isSameRevision(as other: StudioAddress) -> Bool {
        studioID == other.studioID && revision == other.revision
    }

    private var encodedPath: String {
        path.components(separatedBy: "/").map(APIClient.pathSegment).joined(separator: "/")
    }

    private static func isStudioID(_ id: String) -> Bool {
        guard let first = id.unicodeScalars.first, id.count <= 64 else { return false }
        let lower = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789")
        return lower.contains(first)
            && id.unicodeScalars.allSatisfy { lower.contains($0) || $0 == "-" }
    }

    private static func isSegment(_ segment: String) -> Bool {
        !segment.isEmpty && segment != "." && segment != ".."
            && !segment.contains("\\") && !segment.contains("\0")
    }
}
