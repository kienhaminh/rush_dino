import Foundation
import RushDinoCore

extension AppStore {
    func beginOpenRouterOAuth(callbackURL: URL, state: String) async -> OpenRouterOAuthSession? {
        guard !settingsBusy else { return nil }
        guard let api else {
            settingsError = "The server is not ready. Try connecting again shortly."
            return nil
        }

        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }

        do {
            return try await api.startOpenRouterOAuth(callbackURL: callbackURL, state: state)
        } catch {
            guard !Task.isCancelled else { return nil }
            settingsError = Self.openRouterOAuthMessage(for: error)
            return nil
        }
    }

    func finishOpenRouterOAuth(_ session: OpenRouterOAuthSession, redirectURL: String) async -> Bool {
        guard !settingsBusy else {
            settingsError = "Settings are being updated. Try OpenRouter sign-in again."
            return false
        }
        guard let api else {
            settingsError = "The server is not ready. Try connecting again shortly."
            return false
        }

        settingsBusy = true
        settingsError = nil
        defer { settingsBusy = false }

        do {
            let profileID = try await api.completeOpenRouterOAuth(session, redirectURL: redirectURL)
            await reloadSettings()
            guard !Task.isCancelled else { return false }
            switchChatModel(profileID: profileID, model: "openrouter/auto")
            return true
        } catch {
            guard !Task.isCancelled else { return false }
            settingsError = Self.openRouterOAuthMessage(for: error)
            await reloadSettings()
            return false
        }
    }

    func cancelOpenRouterOAuth(sessionID: String) async {
        guard let api else { return }
        do {
            try await api.cancelOpenRouterOAuth(sessionID: sessionID)
        } catch {}
    }

    private static func openRouterOAuthMessage(for error: Error) -> String {
        switch (error as? APIError)?.statusCode {
        case 400: "OpenRouter sign-in expired or was rejected. Try again."
        case 404: "OpenRouter sign-in is unavailable. Settings have been refreshed."
        case 409: "This change needs a server restart. Quit and reopen RushDino, then try again."
        case 401, 403: "The server refused the OpenRouter sign-in request."
        default: "Could not connect to OpenRouter. Try again."
        }
    }
}
