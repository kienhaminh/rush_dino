import RushDinoCore

extension AppStore {
    func openTelegramChannel() {
        selection = .telegramChannel
        settingsError = nil
    }

    func createTelegramPairing() async -> TelegramPairingLink? {
        guard let api, !settingsBusy else { return nil }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            let link = try await api.createTelegramPairing()
            await reloadSettings()
            return link
        } catch {
            settingsError = Self.telegramPairingMessage(for: error)
            await reloadSettings()
            return nil
        }
    }

    func cancelTelegramPairing() async -> Bool {
        await runTelegramPairingMutation { try await $0.cancelTelegramPairing() }
    }

    func unpairTelegramUser(_ userID: Int64) async -> Bool {
        await runTelegramPairingMutation { try await $0.unpairTelegramUser(userID) }
    }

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

    private func runTelegramPairingMutation(_ mutation: @MainActor (APIClient) async throws -> Void) async -> Bool {
        guard let api, !settingsBusy else { return false }
        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }
        do {
            try await mutation(api)
            await reloadSettings()
            return true
        } catch {
            settingsError = Self.telegramPairingMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    private static func telegramPairingMessage(for error: Error) -> String {
        switch (error as? APIError)?.statusCode {
        case 400: "Telegram could not verify this bot token. Check the token and try again."
        case 404: "Account pairing is unavailable on this server version."
        case 401, 403: "The server refused the Telegram pairing request."
        case 409: "Telegram pairing is already changing. Refresh the status and try again."
        default: "Telegram pairing could not be completed. Check the server connection and try again."
        }
    }
}
