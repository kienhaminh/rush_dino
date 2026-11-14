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

    /// Typed provider profiles and OpenRouter model catalogs for Settings.
    /// Reloaded at boot and after every settings mutation.
    func loadProfiles() async {
        guard let api else { return }
        let requestID = UUID()
        profilesRequestID = requestID
        if profiles.isEmpty { profilesLoading = true }
        async let fetched = try? api.getProfiles()
        async let health = try? api.get("/healthz", as: HealthResponse.self)
        let loadedProfiles = await fetched ?? []
        let loadedHealth = await health
        guard profilesRequestID == requestID else { return }
        let previousChatReady = chatReady
        profiles = loadedProfiles
        if let loadedHealth {
            chatReady = loadedHealth.chatReady ?? loadedHealth.connectionRequired.map { !$0 } ?? chatReady
        }
        await loadOpenRouterCatalogs(for: loadedProfiles, requestID: requestID)
        guard profilesRequestID == requestID else { return }
        profilesLoading = false
        if chatReady == false || previousChatReady == false && chatReady == true {
            await reloadHistory()
            conversationFeed?.start()
        }
    }

    /// Fetches each OpenRouter profile's model catalog for Settings. A profile without a
    /// loadable catalog simply has no entry.
    private func loadOpenRouterCatalogs(for profiles: [ProviderProfileSummary], requestID: UUID) async {
        guard let api else { return }
        var catalogs: [String: [AvailableModel]] = [:]
        await withTaskGroup(of: (String, [AvailableModel]?).self) { group in
            for profile in profiles where profile.providerKind == ProviderKind.openrouter.rawValue {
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

    func createOpenRouterProfile(name: String, apiKey: String, defaultModel: String, baseURL: String) async -> Bool {
        guard let api, !settingsBusy else { return false }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            try await api.createProfile(ProfileDraft(
                name: name,
                providerKind: .openrouter,
                defaultModel: defaultModel,
                baseURL: baseURL,
                apiKey: apiKey
            ))
            await reloadSettings()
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

    func setToolEvaluation(_ enabled: Bool) async -> Bool {
        await runSettingsMutation { api in try await api.setToolEvaluation(enabled) }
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
