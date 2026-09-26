import RushDinoCore
import SwiftUI

/// Settings screen: runtime status, credentials, and read-only security
/// config. The AI model is picked in the chat window; this screen only shows
/// which provider is active. Data is fetched from the server each
/// time the screen opens and after every change.
struct SettingsView: View {
    @Bindable var store: AppStore
    @State private var secret: SecretTarget?
    @State private var pendingClear: CredentialKey?

    var body: some View {
        let settings = store.settings
        // The window toolbar already shows the "Settings" title. The scroll view
        // spans the whole pane so its indicator sits at the window edge, and
        // the content column is centered at a comfortable reading width.
        ScrollView {
            VStack(alignment: .leading, spacing: 32) {
                if let error = store.settingsError, secret == nil {
                    errorBanner(error)
                }
                general
                aiProviders(settings)
                codingAgents
                apiKeys(settings)
                security(settings)
            }
            .frame(maxWidth: Self.columnWidth, alignment: .leading)
            .padding(.horizontal, 40)
            .padding(.vertical, 28)
            .frame(maxWidth: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .disabled(store.settingsBusy)
        .sheet(item: $secret) { SecretEntrySheet(store: store, key: $0.key, context: $0.context) }
        .confirmationDialog(
            "Clear \(pendingClear?.title ?? "this key")?",
            isPresented: presented($pendingClear),
            presenting: pendingClear
        ) { key in
            Button("Clear", role: .destructive) {
                Task { _ = await store.setCredential(key, value: nil) }
            }
        }
    }

    // MARK: Sections

    private var general: some View {
        let live = store.booted && store.error == nil
        return SettingsGroup(title: "General") {
            SettingsRow(label: "Server") {
                StatusText(text: live ? "Connected" : "Starting", color: live ? Theme.moss : Theme.amber)
            }
            SettingsRow(label: "Active provider", value: store.provider?.capitalized ?? "Unavailable")
        }
    }

    @ViewBuilder private func aiProviders(_ settings: SettingsData?) -> some View {
        let active = store.provider?.lowercased()
        SettingsGroup(title: "AI Providers", loading: settings == nil) {
            let openAISet = Self.isSet(settings?.credentials, .openaiAPIKey)
            SettingsRow(label: "OpenAI", detail: "Priority 1 · Default model gpt-5.6-terra") {
                HStack(spacing: 8) {
                    if active == "openai" {
                        Badge(text: "Active")
                    }
                    StatusText(text: openAISet ? "Configured" : "Not set", color: openAISet ? Theme.moss : Theme.ash)
                    Button(openAISet ? "Replace…" : "Set Key…") {
                        secret = SecretTarget(key: .openaiAPIKey, context: "Enter your OpenAI API key (sk-...). Saved in credentials.toml.")
                    }
                    .controlSize(.small)
                    if openAISet {
                        Button("Clear") { pendingClear = .openaiAPIKey }
                            .controlSize(.small)
                    }
                }
            }

            let anthropicSet = Self.isSet(settings?.credentials, .anthropicAPIKey)
            SettingsRow(label: "Anthropic", detail: "Priority 2 · Default model claude-sonnet-5") {
                HStack(spacing: 8) {
                    if active == "anthropic" {
                        Badge(text: "Active")
                    }
                    StatusText(text: anthropicSet ? "Configured" : "Not set", color: anthropicSet ? Theme.moss : Theme.ash)
                    Button(anthropicSet ? "Replace…" : "Set Key…") {
                        secret = SecretTarget(key: .anthropicAPIKey, context: "Enter your Anthropic API key (sk-ant-...). Saved in credentials.toml.")
                    }
                    .controlSize(.small)
                    if anthropicSet {
                        Button("Clear") { pendingClear = .anthropicAPIKey }
                            .controlSize(.small)
                    }
                }
            }

            SettingsRow(label: "Ollama (Local)", detail: "Priority 3 · Runs at http://localhost:11434") {
                HStack(spacing: 8) {
                    if active == "ollama" {
                        Badge(text: "Active")
                    }
                    StatusText(text: "No key required", color: Theme.ash)
                }
            }
        }
    }

    @ViewBuilder private var codingAgents: some View {
        let agents = store.codingAgents ?? []
        let refresh = GroupAction(title: "Refresh", symbol: "arrow.clockwise") {
            Task { await store.refreshCodingAgents() }
        }
        SettingsGroup(title: "Coding Agents", loading: store.codingAgents == nil, empty: agents.isEmpty,
                      emptyText: "Coding agent detection unavailable.", action: refresh) {
            ForEach(agents) { agent in
                SettingsRow(label: agent.name, detail: Self.agentDetail(agent)) {
                    StatusText(text: Self.agentStatusText(agent.status), color: Self.agentStatusColor(agent.status))
                }
            }
        }
    }

    @ViewBuilder private func apiKeys(_ settings: SettingsData?) -> some View {
        SettingsGroup(title: "Search & Tools", loading: settings == nil) {
            ForEach(CredentialKey.serviceKeys) { key in
                let isSet = Self.isSet(settings?.credentials, key)
                SettingsRow(label: key.title) {
                    HStack(spacing: 8) {
                        StatusText(text: isSet ? "Set" : "Not set", color: isSet ? Theme.moss : Theme.ash)
                        Button(isSet ? "Replace…" : "Set…") {
                            secret = SecretTarget(key: key, context: key.settingsContext)
                        }
                        .controlSize(.small)
                        if isSet {
                            Button("Clear") { pendingClear = key }
                                .controlSize(.small)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private func security(_ settings: SettingsData?) -> some View {
        let security = settings?.config?["security"]
        SettingsGroup(title: "Security", loading: settings == nil, empty: security == nil,
                      emptyText: "Security config unavailable.") {
            SettingsRow(label: "Request signing (HMAC)", value: Self.onOff(security?["hmac_auth_enabled"]))
            SettingsRow(label: "Dashboard login", value: Self.onOff(security?["dashboard_auth_enabled"]))
            SettingsRow(label: "TLS", value: security?["tls_mode"]?.stringValue?.capitalized ?? "—")
            SettingsRow(label: "Allowed origins", value: Self.list(security?["allowed_origins"], empty: "Localhost only"))
            SettingsRow(label: "Allowed external hosts", value: Self.list(security?["allowed_external_hosts"], empty: "None"))
            SettingsRow(label: "Readable roots", value: Self.list(security?["allowed_read_roots"], empty: "Data directory"))
        }
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.brick)
            Text(message).font(.system(size: Theme.secondary))
            Spacer()
            Button {
                store.dismissSettingsError()
            } label: {
                Image(systemName: "xmark")
            }
            .buttonStyle(.borderless)
        }
        .padding(12)
        .card(fill: Theme.errorSurface)
    }

    // MARK: Formatting

    private static let columnWidth: CGFloat = 880

    /// Masked credentials read `"***"` when set and null when not.
    private static func isSet(_ credentials: JSONValue?, _ key: CredentialKey) -> Bool {
        guard let value = credentials?[key.rawValue]?.stringValue else { return false }
        return !value.isEmpty
    }

    private static func agentDetail(_ agent: CodingAgent) -> String? {
        let parts = [agent.version, agent.path].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private static func agentStatusText(_ status: CodingAgent.Status) -> String {
        switch status {
        case .connected: "Connected"
        case .signedOut: "Signed out"
        case .notInstalled: "Not installed"
        }
    }

    private static func agentStatusColor(_ status: CodingAgent.Status) -> Color {
        switch status {
        case .connected: Theme.moss
        case .signedOut: Theme.amber
        case .notInstalled: Theme.ash
        }
    }

    private static func onOff(_ value: JSONValue?) -> String {
        guard let enabled = value?.boolValue else { return "—" }
        return enabled ? "On" : "Off"
    }

    private static func list(_ value: JSONValue?, empty: String) -> String {
        let items = value?.arrayValue?.compactMap(\.stringValue) ?? []
        return items.isEmpty ? empty : items.joined(separator: ", ")
    }

    /// Presents a dialog while the optional holds a value; dismissing clears it.
    private func presented<T>(_ item: Binding<T?>) -> Binding<Bool> {
        Binding(get: { item.wrappedValue != nil }, set: { if !$0 { item.wrappedValue = nil } })
    }
}

private struct SecretTarget: Identifiable {
    let key: CredentialKey
    let context: String
    var id: String { key.rawValue }
}

/// Header button on a settings group.
private struct GroupAction {
    let title: String
    let symbol: String
    let perform: () -> Void
}

/// Titled card whose rows are separated by hairlines.
private struct SettingsGroup<Content: View>: View {
    let title: String
    var loading = false
    var empty = false
    var emptyText = ""
    var action: GroupAction?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Eyebrow(text: title)
                Spacer()
                if let action {
                    Button(action: action.perform) {
                        Label(action.title, systemImage: action.symbol)
                            .font(.system(size: Theme.secondary))
                    }
                    .buttonStyle(.borderless)
                }
            }
            VStack(spacing: 0) {
                if loading {
                    ProgressView().controlSize(.small).padding(16)
                } else if empty {
                    Meta(text: emptyText)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(16)
                } else {
                    Group(subviews: content) { rows in
                        ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                            if index > 0 {
                                Rectangle().fill(Theme.ridge).frame(height: 1)
                            }
                            row
                        }
                    }
                }
            }
            .card()
        }
    }
}

/// Label (plus optional detail line) on the left, value or controls on the right.
private struct SettingsRow<Trailing: View>: View {
    let label: String
    var detail: String?
    var detailColor: Color = Theme.ash
    @ViewBuilder let trailing: Trailing

    var body: some View {
        HStack(alignment: .center, spacing: 16) {
            VStack(alignment: .leading, spacing: 3) {
                Text(label).font(.system(size: Theme.secondary, weight: .medium))
                if let detail, !detail.isEmpty {
                    Text(detail)
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(detailColor)
                        .lineLimit(2)
                }
            }
            Spacer(minLength: 12)
            trailing
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(minHeight: 52)
    }
}

extension SettingsRow where Trailing == AnyView {
    init(label: String, value: String) {
        self.init(label: label) {
            AnyView(
                Text(value)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
                    .multilineTextAlignment(.trailing)
                    .textSelection(.enabled)
            )
        }
    }
}

private struct StatusText: View {
    let text: String
    let color: Color

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(.system(size: Theme.secondary)).foregroundStyle(Theme.ash)
        }
    }
}

private struct Badge: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.caption2.weight(.semibold))
            .foregroundStyle(Theme.panel)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Theme.moss, in: Capsule())
    }
}
