import Foundation

public struct ProviderOAuthSession: Identifiable, Sendable {
    public let profileID: String
    public let providerKind: ProviderKind
    public let sessionID: String
    public let authURL: URL

    public var id: String { sessionID }

    public init(profileID: String, providerKind: ProviderKind, sessionID: String, authURL: URL) {
        self.profileID = profileID
        self.providerKind = providerKind
        self.sessionID = sessionID
        self.authURL = authURL
    }
}

extension APIClient {
    /// Reuses a configured OAuth profile or creates one from the provider's configured model.
    public func prepareProviderOAuth(_ kind: ProviderKind) async throws -> ProviderOAuthSession {
        try Self.validateOAuthKind(kind)

        let config = try await getJSON("/api/config")
        if let profile = config["profiles"]?.arrayValue?.first(where: {
            $0["provider_kind"]?.stringValue == kind.rawValue
                && $0["auth_method"]?.stringValue == "oauth"
        }), let profileID = profile["id"]?.stringValue, !profileID.isEmpty {
            return try await startProviderOAuth(profileID: profileID, kind: kind)
        }

        let providerConfig = kind == .openai ? config["openai"] : config["anthropic"]
        guard let model = providerConfig?["model"]?.stringValue,
            !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else {
            throw APIError(message: "The provider has no configured default model.")
        }

        let name = kind == .openai ? "ChatGPT / Codex" : "Claude"
        let created = try await send(
            "POST", "/api/profiles",
            body: .object([
                "name": .string(name),
                "provider_kind": .string(kind.rawValue),
                "auth_method": .string("oauth"),
                "default_model": .string(model),
                "base_url": .null,
            ]))
        guard let profileID = created["id"]?.stringValue, !profileID.isEmpty else {
            throw APIError(message: "The provider profile could not be created.")
        }
        return try await startProviderOAuth(profileID: profileID, kind: kind)
    }

    public func startProviderOAuth(profileID: String, kind: ProviderKind) async throws
        -> ProviderOAuthSession
    {
        try Self.validateOAuthKind(kind)
        guard !profileID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw APIError(message: "The provider profile is unavailable.")
        }

        let response = try await send(
            "POST", "/api/providers/\(Self.pathSegment(profileID))/connect-oauth/start"
        )
        guard let sessionID = response["session_id"]?.stringValue,
            !sessionID.isEmpty,
            let authURLValue = response["auth_url"]?.stringValue,
            let authURL = Self.validatedOAuthURL(authURLValue, for: kind)
        else {
            throw APIError(message: "The provider returned an unsupported sign-in URL.")
        }
        return ProviderOAuthSession(
            profileID: profileID,
            providerKind: kind,
            sessionID: sessionID,
            authURL: authURL
        )
    }

    public func completeProviderOAuth(_ session: ProviderOAuthSession, redirect: String) async throws
    {
        try Self.validateOAuthKind(session.providerKind)
        guard !session.profileID.isEmpty, !session.sessionID.isEmpty,
            Self.validatedOAuthURL(session.authURL.absoluteString, for: session.providerKind) != nil
        else {
            throw APIError(message: "The provider sign-in session is invalid. Start again.")
        }
        guard !redirect.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw APIError(message: "Paste the provider's redirect URL or authorization code.")
        }

        let response = try await send(
            "POST",
            "/api/providers/\(Self.pathSegment(session.profileID))/connect-oauth/complete",
            body: .object([
                "session_id": .string(session.sessionID),
                "redirect_url": .string(redirect),
            ])
        )
        guard response["status"]?.stringValue == "connected" else {
            throw APIError(message: "The provider sign-in did not complete.")
        }
    }

    private static func validateOAuthKind(_ kind: ProviderKind) throws {
        guard kind == .openai || kind == .anthropic else {
            throw APIError(message: "OAuth sign-in is unavailable for this provider.")
        }
    }

    private static func validatedOAuthURL(_ value: String, for kind: ProviderKind) -> URL? {
        let expectedHost = kind == .openai ? "auth.openai.com" : "claude.ai"
        guard let components = URLComponents(string: value),
            components.scheme?.lowercased() == "https",
            components.host?.lowercased() == expectedHost,
            components.percentEncodedPath == "/oauth/authorize",
            components.user == nil, components.password == nil,
            components.port == nil || components.port == 443,
            components.fragment == nil
        else {
            return nil
        }
        return components.url
    }
}
