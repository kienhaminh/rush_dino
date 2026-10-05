import Foundation
import RushDinoCore

/// Settings screen data and mutations. Every mutation reloads the screen in
/// place so the groups keep their content instead of flashing a spinner.
extension AppStore {
    /// Open the settings screen and refresh its data from the server.
    func openSettings(_ section: SettingsSection? = nil) {
        if let section { settingsSection = section }
        if selection != .settings { selectionBeforeSettings = selection }
        selection = .settings
        settingsError = nil
        Task { await reloadSettings() }
        Task { await refreshCodingAgents() }
    }

    /// Leave Settings for the page that was open before it.
    func closeSettings() {
        let previous = selectionBeforeSettings
        selectionBeforeSettings = nil
        selection = (previous == .settings ? nil : previous) ?? .workspace(.chat)
    }

    func reloadSettings() async {
        guard let api else { return }
        async let profiles = try? api.getJSON("/api/profiles")
        async let config = try? api.getJSON("/api/config")
        async let credentials = try? api.credentials()
        settings = SettingsData(
            profiles: await profiles,
            config: await config,
            credentials: await credentials
        )
        await loadProfiles()
    }

    /// Typed provider profiles and model catalogs for the chat picker.
    /// Reloaded at boot and after every settings mutation.
    func loadProfiles() async {
        guard let api else { return }
        let requestID = UUID()
        profilesRequestID = requestID
        if profiles.isEmpty { profilesLoading = true }
        async let fetched = try? api.getProfiles()
        async let config = try? api.getJSON("/api/config")
        async let credentials = try? api.credentials()
        async let health = try? api.get("/healthz", as: HealthResponse.self)
        let previousChoice = chatModelChoice
        let loadedProfiles = await fetched ?? []
        let loadedConfig = await config
        let loadedHealth = await health
        let loadedCredentials = await credentials
        guard profilesRequestID == requestID else { return }
        profiles = loadedProfiles
        if let loadedHealth {
            chatReady = loadedHealth.chatReady ?? loadedHealth.connectionRequired.map { !$0 } ?? chatReady
        }
        backgroundModelChoice = Self.modelChoice(from: loadedConfig?["background_model"])
        if let loadedCredentials {
            hasTypeSafeKey = !(loadedCredentials[CredentialKey.typesafeAPIKey.rawValue]?.stringValue ?? "").isEmpty
        }
        let agentConfig = loadedConfig?["agent"]
        modelSelection = agentConfig?["model_selection"]?.stringValue ?? "manual"
        currentThinkingLevel = agentConfig?["thinking_level"]?.stringValue ?? "medium"
        let choiceToKeep = chatModelChoice ?? previousChoice
        if chatModelChoiceWasPicked,
           let choiceToKeep,
           profiles.contains(where: { $0.id == choiceToKeep.profileID }) {
            chatModelChoice = choiceToKeep
        } else if let profile = Self.initialChatProfile(profiles, credentials: loadedCredentials, chatReady: chatReady) {
            chatModelChoice = ProviderModelChoice(
                profileID: profile.id,
                model: profile.defaultModel
            )
            chatModelChoiceWasPicked = false
        } else {
            chatModelChoice = nil
            chatModelChoiceWasPicked = false
        }
        await loadAvailableModels(for: loadedProfiles, requestID: requestID)
        guard profilesRequestID == requestID else { return }
        profilesLoading = false
    }

    /// Fetches each profile's model catalog for the chat picker menu.
    /// A profile keeps its single default-model row when its catalog
    /// cannot be loaded, so the menu never breaks on a fetch failure.
    func loadAvailableModels(for profiles: [ProviderProfileSummary], requestID: UUID) async {
        guard let api else { return }
        var catalogs: [String: [AvailableModel]] = [:]
        await withTaskGroup(of: (String, [AvailableModel]?).self) { group in
            for profile in profiles {
                group.addTask {
                    (profile.id, try? await api.profileModelInfos(id: profile.id))
                }
            }
            for await (id, models) in group {
                if let models, !models.isEmpty {
                    catalogs[id] = models
                }
            }
        }
        guard profilesRequestID == requestID else { return }
        availableModels = catalogs
    }

    func refreshOpenRouterCatalogsWhileVisible() async {
        while !Task.isCancelled {
            do {
                try await Task.sleep(for: .seconds(60))
            } catch {
                return
            }
            guard !Task.isCancelled,
                  selection == .settings,
                  settingsSection == .providers else { return }
            await refreshOpenRouterCatalogs()
        }
    }

    private func refreshOpenRouterCatalogs() async {
        guard let api,
              selection == .settings,
              settingsSection == .providers else { return }
        let requestID = profilesRequestID
        let openRouterProfiles = profiles.filter { $0.providerKind == ProviderKind.openrouter.rawValue }
        guard !openRouterProfiles.isEmpty else { return }

        var catalogs: [String: [AvailableModel]] = [:]
        await withTaskGroup(of: (String, [AvailableModel]?).self) { group in
            for profile in openRouterProfiles {
                group.addTask {
                    (profile.id, try? await api.profileModelInfos(id: profile.id))
                }
            }
            for await (id, models) in group {
                if let models { catalogs[id] = models }
            }
        }
        guard !Task.isCancelled,
              profilesRequestID == requestID,
              selection == .settings,
              settingsSection == .providers else { return }
        var merged = availableModels
        for (id, models) in catalogs { merged[id] = models }
        availableModels = merged
    }

