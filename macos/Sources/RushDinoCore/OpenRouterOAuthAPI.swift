import Foundation

public struct OpenRouterOAuthSession: Identifiable, Sendable {
    public let profileID: String
    public let sessionID: String
    public let authURL: URL
    public let callbackURL: URL
    public let state: String

    public var id: String { sessionID }

    public init(
        profileID: String,
        sessionID: String,
        authURL: URL,
        callbackURL: URL,
        state: String
    ) {
        self.profileID = profileID
        self.sessionID = sessionID
        self.authURL = authURL
        self.callbackURL = callbackURL
        self.state = state
    }
}

extension APIClient {
    public func startOpenRouterOAuth(callbackURL: URL, state: String) async throws
        -> OpenRouterOAuthSession
    {
        guard Self.validatedOpenRouterCallbackURL(callbackURL) != nil,
            !state.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else {
            throw APIError(message: "The local sign-in callback is invalid. Start again.")
        }

        let response = try await send(
            "POST", "/api/providers/openrouter/connect/start",
            body: .object([
                "callback_url": .string(callbackURL.absoluteString),
                "state": .string(state),
            ])
        )
        guard let profileID = response["profile_id"]?.stringValue, !profileID.isEmpty,
            let sessionID = response["session_id"]?.stringValue, !sessionID.isEmpty
        else {
            throw APIError(message: "OpenRouter returned an unsupported sign-in URL.")
        }
        guard let authURLValue = response["auth_url"]?.stringValue,
            let authURL = Self.validatedOpenRouterAuthURL(
                authURLValue,
                callbackURL: callbackURL,
                state: state
            )
        else {
            try? await cancelOpenRouterOAuth(sessionID: sessionID)
            throw APIError(message: "OpenRouter returned an unsupported sign-in URL.")
        }
        return OpenRouterOAuthSession(
            profileID: profileID,
            sessionID: sessionID,
            authURL: authURL,
            callbackURL: callbackURL,
            state: state
        )
    }

    @discardableResult
    public func completeOpenRouterOAuth(
        _ session: OpenRouterOAuthSession,
        redirectURL: String
    ) async throws -> String {
        guard Self.validatedOpenRouterAuthURL(
            session.authURL.absoluteString,
            callbackURL: session.callbackURL,
            state: session.state
        ) != nil,
            !session.profileID.isEmpty, !session.sessionID.isEmpty,
            Self.validatedOpenRouterRedirectURL(redirectURL, for: session) != nil
        else {
            throw APIError(message: "The OpenRouter sign-in callback is invalid. Start again.")
        }

        let response = try await send(
            "POST", "/api/providers/openrouter/connect/complete",
            body: .object([
                "session_id": .string(session.sessionID),
                "redirect_url": .string(redirectURL),
            ])
        )
        guard response["status"]?.stringValue == "connected",
            let profileID = response["profile_id"]?.stringValue,
            profileID == session.profileID
        else {
            throw APIError(message: "The OpenRouter sign-in did not complete.")
        }
        return profileID
    }

    public func cancelOpenRouterOAuth(sessionID: String) async throws {
        guard !sessionID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw APIError(message: "The OpenRouter sign-in session is invalid.")
        }
        let response = try await send(
            "POST", "/api/providers/openrouter/connect/cancel",
            body: .object(["session_id": .string(sessionID)])
        )
        guard response["status"]?.stringValue == "cancelled" else {
            throw APIError(message: "The OpenRouter sign-in session could not be cancelled.")
        }
    }

    private static func validatedOpenRouterAuthURL(
        _ value: String,
        callbackURL: URL,
        state: String
    ) -> URL? {
        guard let components = URLComponents(string: value),
            components.scheme?.lowercased() == "https",
            components.host?.lowercased() == "openrouter.ai",
            components.percentEncodedPath == "/auth",
            components.user == nil, components.password == nil,
            components.port == nil || components.port == 443,
            components.fragment == nil
        else {
            return nil
        }

        let queryItems = components.queryItems ?? []
        let callbacks = queryItems.filter { $0.name == "callback_url" }
        let states = queryItems.filter { $0.name == "state" }
        let challengeMethods = queryItems.filter { $0.name == "code_challenge_method" }
        let challenges = queryItems.filter { $0.name == "code_challenge" }
        let challenge = challenges.first?.value
        let challengeAlphabet = CharacterSet(
            charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-"
        )
        guard callbacks.count == 1, states.count == 1,
            callbacks.first?.value == callbackURL.absoluteString,
            states.first?.value == state,
            challengeMethods.count == 1, challengeMethods.first?.value == "S256",
            challenges.count == 1, let challenge, challenge.utf8.count == 43,
            challenge.unicodeScalars.allSatisfy({ challengeAlphabet.contains($0) })
        else {
            return nil
        }
        return components.url
    }

    private static func validatedOpenRouterCallbackURL(_ url: URL) -> URLComponents? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
            components.scheme?.lowercased() == "http",
            components.host?.lowercased() == "localhost",
            components.percentEncodedPath == "/openrouter/callback",
            let port = components.port, (1...65_535).contains(port),
            components.user == nil, components.password == nil,
            components.query == nil, components.fragment == nil
        else {
            return nil
        }
        return components
    }

    private static func validatedOpenRouterRedirectURL(
        _ value: String,
        for session: OpenRouterOAuthSession
    ) -> URL? {
        guard let callback = validatedOpenRouterCallbackURL(session.callbackURL),
            let components = URLComponents(string: value),
            components.scheme?.lowercased() == "http",
            components.host?.lowercased() == "localhost",
            components.port == callback.port,
            components.percentEncodedPath == callback.percentEncodedPath,
            components.user == nil, components.password == nil,
            components.fragment == nil
        else {
            return nil
        }

        let queryItems = components.queryItems ?? []
        let states = queryItems.filter { $0.name == "state" }
        let codes = queryItems.filter { $0.name == "code" }
        let errors = queryItems.filter { $0.name == "error" }
        guard Set(queryItems.map(\.name)).count == queryItems.count,
            states.count == 1, states.first?.value == session.state,
            codes.count == 1, !(codes.first?.value ?? "").isEmpty, errors.isEmpty
        else {
            return nil
        }
        return components.url
    }
}
