import Foundation
import RushDinoCore

enum SettingsConnection { case checking, connected, disconnected }

/// Settings screen data and mutations. Every mutation reloads the screen in
/// place so the groups keep their content instead of flashing a spinner.
extension AppStore {
    var isShowingSettings: Bool { selection == .settings }

    func closeSettings() {
        guard isShowingSettings else { return }
        selection = settingsReturnSelection
    }

    /// Open the settings screen and refresh its data from the server.
    func openSettings() { openSettings(page: .general) }

    func openSettings(page: SettingsPage) {
        settingsPage = page
        selection = .settings
        searchVisible = false
        settingsError = nil
        Task { await reloadSettings() }
        Task { await refreshCodingAgents() }
        Task { await checkSettingsConnection() }
    }

    var settingsServerURL: String { api?.baseURL ?? "http://127.0.0.1:28847" }

    func checkSettingsConnection() async {
        guard !settingsConnectionBusy else { return }
        settingsConnectionBusy = true
        defer { settingsConnectionBusy = false }
        guard let api, let url = URL(string: api.baseURL + "/healthz") else {
            settingsConnection = .disconnected
            return
        }
        let response = try? await URLSession.shared.data(for: URLRequest(url: url, timeoutInterval: 2))
        settingsConnection = (response?.1 as? HTTPURLResponse)?.statusCode == 200 ? .connected : .disconnected
    }

    func retrySettingsConnection() async {
        guard !settingsConnectionBusy else { return }
        settingsConnectionBusy = true
        settingsConnection = .checking
        await restartStoppedSettingsServer()
        settingsConnectionBusy = false
        await checkSettingsConnection()
        if settingsConnection == .connected { await reloadSettings() }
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

    /// Typed profiles for the chat picker, plus the current default.
    /// Reloaded at boot and after every settings mutation.
    func loadProfiles() async {
        guard let api else { return }
        if profiles.isEmpty { profilesLoading = true }
        async let fetched = try? api.getProfiles()
        async let config = try? api.getJSON("/api/config")
        profiles = await fetched ?? []
        defaultProfileID = await config?["default_profile_id"]?.stringValue
        await loadAvailableModels()
        profilesLoading = false
    }

    /// Fetches each profile's model catalog for the chat picker menu.
    /// A profile keeps its single default-model row when its catalog
    /// cannot be loaded, so the menu never breaks on a fetch failure.
    func loadAvailableModels() async {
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
        availableModels = catalogs
    }

    /// Profile the chat picker treats as active.
    var currentProfile: ProviderProfileSummary? {
        profiles.first(where: { $0.id == defaultProfileID }) ?? profiles.first
    }

    func setToolEvaluation(_ enabled: Bool) async -> Bool {
        await runSettingsMutation { api in try await api.setToolEvaluation(enabled) }
    }

    func setToolSelection(_ selection: ToolSelection) async -> Bool {
        await runSettingsMutation { api in try await api.setToolSelection(selection) }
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