    private static func initialChatProfile(
        _ profiles: [ProviderProfileSummary],
        credentials: JSONValue?,
        chatReady: Bool?
    ) -> ProviderProfileSummary? {
        if let configured = profiles.first(where: { profileHasCredentials($0, credentials: credentials) }) {
            return configured
        }
        guard chatReady == true else { return nil }
        return profiles.first(where: { $0.providerKind == "ollama" }) ?? profiles.first
    }

    private static func profileHasCredentials(_ profile: ProviderProfileSummary, credentials: JSONValue?) -> Bool {
        let secrets = credentials?["profiles"]?[profile.id]
        let fields = ["api_key", "access_token", "refresh_token"]
        if fields.contains(where: { hasSecret(secrets?[$0]) }) { return true }
        let legacyKey: String? = switch profile.providerKind {
        case "openai": "openai_api_key"
        case "anthropic": "anthropic_api_key"
        default: nil
        }
        return legacyKey.map { hasSecret(credentials?[$0]) } ?? false
    }

    private static func hasSecret(_ value: JSONValue?) -> Bool {
        guard let value = value?.stringValue else { return false }
        return !value.isEmpty
    }

    /// Profile selected for chat turns.
    var currentProfile: ProviderProfileSummary? {
        guard chatReady != false, let chatModelChoice else { return nil }
        return profiles.first(where: { $0.id == chatModelChoice.profileID })
    }

    var currentChatModel: String? {
        guard chatReady != false else { return nil }
        return chatModelChoice?.model
    }

    func setBackgroundModel(_ selection: ProviderModelChoice?) async -> Bool {
        await runSettingsMutation { api in try await api.setBackgroundModel(selection) }
    }

    func createOpenRouterProfile(name: String, apiKey: String, defaultModel: String, baseURL: String) async -> Bool {
        guard let api, !settingsBusy else { return false }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            let profile = try await api.createProfile(ProfileDraft(
                name: name,
                providerKind: .openrouter,
                defaultModel: defaultModel,
                baseURL: baseURL,
                apiKey: apiKey
            ))
            guard let profileID = profile["id"]?.stringValue else {
                throw APIError(message: "The server did not return the new provider profile.")
            }
            await reloadSettings()
            switchChatModel(profileID: profileID, model: defaultModel)
            return true
        } catch {
            settingsError = Self.settingsMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    func deleteOpenRouterProfile(id: String) async -> Bool {
        await runSettingsMutation { api in try await api.deleteProfile(id: id) }
    }

    func syncOpenRouterCatalog(id: String) async -> ProviderCatalogSync? {
        guard let api, !settingsBusy else { return nil }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            let result = try await api.syncProviderCatalog(id: id)
            await reloadSettings()
            return result
        } catch {
            settingsError = Self.settingsMessage(for: error)
            await reloadSettings()
            return nil
        }
    }

    private static func modelChoice(from value: JSONValue?) -> ProviderModelChoice? {
        guard let profileID = value?["profile_id"]?.stringValue,
              let model = value?["model"]?.stringValue,
              !profileID.isEmpty, !model.isEmpty else { return nil }
        return ProviderModelChoice(profileID: profileID, model: model)
    }

    func setToolEvaluation(_ enabled: Bool) async -> Bool {
        await runSettingsMutation { api in try await api.setToolEvaluation(enabled) }
    }

    func setToolSelection(_ selection: ToolSelection) async -> Bool {
        await runSettingsMutation { api in try await api.setToolSelection(selection) }
    }

    func setEpochRetentionDays(_ days: Int) async -> Bool {
        guard !epochRetentionCleanupRunning else { return false }
        let saved = await runSettingsMutation { api in try await api.setEpochRetentionDays(days) }
        if saved {
            epochRetentionStale = true
            _ = await refreshEpochRetentionReport()
        }
        return saved
    }

    func setCredential(_ key: CredentialKey, value: String?) async -> Bool {
        await runSettingsMutation { api in try await api.setCredential(key, value: value) }
    }

    /// Runs each agent CLI's `--version`, so it is kept out of `reloadSettings`.
    func refreshCodingAgents() async {
        guard let api else { return }
        codingAgents = (try? await api.codingAgents()) ?? []
    }

    func dismissSettingsError() {
        settingsError = nil
    }

    private func runSettingsMutation(_ body: @MainActor (APIClient) async throws -> Void) async -> Bool {
        guard let api, !settingsBusy else { return false }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            try await body(api)
            await reloadSettings()
            return true
        } catch {
            settingsError = Self.settingsMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    /// Response bodies are never surfaced; map the status to a safe message.
    private static func settingsMessage(for error: Error) -> String {
        switch (error as? APIError)?.statusCode {
        case 400: "The server rejected these values. Check the fields and try again."
        case 404: "That item no longer exists. The list has been refreshed."
        case 409: "This change needs a server restart. Quit and reopen RushDino, then try again."
        case 401, 403: "The server refused the request."
        default: "The change could not be saved. Try again."
        }
    }
}
