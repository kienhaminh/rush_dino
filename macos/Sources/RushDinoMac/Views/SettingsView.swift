import RushDinoCore
import SwiftUI

enum SettingsPage: String, CaseIterable, Identifiable {
    case general, metrics, providers, agents, keys, security

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: "General"
        case .metrics: "Metrics"
        case .providers: "Providers"
        case .agents: "Coding Agents"
        case .keys: "API Keys"
        case .security: "Security"
        }
    }

    var symbol: AppIcon.Name {
        switch self {
        case .general: .settings
        case .metrics: .metrics
        case .providers: .chip
        case .agents: .term
        case .keys: .key
        case .security: .shield
        }
    }

    var detail: String {
        switch self {
        case .general: "Appearance, behavior and your local server connection."
        case .metrics: "Usage, cost and latency across your workspace."
        case .providers: "Manage the AI providers available to your workspace."
        case .agents: "Availability and sign-in status of supported coding agents."
        case .keys: "Credentials for search and connected tools."
        case .security: "Authentication and network access for your local server."
        }
    }
}

struct SettingsView: View {
    @Bindable var store: AppStore
    private var page: SettingsPage { store.settingsPage }
    @State private var secret: SecretTarget?
    @State private var pendingClear: CredentialKey?

    var body: some View {
        let settings = store.settings
        HStack(spacing: 0) {
            sidebar
                .frame(width: 236)
                .background(Theme.chrome)

            PagePanel {
                HStack(spacing: 8) {
                    AppIcon(.settings)
                        .foregroundStyle(Theme.icon)
                    Text("Settings")
                        .foregroundStyle(Theme.textMuted)
                    Text("/").foregroundStyle(Theme.textSubtle)
                    Text(page.title)
                        .fontWeight(.semibold)
                    Spacer()
                }
                .font(.system(size: Theme.secondary))
                .padding(.horizontal, 20)
                .frame(height: 44)
                .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

            } content: {
                if page == .metrics {
                    MetricsView(store: store)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 24) {
                            HStack(alignment: .center, spacing: 16) {
                                VStack(alignment: .leading, spacing: 6) {
                                    Text(page.title)
                                        .font(.system(size: 22, weight: .semibold))
                                    Text(page.detail)
                                        .font(.system(size: Theme.secondary))
                                        .foregroundStyle(Theme.textSubtle)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Spacer(minLength: 0)
                                if page == .agents {
                                    Button {
                                        Task { await store.refreshCodingAgents() }
                                    } label: {
                                        Label("Refresh", icon: .refresh)
                                    }
                                    .buttonStyle(.ghost)
                                }
                            }

                            if let error = store.settingsError, secret == nil {
                                errorBanner(error)
                            }

                            pageContent(settings)
                        }
                        .frame(maxWidth: Self.columnWidth, alignment: .leading)
                        .padding(.horizontal, 32)
                        .padding(.vertical, 28)
                        .frame(maxWidth: .infinity, alignment: .top)
                    }
                }
            }
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 12))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.border))
            .padding(.top, 8)
            .padding(.bottom, 8)
            .padding(.trailing, 8)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.chrome)
        .disabled(store.settingsBusy)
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

    // MARK: Sections

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 18) {
            Button(action: store.closeSettings) {
                Label("Back to workspace", icon: .chevL)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .contentShape(RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .padding(.bottom, -14)

            navGroup("Workspace", pages: [.general, .metrics])
            navGroup("AI", pages: [.providers, .agents])
            navGroup("Access", pages: [.keys, .security])
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .padding(.top, 56)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func navGroup(_ title: String, pages: [SettingsPage]) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.system(size: Theme.micro, weight: .semibold))
                .foregroundStyle(Theme.textSubtle)
                .padding(.horizontal, 10)
                .padding(.bottom, 3)
            ForEach(pages) { destination in
                Button {
                    store.settingsPage = destination
                } label: {
                    Label(destination.title, icon: destination.symbol)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(page == destination ? Theme.text : Theme.textMuted)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 10)
                        .frame(height: 30)
                        .background(
                            page == destination ? Theme.selection : Color.clear,
                            in: RoundedRectangle(cornerRadius: 8)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(page == destination ? .isSelected : [])
            }
        }
    }

    @ViewBuilder private func pageContent(_ settings: SettingsData?) -> some View {
        switch page {
        case .general: SettingsGeneralView(store: store)
        case .metrics: EmptyView()
        case .providers: aiProviders(settings)
        case .agents: codingAgents
        case .keys: apiKeys(settings)
        case .security: security(settings)
        }
    }

    @ViewBuilder private func aiProviders(_ settings: SettingsData?) -> some View {
        SettingsGroup(title: "AI providers", loading: settings == nil, flat: true, titleVisible: false) {
            let openAISet = Self.isSet(settings?.credentials, .openaiAPIKey)
            SettingsRow(label: "OpenAI") {
                HStack(spacing: 8) {
                    StatusText(text: openAISet ? "Configured" : "Not set", color: openAISet ? Theme.success : Theme.textMuted)
                    Button(openAISet ? "Replace key…" : "Set API key…") {
                        secret = SecretTarget(key: .openaiAPIKey, context: "Enter your OpenAI API key (sk-...). Saved in credentials.toml.")
                    }
                    .controlSize(.small)
                    if openAISet {
                        Button("Clear key") { pendingClear = .openaiAPIKey }
                            .controlSize(.small)
                    }
                }
            }

            let anthropicSet = Self.isSet(settings?.credentials, .anthropicAPIKey)
            SettingsRow(label: "Anthropic") {
                HStack(spacing: 8) {
                    StatusText(text: anthropicSet ? "Configured" : "Not set", color: anthropicSet ? Theme.success : Theme.textMuted)
                    Button(anthropicSet ? "Replace key…" : "Set API key…") {
                        secret = SecretTarget(key: .anthropicAPIKey, context: "Enter your Anthropic API key (sk-ant-...). Saved in credentials.toml.")
                    }
                    .controlSize(.small)
                    if anthropicSet {
                        Button("Clear key") { pendingClear = .anthropicAPIKey }
                            .controlSize(.small)
                    }
                }
            }

            SettingsRow(label: "Ollama (Local)", detail: "Runs at http://localhost:11434") {
                StatusText(text: "No key required", color: Theme.textMuted)
            }
        }
        Text("Keys are stored in credentials.toml and never shown again. Models are picked in the chat window.")
            .font(.system(size: Theme.micro))
            .foregroundStyle(Theme.textSubtle)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private var codingAgents: some View {
        let agents = store.codingAgents ?? []
        SettingsGroup(title: "Coding agents", loading: store.codingAgents == nil, empty: agents.isEmpty,
                      emptyText: "Coding agent detection unavailable.", flat: true, titleVisible: false) {
            ForEach(agents) { agent in
                SettingsRow(label: agent.name, detail: Self.agentDetail(agent)) {
                    StatusText(text: Self.agentStatusText(agent.status), color: Self.agentStatusColor(agent.status))
                }
            }
        }
    }

    @ViewBuilder private func apiKeys(_ settings: SettingsData?) -> some View {
        SettingsGroup(title: "Search and tools", loading: settings == nil, flat: true) {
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
            ForEach(CredentialKey.serviceKeys) { key in
                let isSet = Self.isSet(settings?.credentials, key)
                SettingsRow(label: key.title) {
                    HStack(spacing: 8) {
                        StatusText(text: isSet ? "Set" : "Not set", color: isSet ? Theme.success : Theme.textMuted)
                        Button(isSet ? "Replace key…" : "Set API key…") {
                            secret = SecretTarget(key: key, context: key.settingsContext)
                        }
                        .controlSize(.small)
                        if isSet {
                            Button("Clear key") { pendingClear = key }
                                .controlSize(.small)
                        }
                    }
                }
            }
        }
        Text("Keys are stored in credentials.toml and never shown again.")
            .font(.system(size: Theme.micro))
            .foregroundStyle(Theme.textSubtle)
    }

    @ViewBuilder private func security(_ settings: SettingsData?) -> some View {
        let security = settings?.config?["security"]
        SettingsGroup(title: "Server access", loading: settings == nil, empty: security == nil,
                      emptyText: "Security config unavailable.", flat: true) {
            SettingsRow(label: "Request signing (HMAC)", value: Self.onOff(security?["hmac_auth_enabled"]))
            SettingsRow(label: "TLS", value: security?["tls_mode"]?.stringValue?.capitalized ?? "—")
            SettingsRow(label: "Allowed origins", value: Self.list(security?["allowed_origins"], empty: "Localhost only"))
            SettingsRow(label: "Allowed external hosts", value: Self.list(security?["allowed_external_hosts"], empty: "None"))
        }
        Text("These values come from the server config and cannot be changed here.")
            .font(.system(size: Theme.micro))
            .foregroundStyle(Theme.textSubtle)
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            AppIcon(.warning).foregroundStyle(Theme.danger)
            Text(message).font(.system(size: Theme.secondary))
            Spacer()
            Button {
                store.dismissSettingsError()
            } label: {
                AppIcon(.x)
            }
            .buttonStyle(.icon)
            .hoverHint("Dismiss")
            .accessibilityLabel("Dismiss settings error")
        }
        .padding(12)
        .card(fill: Theme.dangerSurface)
    }

    // MARK: Formatting

    private static let columnWidth: CGFloat = 680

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

/// Header button on a settings group.
struct GroupAction {
    let title: String
    let symbol: AppIcon.Name
    let perform: () -> Void
}

/// Rows separated by hairlines, optionally wrapped in a card surface.
struct SettingsGroup<Content: View>: View {
    let title: String
    var loading = false
    var empty = false
    var emptyText = ""
    var action: GroupAction?
    var flat = false
    var titleVisible = true
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: titleVisible ? 10 : 0) {
            if titleVisible {
                HStack {
                    SectionTitle(text: title)
                    Spacer()
                    if let action {
                        Button(action: action.perform) {
                            Label(action.title, icon: action.symbol)
                                .font(.system(size: Theme.secondary))
                        }
                        .buttonStyle(.ghost)
                    }
                }
            }
            if flat { rows } else { rows.card() }
        }
    }

    private var rows: some View {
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
                        row.frame(minHeight: flat ? 68 : 52)
                    }
                }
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
                        .fixedSize(horizontal: false, vertical: true)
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
