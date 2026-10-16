import Foundation

// MARK: - Settings vocabulary

/// Provider kinds as serialized by the server (`rename_all = "lowercase"`).
public enum ProviderKind: String, CaseIterable, Identifiable, Sendable {
    case anthropic, openai, openrouter, opencode, ollama

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .anthropic: "Anthropic"
        case .openai: "OpenAI"
        case .openrouter: "OpenRouter"
        case .opencode: "OpenCode"
        case .ollama: "Ollama"
        }
    }

    /// Hosted providers reject profiles without an API key; Ollama runs locally.
    public var requiresAPIKey: Bool { self != .ollama }
}

public enum ToolSelection: String, CaseIterable, Identifiable, Sendable {
    case jev, agent

    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .jev: "Jev"
        case .agent: "Agent"
        }
    }
}

public enum ModelSelection: String, CaseIterable, Identifiable, Sendable {
    case manual, auto

    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .manual: "Manual"
        case .auto: "Auto"
        }
    }
}

/// Top-level secret fields in `credentials.toml`.
public enum CredentialKey: String, CaseIterable, Identifiable, Sendable {
    case openaiAPIKey = "openai_api_key"
    case anthropicAPIKey = "anthropic_api_key"
    case braveAPIKey = "brave_api_key"
    case geminiAPIKey = "gemini_api_key"
    case typesafeAPIKey = "typesafe_api_key"
    case telegramBotToken = "telegram_bot_token"

    public var id: String { rawValue }

    /// Service keys shown in the search and tools group.
    public static let serviceKeys: [CredentialKey] = [.braveAPIKey, .geminiAPIKey, .typesafeAPIKey]

    public var title: String {
        switch self {
        case .openaiAPIKey: "OpenAI API key"
        case .anthropicAPIKey: "Anthropic API key"
        case .braveAPIKey: "Brave Search API key"
        case .geminiAPIKey: "Gemini API key (images)"
        case .typesafeAPIKey: "TypeSafe API key"
        case .telegramBotToken: "Telegram bot token"
        }
    }

    public var settingsContext: String {
        switch self {
        case .typesafeAPIKey:
            "Jev sends conversation text, tool descriptions and redacted tool-call excerpts, and Memory and Knowledge Graph candidates to TypeSafe to select what to keep and use. The key is stored in credentials.toml."
        case .telegramBotToken:
            "Messages and agent replies pass through your Telegram bot while the local RushDino server is running. The token is stored in credentials.toml and never shown again."
        default:
            "Stored in credentials.toml, never shown again."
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

// MARK: - Profiles

/// A model profile from `GET /api/profiles` (snake_case). Extra fields the
/// UI does not need are ignored on decode.
public struct ProviderProfileSummary: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let providerKind: String
    public let defaultModel: String

    enum CodingKeys: String, CodingKey {
        case id, name
        case providerKind = "provider_kind"
        case defaultModel = "default_model"
    }

    public var providerTitle: String {
        ProviderKind(rawValue: providerKind)?.title ?? providerKind.capitalized
    }

    public func modelOptions(catalog: [AvailableModel]?) -> [AvailableModel] {
        var options = catalog ?? []
        if !options.contains(where: { $0.id == defaultModel }) {
            options.insert(AvailableModel(id: defaultModel, name: nil), at: 0)
        }
        let promoted = options.filter(\.isNewFree).sorted {
            if $0.isStealth != $1.isStealth { return $0.isStealth }
            return ($0.openRouter?.freeDetectedAt ?? 0) > ($1.openRouter?.freeDetectedAt ?? 0)
        }
        let promotedIDs = Set(promoted.map(\.id))
        return promoted + options.filter { !promotedIDs.contains($0.id) }
    }
}

public struct OpenRouterModelMetadata: Decodable, Hashable, Sendable {
    public let isFree: Bool
    public let isStealth: Bool
    public let freeDetectedAt: TimeInterval?

    enum CodingKeys: String, CodingKey {
        case isFree = "is_free"
        case isStealth = "is_stealth"
        case freeDetectedAt = "free_detected_at"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        isFree = try container.decodeIfPresent(Bool.self, forKey: .isFree) ?? false
        isStealth = try container.decodeIfPresent(Bool.self, forKey: .isStealth) ?? false
        freeDetectedAt = try container.decodeIfPresent(TimeInterval.self, forKey: .freeDetectedAt)
    }
}

/// One entry of a profile's model catalog (`GET /api/providers/:id/models`).
public struct AvailableModel: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String?
    public let openRouter: OpenRouterModelMetadata?
    /// Catalog-wide free flag (OpenCode); OpenRouter reports it in its own metadata.
    public let freeFlag: Bool?

    enum CodingKeys: String, CodingKey {
        case id, name
        case openRouter = "openrouter"
        case freeFlag = "is_free"
    }

    public init(
        id: String, name: String?, openRouter: OpenRouterModelMetadata? = nil, freeFlag: Bool? = nil
    ) {
        self.id = id
        self.name = name
        self.openRouter = openRouter
        self.freeFlag = freeFlag
    }

    public var displayName: String { name?.isEmpty == false ? name! : id }
    public var isFree: Bool { freeFlag == true || openRouter?.isFree == true }
    public var isStealth: Bool { openRouter?.isStealth == true }
    public var isNewFree: Bool { isNewFree(at: .now) }

    public func isNewFree(at now: Date = .now) -> Bool {
        guard isFree, let detectedAt = openRouter?.freeDetectedAt else { return false }
        let age = now.timeIntervalSince1970 - detectedAt
        return age >= 0 && age < 7 * 24 * 60 * 60
    }
}

public struct ProviderCatalogSync: Decodable, Sendable {
    public let ok: Bool
    public let source: String
    public let verification: String
    public let remoteVerified: Bool
    public let message: String
    public let modelCount: Int

