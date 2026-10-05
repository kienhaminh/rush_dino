import Foundation
import RushDinoCore

extension AppStore {
    func beginProviderOAuth(_ kind: ProviderKind) async -> ProviderOAuthSession? {
        guard !settingsBusy else { return nil }
        guard let api else {
            settingsError = "The server is not ready. Try connecting again shortly."
            await reloadSettings()
            return nil
        }

        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }

        do {
            let session = try await api.prepareProviderOAuth(kind)
            await reloadSettings()
            return session
        } catch {
            settingsError = Self.providerOAuthMessage(for: error)
            await reloadSettings()
            return nil
        }
    }

    func finishProviderOAuth(_ session: ProviderOAuthSession, redirect: String) async -> Bool {
        guard !settingsBusy else { return false }
        guard let api else {
            settingsError = "The server is not ready. Try connecting again shortly."
            await reloadSettings()
            return false
        }

        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }

        do {
            try await api.completeProviderOAuth(session, redirect: redirect)
            await reloadSettings()
            return true
        } catch {
            settingsError = Self.providerOAuthMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    private static func providerOAuthMessage(for error: Error) -> String {
        switch (error as? APIError)?.statusCode {
        case 400: "Provider sign-in expired or was rejected. Start the connection again."
        case 404: "That provider profile is unavailable. Settings have been refreshed."
        case 409: "This change needs a server restart. Quit and reopen RushDino, then try again."
        case 401, 403: "The server refused the sign-in request."
        default: "Could not connect to the provider. Try again."
        }
    }
}
