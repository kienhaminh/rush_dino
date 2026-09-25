import RushDinoCore

/// Settings screen data and mutations. Every mutation reloads the screen in
/// place so the groups keep their content instead of flashing a spinner.
extension AppStore {
    /// Open the settings screen and refresh its data from the server.
    func openSettings() {
        selection = .settings
        settingsError = nil
        Task { await reloadSettings() }
    }

    func reloadSettings() async {
        guard let api else { return }
        async let profiles = try? api.getJSON("/api/profiles")
        async let channels = try? api.getJSON("/api/gateway/adapters")
        async let config = try? api.getJSON("/api/config")
        async let credentials = try? api.credentials()
        settings = SettingsData(
            profiles: await profiles,
            channels: await channels,
            config: await config,
            credentials: await credentials
        )
    }

    func setDefaultProfile(id: String) {
        mutateSettings { api in
            try await api.setDefaultProfile(id: id)
            self.provider = (try? await api.get("/healthz", as: HealthResponse.self))?.provider
        }
    }

    /// Creates the profile when `id` is nil. Returns whether it saved.
    func saveProfile(id: String?, _ draft: ProfileDraft) async -> Bool {
        await runSettingsMutation { api in
            if let id {
                try await api.updateProfile(id: id, draft)
            } else {
                try await api.createProfile(draft)
            }
            self.provider = (try? await api.get("/healthz", as: HealthResponse.self))?.provider
        }
    }

    func deleteProfile(id: String) {
        mutateSettings { api in
            try await api.deleteProfile(id: id)
            self.provider = (try? await api.get("/healthz", as: HealthResponse.self))?.provider
        }
    }

    func profileModels(id: String) async -> [String] {
        guard let api else { return [] }
        return (try? await api.profileModels(id: id)) ?? []
    }

    func setChannelEnabled(_ channel: SettingsChannel, enabled: Bool) {
        mutateSettings { api in try await api.setChannelEnabled(channel, enabled: enabled) }
    }

    func restartChannel(_ channel: SettingsChannel) {
        mutateSettings { api in try await api.restartChannel(channel) }
    }

    /// Stores a secret, or clears it with `nil`. Returns whether it saved.
    func setCredential(_ key: CredentialKey, value: String?) async -> Bool {
        await runSettingsMutation { api in try await api.setCredential(key, value: value) }
    }

    func dismissSettingsError() {
        settingsError = nil
    }

    private func mutateSettings(_ body: @escaping @MainActor (APIClient) async throws -> Void) {
        Task { await runSettingsMutation(body) }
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
        case 422: "This setting is locked while orchestration pilot mode is active."
        case 401, 403: "The server refused the request."
        default: "The change could not be saved. Try again."
        }
    }
}
