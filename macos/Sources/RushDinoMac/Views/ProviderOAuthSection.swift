import RushDinoCore
import SwiftUI

struct ProviderOAuthSection: View {
    @Bindable var store: AppStore
    let settings: SettingsData?
    let signIn: (ProviderKind) -> Void

    var body: some View {
        SettingsGroup(title: "Subscriptions", loading: settings == nil,
                      footer: "Sign in with your ChatGPT/Codex or Claude account.") {
            accountRow(.openai, title: "ChatGPT / Codex")
            accountRow(.anthropic, title: "Claude")
        }
    }

    private func accountRow(_ kind: ProviderKind, title: String) -> some View {
        let connected = settings?.profiles?.arrayValue?.contains { profile in
            guard profile["provider_kind"]?.stringValue == kind.rawValue,
                  profile["auth_method"]?.stringValue == "oauth",
                  let id = profile["id"]?.stringValue else { return false }
            return ["access_token", "refresh_token"].contains { field in
                !(settings?.credentials?["profiles"]?[id]?[field]?.stringValue ?? "").isEmpty
            }
        } ?? false
        return SettingsRow(
            label: title,
            status: StatusLine(dot: connected ? .ok : .idle, text: connected ? "Signed in" : "Not signed in")
        ) {
            Button(connected ? "Sign in again…" : "Sign in…") { signIn(kind) }
                .buttonStyle(.settings(connected ? .soft : .tint))
                .accessibilityLabel(connected ? "Sign in to \(title) again" : "Sign in to \(title)")
                .disabled(store.settingsBusy)
        }
    }
}
