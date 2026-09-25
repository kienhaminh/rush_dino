import Foundation

// MARK: - Settings vocabulary

/// Provider kinds as serialized by the server (`rename_all = "lowercase"`).
public enum ProviderKind: String, CaseIterable, Identifiable, Sendable {
    case anthropic, openai, ollama

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .anthropic: "Anthropic"
        case .openai: "OpenAI"
        case .ollama: "Ollama"
        }
    }

    /// Hosted providers reject profiles without an API key; Ollama runs locally.
    public var requiresAPIKey: Bool { self != .ollama }
}

/// Chat channels whose adapters can be toggled from Settings.
public enum SettingsChannel: String, CaseIterable, Identifiable, Sendable {
    case telegram, discord, slack

    public var id: String { rawValue }
    public var title: String { rawValue.capitalized }

    /// Credential fields the adapter needs to connect.
    public var credentials: [CredentialKey] {
        switch self {
        case .telegram: [.telegramBotToken]
        case .discord: [.discordBotToken]
        case .slack: [.slackBotToken, .slackAppToken]
        }
    }
}

/// Top-level secret fields in `credentials.toml`.
public enum CredentialKey: String, CaseIterable, Identifiable, Sendable {
    case braveAPIKey = "brave_api_key"
    case geminiAPIKey = "gemini_api_key"
    case telegramBotToken = "telegram_bot_token"
    case discordBotToken = "discord_bot_token"
    case slackBotToken = "slack_bot_token"
    case slackAppToken = "slack_app_token"

    public var id: String { rawValue }

    /// Service keys shown in the API keys group; channel tokens live with their channel.
    /// Model provider keys are stored per profile, not here.
    public static let serviceKeys: [CredentialKey] = [.braveAPIKey, .geminiAPIKey]

    public var title: String {
        switch self {
        case .braveAPIKey: "Brave Search API key"
        case .geminiAPIKey: "Gemini API key (images)"
        case .telegramBotToken: "Bot token"
        case .discordBotToken: "Bot token"
        case .slackBotToken: "Bot token (xoxb-…)"
        case .slackAppToken: "App token (xapp-…)"
        }
    }
}

/// Editable fields of a model profile. `apiKey == nil` leaves the stored key
/// untouched on update (an empty string would clear it server-side).
public struct ProfileDraft: Sendable, Equatable {
    public var name: String
    public var providerKind: ProviderKind
    public var defaultModel: String
    public var baseURL: String
    public var apiKey: String?
    /// Auth method of a saved profile (`apikey`, `oauth`, `none`); nil for a new one.
    public private(set) var storedAuthMethod: String?

    public init(name: String = "", providerKind: ProviderKind = .anthropic, defaultModel: String = "",
                baseURL: String = "", apiKey: String? = nil) {
        self.name = name
        self.providerKind = providerKind
        self.defaultModel = defaultModel
        self.baseURL = baseURL
        self.apiKey = apiKey
    }

    /// OAuth profiles authenticate through the connect flow, not a pasted key.
    public var usesOAuth: Bool { storedAuthMethod == "oauth" }

    /// Draft prefilled from a `/api/profiles` item; the key is never readable.
    public init(profile: JSONValue) {
        self.init(
            name: profile["name"]?.stringValue ?? "",
            providerKind: profile["provider_kind"]?.stringValue.flatMap(ProviderKind.init(rawValue:)) ?? .anthropic,
            defaultModel: profile["default_model"]?.stringValue ?? "",
            baseURL: profile["base_url"]?.stringValue ?? ""
        )
        storedAuthMethod = profile["auth_method"]?.stringValue
    }

    /// Keeps a saved profile's method; a key added to a keyless profile switches it to `apikey`.
    fileprivate var authMethod: String {
        let hasNewKey = !(apiKey ?? "").isEmpty
        if let storedAuthMethod, !(storedAuthMethod == "none" && hasNewKey) {
            return storedAuthMethod
        }
        return providerKind.requiresAPIKey || hasNewKey ? "apikey" : "none"
    }

    fileprivate var baseURLValue: JSONValue {
        let trimmed = baseURL.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? .null : .string(trimmed)
    }
}

// MARK: - Requests

extension APIClient {
    /// Masked credentials: set fields read `"***"`, unset fields are null.
    public func credentials() async throws -> JSONValue {
        try await getJSON("/api/credentials")
    }

    @discardableResult
    public func createProfile(_ draft: ProfileDraft) async throws -> JSONValue {
        var body: [String: JSONValue] = [
            "name": .string(draft.name),
            "provider_kind": .string(draft.providerKind.rawValue),
            "auth_method": .string(draft.authMethod),
            "default_model": .string(draft.defaultModel),
            "base_url": draft.baseURLValue,
        ]
        if let key = draft.apiKey, !key.isEmpty { body["api_key"] = .string(key) }
        return try await send("POST", "/api/profiles", body: .object(body))
    }

    /// The provider kind is fixed after creation; the server ignores it here.
    public func updateProfile(id: String, _ draft: ProfileDraft) async throws {
        var body: [String: JSONValue] = [
            "name": .string(draft.name),
            "auth_method": .string(draft.authMethod),
            "default_model": .string(draft.defaultModel),
            "base_url": draft.baseURLValue,
        ]
        if let key = draft.apiKey, !key.isEmpty, !draft.usesOAuth { body["api_key"] = .string(key) }
        try await send("PUT", "/api/profiles/\(Self.pathSegment(id))", body: .object(body))
    }

    public func deleteProfile(id: String) async throws {
        try await send("DELETE", "/api/profiles/\(Self.pathSegment(id))")
    }

    /// Switching the default provider resets every chat session server-side.
    public func setDefaultProfile(id: String) async throws {
        try await send("PATCH", "/api/config", body: .object(["default_profile_id": .string(id)]))
    }

    /// Model catalog for a saved profile.
    public func profileModels(id: String) async throws -> [String] {
        let models = try await getJSON("/api/providers/\(Self.pathSegment(id))/models").arrayValue ?? []
        return models.compactMap { $0["id"]?.stringValue }
    }

    public func setChannelEnabled(_ channel: SettingsChannel, enabled: Bool) async throws {
        let patch: JSONValue = .object([
            "gateway": .object([channel.rawValue: .object(["enabled": .bool(enabled)])]),
        ])
        try await send("PATCH", "/api/config", body: patch)
    }

    public func restartChannel(_ channel: SettingsChannel) async throws {
        try await send("POST", "/api/gateway/adapters/\(channel.rawValue)/restart")
    }

    /// Store a secret, or clear it with `nil`.
    public func setCredential(_ key: CredentialKey, value: String?) async throws {
        try await send("PATCH", "/api/credentials", body: .object([key.rawValue: value.map(JSONValue.string) ?? .null]))
    }
}
