import RushDinoCore
import SwiftUI

/// Settings screen: runtime status, model profiles, channel adapters, API
/// keys, and read-only security config. Data is fetched from the server each
/// time the screen opens and after every change.
struct SettingsView: View {
    @Bindable var store: AppStore
    @State private var editing: ProfileEditorTarget?
    @State private var secret: SecretTarget?
    @State private var pendingDefault: JSONValue?
    @State private var pendingDelete: JSONValue?
    @State private var pendingClear: CredentialKey?

    var body: some View {
        let settings = store.settings
        // The window toolbar already shows the "Settings" title. The scroll view
        // spans the whole pane so its indicator sits at the window edge, and
        // the content column is centered at a comfortable reading width.
        ScrollView {
            VStack(alignment: .leading, spacing: 32) {
                if let error = store.settingsError, editing == nil, secret == nil {
                    errorBanner(error)
                }
                general
                models(settings)
                channels(settings)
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
        .sheet(item: $editing) { ProfileEditorSheet(store: store, target: $0) }
        .sheet(item: $secret) { SecretEntrySheet(store: store, key: $0.key, context: $0.context) }
        .confirmationDialog(
            "Make \(pendingDefault?["name"]?.stringValue ?? "this profile") the default?",
            isPresented: presented($pendingDefault),
            presenting: pendingDefault
        ) { profile in
            Button("Make Default") {
                if let id = profile["id"]?.stringValue { store.setDefaultProfile(id: id) }
            }
        } message: { _ in
            Text("Switching the default model resets every chat session.")
        }
        .confirmationDialog(
            "Delete \(pendingDelete?["name"]?.stringValue ?? "this profile")?",
            isPresented: presented($pendingDelete),
            presenting: pendingDelete
        ) { profile in
            Button("Delete", role: .destructive) {
                if let id = profile["id"]?.stringValue { store.deleteProfile(id: id) }
            }
        } message: { _ in
            Text("Its stored API key is removed too. If it is the default, the first remaining profile takes over.")
        }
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
            SettingsRow(label: "Active provider", value: store.provider ?? "Unavailable")
        }
    }

    @ViewBuilder private func models(_ settings: SettingsData?) -> some View {
        let profiles = settings?.profiles?.arrayValue
        let defaultID = settings?.config?["default_profile_id"]?.stringValue
        SettingsGroup(
            title: "Models",
            loading: settings == nil,
            empty: profiles?.isEmpty ?? true,
            emptyText: "No model profiles yet. Add one to start chatting.",
            action: GroupAction(title: "Add Profile", symbol: "plus") {
                editing = ProfileEditorTarget(profileID: nil, draft: ProfileDraft())
            }
        ) {
            ForEach(Array((profiles ?? []).enumerated()), id: \.offset) { _, profile in
                let id = profile["id"]?.stringValue
                let isDefault = id != nil && id == defaultID
                SettingsRow(
                    label: profile["name"]?.stringValue ?? "Profile",
                    detail: [
                        profile["provider_kind"]?.stringValue.flatMap(ProviderKind.init(rawValue:))?.title,
                        profile["default_model"]?.stringValue,
                    ].compactMap { $0 }.joined(separator: " · ")
                ) {
                    HStack(spacing: 8) {
                        if isDefault {
                            Badge(text: "Default")
                        } else {
                            Button("Make Default") { pendingDefault = profile }
                                .controlSize(.small)
                        }
                        Menu {
                            Button("Edit…") {
                                if let id { editing = ProfileEditorTarget(profileID: id, draft: ProfileDraft(profile: profile)) }
                            }
                            Divider()
                            Button("Delete…", role: .destructive) { pendingDelete = profile }
                        } label: {
                            Image(systemName: "ellipsis")
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .help("More actions")
                    }
                }
            }
        }
    }

    @ViewBuilder private func channels(_ settings: SettingsData?) -> some View {
        let adapters = settings?.channels?["items"]?.arrayValue ?? []
        SettingsGroup(title: "Channels", loading: settings == nil) {
            ForEach(SettingsChannel.allCases) { channel in
                let enabled = settings?.config?["gateway"]?[channel.rawValue]?["enabled"]?.boolValue ?? false
                let adapter = adapters.first { $0["channelId"]?.stringValue == channel.rawValue }
                let missing = channel.credentials.filter { !Self.isSet(settings?.credentials, $0) }
                SettingsRow(
                    label: channel.title,
                    detail: channelDetail(enabled: enabled, adapter: adapter, missing: missing),
                    detailColor: adapter?["lastError"]?.stringValue != nil || (enabled && !missing.isEmpty)
                        ? Theme.brick : Theme.ash
                ) {
                    HStack(spacing: 8) {
                        if enabled, let status = adapter?["status"]?.stringValue {
                            StatusText(text: status.capitalized, color: Self.statusColor(status))
                        }
                        Menu {
                            ForEach(channel.credentials) { key in
                                Button("\(Self.isSet(settings?.credentials, key) ? "Replace" : "Set") \(key.title)…") {
                                    secret = SecretTarget(key: key, context: "\(channel.title) channel")
                                }
                            }
                            if enabled {
                                Divider()
                                Button("Restart Adapter") { store.restartChannel(channel) }
                            }
                        } label: {
                            Image(systemName: "ellipsis")
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .help("Tokens and restart")
                        Toggle(
                            "",
                            isOn: Binding(
                                get: { enabled },
                                set: { store.setChannelEnabled(channel, enabled: $0) }
                            )
                        )
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .labelsHidden()
                    }
                }
            }
        }
    }

    @ViewBuilder private func apiKeys(_ settings: SettingsData?) -> some View {
        SettingsGroup(title: "API Keys", loading: settings == nil) {
            ForEach(CredentialKey.serviceKeys) { key in
                let isSet = Self.isSet(settings?.credentials, key)
                SettingsRow(label: key.title) {
                    HStack(spacing: 8) {
                        StatusText(text: isSet ? "Set" : "Not set", color: isSet ? Theme.moss : Theme.ash)
                        Button(isSet ? "Replace…" : "Set…") {
                            secret = SecretTarget(key: key, context: "Stored in credentials.toml, never shown again.")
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

    private func channelDetail(enabled: Bool, adapter: JSONValue?, missing: [CredentialKey]) -> String? {
        if !enabled { return "Off" }
        if !missing.isEmpty { return "Missing \(missing.map(\.title).joined(separator: ", ").lowercased())" }
        return adapter?["lastError"]?.stringValue
    }

    // MARK: Formatting

    private static let columnWidth: CGFloat = 880

    /// Masked credentials read `"***"` when set and null when not.
    private static func isSet(_ credentials: JSONValue?, _ key: CredentialKey) -> Bool {
        guard let value = credentials?[key.rawValue]?.stringValue else { return false }
        return !value.isEmpty
    }

    private static func statusColor(_ status: String) -> Color {
        switch status {
        case "connected": Theme.moss
        case "starting", "degraded": Theme.amber
        case "disconnected": Theme.brick
        default: Theme.ash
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
