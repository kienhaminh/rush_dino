import RushDinoCore
import SwiftUI

struct SettingsView: View {
    @Bindable var store: AppStore
    @State private var secret: SecretTarget?
    @State private var pendingClear: CredentialKey?
    @AppStorage(Appearance.storageKey) private var appearance: Appearance = .system
    @AppStorage(AutonomyNotifier.enabledKey) private var notifications = true
    @State private var launchAtLogin = false
    @State private var loginError: String?

    var body: some View {
        let section = store.settingsSection
        Group {
            if section == .metrics {
                MetricsView(store: store)
            } else {
                page(section, store.settings)
                    .disabled(store.settingsBusy)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .sheet(item: $secret) { SecretEntrySheet(store: store, key: $0.key, context: $0.context).hintHost() }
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

    private func page(_ section: SettingsSection, _ settings: SettingsData?) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                SettingsPageHeader(section: section)
                VStack(alignment: .leading, spacing: 24) {
                    if let error = store.settingsError, secret == nil {
                        errorBanner(error)
                    }
                    switch section {
                    case .general:
                        general
                        behavior
                        EpochRetentionSettingsView(store: store)
                    case .providers: aiProviders(settings)
                    case .codingAgents: codingAgents
                    case .apiKeys: apiKeys(settings)
                    case .security: security(settings)
                    case .metrics: EmptyView()
                    }
                }
            }
            .frame(maxWidth: Self.columnWidth, alignment: .leading)
            .pagePadding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: Sections

    private var general: some View {
        let live = store.booted && store.error == nil
        return SettingsGroup {
            SettingsRow(label: "Server") {
                StatusText(text: live ? "Connected" : "Starting", color: live ? Theme.success : Theme.textMuted)
            }
            SettingsRow(label: "Appearance", detail: "Follow the Mac, or always use the light or the dark appearance.") {
                SegmentedControl("Appearance", selection: $appearance, title: \.title)
                    .fixedSize()
            }
        }
    }

    private var behavior: some View {
        SettingsGroup {
            SettingsRow(label: "Notifications", detail: "Show a macOS alert when an automation or an agent needs your decision, also while RushDino is open.") {
                Toggle("Notifications", isOn: $notifications)
                    .labelsHidden()
            }
            SettingsRow(label: "Open at login", detail: loginDetail, detailColor: loginDetailColor) {
                Toggle("Open at login", isOn: Binding(get: { launchAtLogin }, set: setLaunchAtLogin))
                    .labelsHidden()
                    .disabled(!LoginItem.isAvailable)
            }
        }
        .onAppear { launchAtLogin = LoginItem.isEnabled || LoginItem.needsApproval }
    }

    private var loginDetail: String {
        if let loginError { return loginError }
        if LoginItem.needsApproval { return "Allow RushDino in System Settings → General → Login Items." }
        return "Start RushDino when you sign in, so the local server and the Telegram bot keep running."
    }

    private var loginDetailColor: Color {
        loginError != nil ? Theme.danger : LoginItem.needsApproval ? Theme.attention : Theme.textMuted
    }

    private func setLaunchAtLogin(_ enabled: Bool) {
        do {
            try LoginItem.set(enabled)
            loginError = nil
        } catch {
            loginError = error.localizedDescription
        }
        launchAtLogin = LoginItem.isEnabled || LoginItem.needsApproval
    }

    @ViewBuilder private func aiProviders(_ settings: SettingsData?) -> some View {
        SettingsGroup(loading: settings == nil, footer: "Keys are stored in credentials.toml and never shown again. Models are picked in the chat window.") {
            let openAISet = Self.isSet(settings?.credentials, .openaiAPIKey)
            SettingsRow(label: "OpenAI") {
                HStack(spacing: 8) {
                    StatusText(text: openAISet ? "Configured" : "Not set", color: openAISet ? Theme.success : Theme.textMuted)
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
            SettingsRow(label: "Anthropic") {
                HStack(spacing: 8) {
                    StatusText(text: anthropicSet ? "Configured" : "Not set", color: anthropicSet ? Theme.success : Theme.textMuted)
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

            SettingsRow(label: "Ollama (Local)", detail: "Runs at http://localhost:11434") {
                StatusText(text: "No key required", color: Theme.textMuted)
            }
        }
    }

    @ViewBuilder private var codingAgents: some View {
        let agents = store.codingAgents ?? []
        let refresh = GroupAction(title: "Refresh", symbol: "arrow.clockwise") {
            Task { await store.refreshCodingAgents() }
        }
        SettingsGroup(loading: store.codingAgents == nil, empty: agents.isEmpty,
                      emptyText: "Coding agent detection unavailable.", action: refresh) {
            ForEach(agents) { agent in
                SettingsRow(label: agent.name, detail: Self.agentDetail(agent)) {
                    StatusText(text: Self.agentStatusText(agent.status), color: Self.agentStatusColor(agent.status))
                }
            }
        }
    }

    @ViewBuilder private func apiKeys(_ settings: SettingsData?) -> some View {
        SettingsGroup(loading: settings == nil, footer: "Keys are stored in credentials.toml and never shown again.") {
            ForEach(CredentialKey.serviceKeys) { key in
                let isSet = Self.isSet(settings?.credentials, key)
                SettingsRow(label: key.title) {
                    HStack(spacing: 8) {
                        StatusText(text: isSet ? "Set" : "Not set", color: isSet ? Theme.success : Theme.textMuted)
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
        SettingsGroup(title: "Tool use", loading: settings == nil) {
            SettingsRow(label: "Tool selection", detail: "Jev picks tools before each turn. Without a TypeSafe key or if selection fails, the agent finds tools itself.") {
                SegmentedControl("Tool selection", selection: Binding(
                    get: { ToolSelection(rawValue: settings?.config?["agent"]?["tool_selection"]?.stringValue ?? "jev") ?? .jev },
                    set: { selection in Task { _ = await store.setToolSelection(selection) } }
                ), title: \.title)
                .fixedSize()
            }
            SettingsRow(label: "Assess tool purpose with Jev", detail: "Background estimates of relevance, arguments and results. Uses the TypeSafe key; technical outcomes are always recorded.") {
                Toggle("Assess tool purpose", isOn: Binding(
                    get: { settings?.config?["agent"]?["tool_evaluation"]?.boolValue ?? true },
                    set: { enabled in Task { _ = await store.setToolEvaluation(enabled) } }
                ))
                .labelsHidden()
            }
            SettingsRow(label: "Image generation", detail: "Auto tries OpenAI, then Antigravity Google sign-in, then a Gemini API key when a connection or quota is unavailable. The agent can select a provider explicitly. Sign-in uses account quota; API calls use the key’s billing.") {
                Text("OpenAI / Antigravity / Gemini")
                    .font(.system(size: Theme.body))
                    .foregroundStyle(Theme.textMuted)
            }
        }
    }

    @ViewBuilder private func security(_ settings: SettingsData?) -> some View {
        let security = settings?.config?["security"]
        SettingsGroup(title: "Server access", loading: settings == nil, empty: security == nil,
                      emptyText: "Security config unavailable.",
                      footer: "These values come from the server config and cannot be changed here.") {
            SettingsRow(label: "Request signing (HMAC)", value: Self.onOff(security?["hmac_auth_enabled"]))
            SettingsRow(label: "TLS", value: security?["tls_mode"]?.stringValue?.capitalized ?? "—")
            SettingsRow(label: "Allowed origins", value: Self.list(security?["allowed_origins"], empty: "Localhost only"))
            SettingsRow(label: "Allowed external hosts", value: Self.list(security?["allowed_external_hosts"], empty: "None"))
        }
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.danger)
            Text(message).font(.system(size: Theme.secondary))
            Spacer()
            Button {
                store.dismissSettingsError()
            } label: {
                Image(systemName: "xmark")
            }
            .buttonStyle(.icon)
            .hoverHint("Dismiss")
        }
        .padding(12)
        .card(fill: Theme.dangerSurface)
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
        case .connected: Theme.success
        case .signedOut: Theme.attentionFill
        case .notInstalled: Theme.textMuted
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

/// Page title with the one-line summary of what the section holds.
struct SettingsPageHeader: View {
    let section: SettingsSection

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            PageTitle(text: section.title)
            Text(section.summary)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
        }
    }
}

/// Header button on a settings group.
struct GroupAction {
    let title: String
    let symbol: String
    let perform: () -> Void
}

/// Titled card whose rows are separated by hairlines.
struct SettingsGroup<Content: View>: View {
    var title: String?
    var loading = false
    var empty = false
    var emptyText = ""
    var action: GroupAction?
    var footer: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if title != nil || action != nil {
                HStack {
                    if let title { SectionTitle(text: title) }
                    Spacer()
                    if let action {
                        Button(action: action.perform) {
                            Label(action.title, systemImage: action.symbol)
                                .font(.system(size: Theme.secondary))
                        }
                        .buttonStyle(.ghost)
                    }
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
                                Rectangle().fill(Theme.border).frame(height: 1)
                            }
                            row
                        }
                    }
                }
            }
            .card()
            if let footer {
                Text(footer)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
            }
        }
    }
}

/// Label (plus optional detail line) on the left, value or controls on the right.
struct SettingsRow<Trailing: View>: View {
    let label: String
    var detail: String?
    var detailColor: Color = Theme.textMuted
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
                    .foregroundStyle(Theme.textMuted)
                    .multilineTextAlignment(.trailing)
                    .textSelection(.enabled)
            )
        }
    }
}

struct StatusText: View {
    let text: String
    let color: Color

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(.system(size: Theme.secondary)).foregroundStyle(Theme.textMuted)
        }
    }
}
