import RushDinoCore
import SwiftUI

struct SettingsView: View {
    @Bindable var store: AppStore
    @State private var secret: SecretTarget?
    @State private var oauthProvider: ProviderKind?
    @State private var pendingClear: CredentialKey?
    @AppStorage(Appearance.storageKey) private var appearance: Appearance = .system
    @AppStorage(AutonomyNotifier.enabledKey) private var notifications = true
    @AppStorage("floatingChatEnabled") private var floatingChat = true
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
        .sheet(item: $oauthProvider) { ProviderOAuthSheet(store: store, kind: $0).hintHost() }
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
            VStack(alignment: .leading, spacing: 26) {
                SettingsPageHeader(section: section, action: section == .codingAgents ? refreshAgents : nil)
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
            .frame(maxWidth: Self.columnWidth, alignment: .leading)
            .padding(.horizontal, 32)
            .padding(.top, 34)
            .padding(.bottom, 32)
            .frame(maxWidth: .infinity)
        }
    }

    // MARK: Sections

    @ViewBuilder private var general: some View {
        let live = store.booted && store.bootFailure == nil
        SettingsGroup {
            SettingsRow(
                label: "Server",
                detail: store.bootFailure == nil ? nil : "RushDino could not reach the local server. Check that it is running, then retry.",
                status: StatusLine(
                    dot: live ? .ok : store.bootFailure == nil ? .idle : .bad,
                    text: live ? "Connected" : store.bootFailure == nil ? "Starting" : "Disconnected",
                    detail: store.api?.baseURL,
                    monoDetail: true
                )
            ) {
                if store.bootFailure != nil {
                    Button("Retry connection", systemImage: "arrow.clockwise") { store.retryBoot() }
                        .buttonStyle(.settings(.soft))
                }
            }
        }
        SettingsGroup {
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
            SettingsRow(label: "Floating chat", detail: "Keep the small chat bar at the bottom right of every page except Chat.") {
                Toggle("Floating chat", isOn: $floatingChat)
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
        loginError != nil ? Theme.danger : LoginItem.needsApproval ? Theme.attention : Theme.textSubtle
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
        ProviderOAuthSection(store: store, settings: settings) { oauthProvider = $0 }
        SettingsGroup(
            title: "Background work",
            loading: settings == nil,
            footer: "Used for scheduled jobs, agent inbox, Plans and Telegram. Chat uses the model selected in its composer."
        ) {
            backgroundModelRow
        }
        SettingsGroup(title: "API keys", loading: settings == nil, footer: "Keys are stored in credentials.toml and never shown again. Pick a provider and model in the chat composer for each turn.") {
            providerRow("OpenAI", key: .openaiAPIKey, kind: "openai", settings, context: "Enter your OpenAI API key (sk-...). Saved in credentials.toml.")
            providerRow("Anthropic", key: .anthropicAPIKey, kind: "anthropic", settings, context: "Enter your Anthropic API key (sk-ant-...). Saved in credentials.toml.")
            SettingsRow(
                label: "Ollama (Local)",
                status: StatusLine(dot: .idle, text: "No key required", detail: modelDetail(kind: "ollama") ?? "Runs at http://localhost:11434")
            ) {}
        }
        OpenRouterProfilesSection(store: store)
    }

    private var backgroundModelRow: some View {
        let choice = store.backgroundModelChoice
        let profile = choice.flatMap { choice in store.profiles.first { $0.id == choice.profileID } }
        let detail = if let choice {
            "\(profile?.name ?? choice.profileID) · \(choice.model)"
        } else {
            "Choose a provider and model for background work."
        }
        return SettingsRow(
            label: "Background model",
            detail: detail,
            status: StatusLine(
                dot: choice == nil ? .attention : .ok,
                text: choice == nil ? "Not selected" : "Configured"
            )
        ) {
            if store.profiles.isEmpty {
                Text(store.profilesLoading ? "Loading providers…" : "Connect a provider below")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
            } else {
                backgroundModelMenu
            }
            if choice != nil {
                Button("Clear") {
                    Task { _ = await store.setBackgroundModel(nil) }
                }
                .buttonStyle(.settings(.destructiveLink))
                .disabled(store.settingsBusy)
            }
        }
    }

    private var backgroundModelMenu: some View {
        Menu {
            ForEach(store.profiles) { profile in
                Menu(profile.name) {
                    ForEach(backgroundModels(for: profile)) { model in
                        Button {
                            Task {
                                _ = await store.setBackgroundModel(
                                    ProviderModelChoice(profileID: profile.id, model: model.id)
                                )
                            }
                        } label: {
                            HStack {
                                Text(model.displayName)
                                ModelMetadataBadges(model: model)
                                if store.backgroundModelChoice == ProviderModelChoice(profileID: profile.id, model: model.id) {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }
            }
        } label: {
            Text("Choose model…")
        }
        .menuStyle(.button)
        .buttonStyle(.settings(.soft))
        .disabled(store.settingsBusy || store.profilesLoading)
    }

    private func backgroundModels(for profile: ProviderProfileSummary) -> [AvailableModel] {
        profile.modelOptions(catalog: store.availableModels[profile.id])
    }

    private func providerRow(
        _ name: String, key: CredentialKey, kind: String, _ settings: SettingsData?, context: String
    ) -> some View {
        let isSet = Self.isSet(settings?.credentials, key)
        return SettingsRow(
            label: name,
            status: StatusLine(
                dot: isSet ? .ok : .idle,
                text: isSet ? "Configured" : "Not set",
                detail: modelDetail(kind: kind) ?? "No model profile configured"
            )
        ) {
            keyButtons(key, isSet: isSet, context: context)
        }
    }

    private func modelDetail(kind: String) -> String? {
        store.profiles.first { $0.providerKind == kind }.map { "Default model \($0.defaultModel)" }
    }

    /// "Set API key…" for a missing key; "Replace key…" and "Clear key" for a saved one.
    @ViewBuilder private func keyButtons(_ key: CredentialKey, isSet: Bool, context: String) -> some View {
        if isSet {
            Button("Replace key…") { secret = SecretTarget(key: key, context: context) }
                .buttonStyle(.settings(.soft))
            Button("Clear key") { pendingClear = key }
                .buttonStyle(.settings(.destructiveLink))
        } else {
            Button("Set API key…") { secret = SecretTarget(key: key, context: context) }
                .buttonStyle(.settings(.tint))
        }
    }

    private var refreshAgents: GroupAction {
        GroupAction(title: "Refresh", symbol: "arrow.clockwise") { Task { await store.refreshCodingAgents() } }
    }

    @ViewBuilder private var codingAgents: some View {
        let agents = store.codingAgents ?? []
        SettingsGroup(loading: store.codingAgents == nil, empty: agents.isEmpty, emptyText: "Coding agent detection unavailable.") {
            ForEach(agents) { agent in
                SettingsRow(
                    label: agent.name,
                    status: StatusLine(
                        dot: Self.agentDot(agent.status),
                        text: Self.agentStatusText(agent.status),
                        detail: Self.agentDetail(agent),
                        monoDetail: true
                    )
                ) {}
            }
        }
    }

    @ViewBuilder private func apiKeys(_ settings: SettingsData?) -> some View {
        SettingsGroup(loading: settings == nil, footer: "Keys are stored in credentials.toml and never shown again.") {
            ForEach(CredentialKey.serviceKeys) { key in
                let isSet = Self.isSet(settings?.credentials, key)
                SettingsRow(
                    label: key.title,
                    detail: key == .typesafeAPIKey
                        ? "Jev sends conversation text and Memory and Knowledge Graph candidates to TypeSafe to select what to keep and use."
                        : nil,
                    status: StatusLine(dot: isSet ? .ok : .idle, text: isSet ? "Set" : "Not set")
                ) {
                    keyButtons(key, isSet: isSet, context: key.settingsContext)
                }
            }
        }
        SettingsGroup(title: "Tool use", loading: settings == nil) {
            SettingsRow(
                label: "Shell sandbox",
                detail: store.shellSandbox == false
                    ? "macOS cannot run sandbox-exec here, so shell commands run without a sandbox and each one that can write asks you first."
                    : "Shell commands and coding agents write only in the agent's workspace, its Project's folders, temp directories and package caches.",
                status: StatusLine(
                    dot: store.shellSandbox == false ? .attention : store.shellSandbox == nil ? .idle : .ok,
                    text: store.shellSandbox == false ? "Off" : store.shellSandbox == nil ? "Checking" : "On"
                )
            ) {}
            SettingsRow(label: "Model and effort selection", detail: "Auto lets Jev select the best model tier and reasoning effort for each request. Without a TypeSafe key or if routing fails, the default model runs. Manual uses the model and effort chosen in the chat picker.") {
                SegmentedControl("Model selection", selection: Binding(
                    get: { ModelSelection(rawValue: settings?.config?["agent"]?["model_selection"]?.stringValue ?? "manual") ?? .manual },
                    set: { selection in store.setModelSelection(selection.rawValue) }
                ), title: \.title)
                .fixedSize()
            }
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
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
            }
        }
    }

    @ViewBuilder private func security(_ settings: SettingsData?) -> some View {
        let security = settings?.config?["security"]
        SettingsGroup(title: "Server access", badge: "Read-only", loading: settings == nil, empty: security == nil,
                      emptyText: "Security config unavailable.",
                      footer: "These values come from the server config and cannot be changed here.") {
            SettingsRow(label: "Request signing (HMAC)") {
                if let enabled = security?["hmac_auth_enabled"]?.boolValue {
                    StatusText(text: enabled ? "On" : "Off", color: enabled ? Tone.success.mark : Theme.textSubtle)
                } else {
                    Text("—").foregroundStyle(Theme.textMuted)
                }
            }
            SettingsRow(label: "TLS", value: security?["tls_mode"]?.stringValue?.capitalized ?? "—")
            SettingsRow(label: "Allowed origins") {
                chips(security?["allowed_origins"], empty: "Localhost only")
            }
            SettingsRow(label: "Allowed external hosts") {
                chips(security?["allowed_external_hosts"], empty: "None")
            }
        }
    }

    @ViewBuilder private func chips(_ value: JSONValue?, empty: String) -> some View {
        let items = value?.arrayValue?.compactMap(\.stringValue) ?? []
        if items.isEmpty {
            Text(empty).font(.system(size: 12.5)).foregroundStyle(Theme.textMuted)
        } else {
            HStack(spacing: 6) { ForEach(items, id: \.self) { SettingsChip(text: $0) } }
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

    private static func agentDot(_ status: CodingAgent.Status) -> StatusLine.Dot {
        switch status {
        case .connected: .ok
        case .signedOut: .attention
        case .notInstalled: .idle
        }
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
