import Foundation
import RushDinoCore
import SwiftUI

struct TelegramSettingsSection: View {
    @Bindable var store: AppStore
    let settings: SettingsData?
    @State private var enabled = false
    @State private var allowedUserIDs = ""
    @State private var allowedGroupIDs = ""
    @State private var groupResponseMode = "selective"
    @State private var groupCooldownSecs = 60
    @State private var token = ""
    @State private var status: TelegramStatus?
    @State private var statusLoading = true
    @State private var statusError: String?
    @State private var inputError: String?
    @State private var confirmingTokenClear = false

    private var telegramConfig: JSONValue? { settings?.config?["telegram"] }
    private var tokenIsSet: Bool {
        guard let value = settings?.credentials?[CredentialKey.telegramBotToken.rawValue]?.stringValue else {
            return false
        }
        return !value.isEmpty
    }

    var body: some View {
        SettingsGroup(title: "Telegram", loading: settings == nil) {
            SettingsRow(label: "Connection", detail: "The bot runs only while the local RushDino server is running.") {
                HStack(spacing: 8) {
                    StatusText(text: statusText, color: statusColor)
                    Button {
                        Task { await refreshStatus() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.icon)
                    .help("Refresh Telegram status")
                    .disabled(statusLoading)
                }
            }

            if let statusError {
                SettingsRow(label: "Status error", value: statusError)
            }
            if let message = statusGuidance {
                SettingsRow(label: "Connection issue", value: message)
            }
            if let username = status?.botUsername, !username.isEmpty {
                SettingsRow(label: "Bot", value: "@\(username)")
            }

            SettingsRow(label: "Telegram bot", detail: "Enable or pause incoming Telegram messages.") {
                Toggle("Telegram bot enabled", isOn: $enabled)
                    .labelsHidden()
            }

            SettingsRow(label: "Allowed user IDs", detail: "Comma-separated numeric Telegram user IDs.") {
                TextField("123456789, 987654321", text: $allowedUserIDs)
                    .textFieldStyle(.well)
                    .font(.system(size: Theme.secondary, design: .monospaced))
                    .frame(width: 260)
                    .accessibilityLabel("Allowed Telegram user IDs")
            }

            SettingsRow(label: "Owner access", detail: "Allowed IDs are trusted operators with the same local memory and tools. This is not per-user isolation.") {
                Meta(text: "Local owner")
            }

            SettingsRow(label: "Allowed group IDs", detail: "Comma-separated negative group chat IDs. Everyone in an allowed group can message the bot, including in topics.") {
                TextField("-1001234567890, -1009876543210", text: $allowedGroupIDs)
                    .textFieldStyle(.well)
                    .font(.system(size: Theme.secondary, design: .monospaced))
                    .frame(width: 300)
                    .accessibilityLabel("Allowed Telegram group IDs")
            }

            SettingsRow(label: "Group response mode", detail: "Choose when the bot should respond in allowed groups.") {
                MenuPicker("Group response mode", selection: $groupResponseMode, options: ["selective", "mentions_only"]) {
                    $0 == "mentions_only" ? "Mentions only" : "Selective"
                }
                .fixedSize()
            }

            SettingsRow(label: "Group reply cooldown", detail: "Minimum time between unsolicited replies in a topic, from 10 to 3,600 seconds. Direct mentions and replies bypass it.") {
                Stepper("\(groupCooldownSecs) seconds", value: $groupCooldownSecs, in: 10...3_600, step: 10)
                    .fixedSize()
            }

            SettingsRow(label: "Group context", detail: "Each group and topic keeps its own transcript. Knowledge and memory are shared with the main assistant across channels; local action tools remain unavailable here.") {
                Meta(text: "Shared memory")
            }

            SettingsRow(label: "Group visibility", detail: "Disable Privacy Mode with /setprivacy in BotFather so the bot receives ordinary group messages from all members.") {
                Link("Open BotFather", destination: URL(string: "https://t.me/BotFather")!)
                    .font(.system(size: Theme.secondary, weight: .medium))
            }

            SettingsRow(label: "Bot token", detail: "Stored in credentials.toml. The saved value is never shown.") {
                HStack(spacing: 8) {
                    StatusText(
                        text: tokenIsSet ? "Saved" : "Not set",
                        color: tokenIsSet ? Theme.success : Theme.textMuted
                    )
                    SecureField(tokenIsSet ? "Paste replacement token" : "Paste bot token", text: $token)
                        .textFieldStyle(.well)
                        .frame(width: 220)
                        .accessibilityLabel(tokenIsSet ? "Replacement Telegram bot token" : "Telegram bot token")
                    Button(tokenIsSet ? "Replace" : "Save token") {
                        Task { await saveToken() }
                    }
                    .controlSize(.small)
                    .disabled(token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
                    if tokenIsSet {
                        Button("Clear") { confirmingTokenClear = true }
                            .controlSize(.small)
                            .disabled(store.settingsBusy)
                    }
                }
            }

            if let inputError {
                Text(inputError)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
            }

            SettingsRow(label: "Configuration") {
                Button("Save Telegram settings") {
                    Task { await saveConfiguration() }
                }
                .buttonStyle(.secondary)
                .disabled(store.settingsBusy)
            }
        }
        .onChange(of: telegramConfig) { _, value in seedConfiguration(value) }
        .onChange(of: allowedUserIDs) { _, _ in inputError = nil }
        .onChange(of: allowedGroupIDs) { _, _ in inputError = nil }
        .onChange(of: groupResponseMode) { _, _ in inputError = nil }
        .onChange(of: groupCooldownSecs) { _, _ in inputError = nil }
        .task {
            seedConfiguration(telegramConfig)
            await refreshStatus()
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
                await refreshStatus()
            }
        }
        .confirmationDialog("Clear Telegram bot token?", isPresented: $confirmingTokenClear) {
            Button("Clear token", role: .destructive) {
                Task {
                    if await store.setCredential(.telegramBotToken, value: nil) {
                        token = ""
                        await refreshStatus()
                    }
                }
            }
        }
    }

    private var statusText: String {
        guard let status else { return statusLoading ? "Checking…" : "Unavailable" }
        return switch status.state {
        case "disabled": "Disabled"
        case "connecting": "Connecting"
        case "connected": "Connected"
        case "error": "Error"
        default: status.state.capitalized
        }
    }

    private var statusColor: Color {
        switch status?.state {
        case "connected": Theme.success
        case "connecting": Theme.attentionFill
        case "error": Theme.danger
        default: Theme.textMuted
        }
    }

    private var statusGuidance: String? {
        guard let message = status?.lastError, !message.isEmpty else { return nil }
        return message
    }

    private func seedConfiguration(_ value: JSONValue?) {
        guard let value else { return }
        enabled = value["enabled"]?.boolValue ?? false
        let ids = value["allowed_user_ids"]?.arrayValue?.compactMap { value -> Int64? in
            guard let number = value.doubleValue else { return nil }
            return Int64(exactly: number)
        } ?? []
        allowedUserIDs = ids.map(String.init).joined(separator: ", ")
        let groupIDs = value["allowed_group_ids"]?.arrayValue?.compactMap { value -> Int64? in
            guard let number = value.doubleValue,
                  let id = Int64(exactly: number),
                  Self.isValidGroupID(id) else { return nil }
            return id
        } ?? []
        allowedGroupIDs = groupIDs.map(String.init).joined(separator: ", ")
        let mode = value["group_response_mode"]?.stringValue ?? "selective"
        groupResponseMode = Self.groupResponseModes.contains(mode) ? mode : "selective"
        if let cooldown = value["group_cooldown_secs"]?.doubleValue,
           let seconds = Int(exactly: cooldown),
           (10...3_600).contains(seconds) {
            groupCooldownSecs = seconds
        } else {
            groupCooldownSecs = 60
        }
    }

    private func parseIDs() -> [Int64]? {
        let trimmed = allowedUserIDs.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let fields = trimmed.split(separator: ",", omittingEmptySubsequences: false)
        var seen = Set<Int64>()
        var result: [Int64] = []
        for field in fields {
            let text = field.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let id = Int64(text), id > 0, id <= 4_503_599_627_370_495 else { return nil }
            if seen.insert(id).inserted { result.append(id) }
        }
        return result
    }

    private func parseGroupIDs() -> [Int64]? {
        let trimmed = allowedGroupIDs.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let fields = trimmed.split(separator: ",", omittingEmptySubsequences: false)
        var seen = Set<Int64>()
        var result: [Int64] = []
        for field in fields {
            let text = field.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let id = Int64(text), Self.isValidGroupID(id) else { return nil }
            if seen.insert(id).inserted { result.append(id) }
        }
        return result
    }

    private static let groupResponseModes: Set<String> = ["selective", "mentions_only"]

    private static func isValidGroupID(_ id: Int64) -> Bool {
        id < 0 && id >= -4_503_599_627_370_495
    }

    @MainActor
    private func saveConfiguration() async {
        guard let ids = parseIDs() else {
            inputError = "Enter positive Telegram user IDs separated by commas."
            return
        }
        guard let groupIDs = parseGroupIDs() else {
            inputError = "Enter negative Telegram group chat IDs between -4,503,599,627,370,495 and -1."
            return
        }
        guard (10...3_600).contains(groupCooldownSecs),
              Self.groupResponseModes.contains(groupResponseMode) else {
            inputError = "Check the group response mode and cooldown settings."
            return
        }
        inputError = nil
        if await store.updateTelegramConfiguration(
            enabled: enabled,
            allowedUserIDs: ids,
            allowedGroupIDs: groupIDs,
            groupResponseMode: groupResponseMode,
            groupCooldownSecs: groupCooldownSecs
        ) {
            await refreshStatus()
        }
    }

    @MainActor
    private func saveToken() async {
        let value = token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        if await store.setCredential(.telegramBotToken, value: value) {
            token = ""
            await refreshStatus()
        }
    }

    @MainActor
    private func refreshStatus() async {
        guard let api = store.api else {
            statusLoading = false
            statusError = "The local server is not connected."
            return
        }
        statusLoading = true
        defer { statusLoading = false }
        do {
            status = try await api.telegramStatus()
            statusError = nil
        } catch let error as APIError where error.statusCode == 404 {
            status = nil
            statusError = "Telegram status is unavailable on this server version."
        } catch {
            status = nil
            statusError = "Could not read Telegram status. Check the server connection and retry."
        }
    }
}