    enum CodingKeys: String, CodingKey {
        case ok, source, verification, message
        case remoteVerified
        case modelCount
    }
}

public struct ProviderModelChoice: Hashable, Sendable {
    public let profileID: String
    public let model: String

    public init(profileID: String, model: String) {
        self.profileID = profileID
        self.model = model
    }
}

// MARK: - Requests

extension APIClient {
    public func getProfiles() async throws -> [ProviderProfileSummary] {
        try await get("/api/profiles")
    }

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

    /// Model catalog for a saved profile.
    public func profileModels(id: String) async throws -> [String] {
        try await profileModelInfos(id: id).map(\.id)
    }

    /// Model catalog entries (id + display name) for a saved profile.
    public func profileModelInfos(id: String) async throws -> [AvailableModel] {
        try await get("/api/providers/\(Self.pathSegment(id))/models")
    }

    /// Forces a provider catalog refresh and reports whether the server used
    /// the remote API or its durable cache. This does not verify credentials.
    public func syncProviderCatalog(id: String) async throws -> ProviderCatalogSync {
        try await get("/api/providers/\(Self.pathSegment(id))/verify")
    }

    public func setToolEvaluation(_ enabled: Bool) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "agent": .object(["tool_evaluation": .bool(enabled)])
        ]))
    }

    public func setToolSelection(_ selection: ToolSelection) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "agent": .object(["tool_selection": .string(selection.rawValue)])
        ]))
    }

    public func setModelSelection(_ selection: ModelSelection) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "agent": .object(["model_selection": .string(selection.rawValue)])
        ]))
    }

    public func setChatModelChoice(profileID: String, model: String) async throws {
        let saved = try await send("PATCH", "/api/config", body: .object([
            "chat_model_choice": .object([
                "profile_id": .string(profileID),
                "model": .string(model)
            ]),
            "agent": .object(["model_selection": .string("manual")])
        ]))
        guard saved["chat_model_choice"]?["profile_id"]?.stringValue == profileID,
              saved["chat_model_choice"]?["model"]?.stringValue == model.trimmingCharacters(in: .whitespacesAndNewlines) else {
            throw APIError(message: "The server did not save the chat model choice. Restart the updated runtime and try again.")
        }
    }

    public func setThinkingLevel(_ level: String) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "agent": .object(["thinking_level": .string(level)])
        ]))
        _ = try? await send("PATCH", "/api/system/thinking-level", body: .object([
            "level": .string(level)
        ]))
    }

    public func setEpochRetentionDays(_ days: Int) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "prompt": .object(["epoch_retention_days": .number(Double(days))])
        ]))
    }

    /// Store a secret, or clear it with `nil`.
    public func setCredential(_ key: CredentialKey, value: String?) async throws {
        try await send("PATCH", "/api/credentials", body: .object([key.rawValue: value.map(JSONValue.string) ?? .null]))
    }
}

// MARK: - Coding agents

/// A coding-agent CLI from `GET /api/coding-agents`.
public struct CodingAgent: Decodable, Identifiable, Hashable, Sendable {
    public enum Status: String, Decodable, Sendable {
        case notInstalled = "not_installed"
        case signedOut = "signed_out"
        case connected
    }

    public let id: String
    public let name: String
    public let status: Status
    public let path: String?
    public let version: String?
}

extension APIClient {
    public func codingAgents() async throws -> [CodingAgent] {
        try await get("/api/coding-agents")
    }
}
