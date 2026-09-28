import RushDinoCore

extension AppStore {
    func updateTelegramConfiguration(
        enabled: Bool,
        allowedUserIDs: [Int64],
        allowedGroupIDs: [Int64] = [],
        groupResponseMode: String = "selective",
        groupCooldownSecs: Int = 60
    ) async -> Bool {
        guard let api, !settingsBusy else { return false }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            try await api.updateTelegramConfiguration(
                enabled: enabled,
                allowedUserIDs: allowedUserIDs,
                allowedGroupIDs: allowedGroupIDs,
                groupResponseMode: groupResponseMode,
                groupCooldownSecs: groupCooldownSecs
            )
            await reloadSettings()
            return true
        } catch {
            settingsError = Self.telegramSettingsMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    private static func telegramSettingsMessage(for error: Error) -> String {
        switch (error as? APIError)?.statusCode {
        case 400: "The server rejected these Telegram settings. Check the values and try again."
        case 404: "Telegram settings are not available on this server version."
        case 409: "This change needs a server restart. Quit and reopen RushDino, then try again."
        case 401, 403: "The server refused the request."
        default: "Telegram settings could not be saved. Check the server connection and try again."
        }
    }
}
