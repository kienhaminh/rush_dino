import Foundation
import AppKit
import RushDinoCore
import SwiftUI

struct TelegramConnectionSection: View {
    @Bindable var store: AppStore
    let settings: SettingsData?
    @State private var enabled = false
    @State private var allowedUserIDs = ""
    @State private var allowedGroupIDs = ""
    @State private var groupResponseMode = "selective"
    @State private var groupCooldownSecs = 60
    @State private var token = ""
    @State private var editingToken = false
    @State private var status: TelegramStatus?
    @State private var statusLoading = true
    @State private var statusError: String?
    @State private var pairingStatus: TelegramPairingStatus?
    @State private var pairingLink: TelegramPairingLink?
    @State private var pairingStatusLoading = true
    @State private var pairingStatusError: String?
    @State private var pairingBusy = false
    @State private var pairingStatusRevision = 0
    @State private var pairingWasPending = false
    @State private var pairedUserIDsWhenLinkCreated: Set<Int64> = []
    @State private var copiedPairingCommand = false
    @State private var userToUnpair: TelegramPairedUser?
    @State private var confirmingUnpair = false
    @State private var didSeedConfiguration = false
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
        SettingsGroup(title: "Connection", loading: settings == nil) {
            SettingsRow(label: "Connection", detail: "The bot runs only while the local RushDino server is running.") {
                HStack(spacing: 8) {
                    StatusText(text: statusText, color: statusColor)
                    Button {
                        Task { await refreshTelegram() }
                    } label: {
                        AppIcon(.refresh)
                    }
                    .buttonStyle(.icon)
                    .help("Refresh Telegram status")
                    .accessibilityLabel("Refresh Telegram status")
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

            SettingsRow(label: "Bot token", detail: "Saved on this Mac. The saved value is never shown.") {
                if !tokenIsSet || editingToken {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) {
                            tokenField
                            tokenActions
                        }
                        .fixedSize()
                        VStack(alignment: .trailing, spacing: 8) {
                            tokenField
                            tokenActions
                        }
                    }
                } else {
                    tokenActions
                }
            }

            pairingControls

            SettingsRow(label: "Telegram bot", detail: "Enable or pause incoming Telegram messages.") {
                Toggle("Telegram bot enabled", isOn: $enabled)
                    .labelsHidden()
            }

            SettingsRow(label: "Allowed user IDs (optional)", detail: "Advanced: manually allow specific accounts without pairing.") {
                TextField("123456789, 987654321", text: $allowedUserIDs)
                    .textFieldStyle(.well)
                    .font(.system(size: Theme.secondary, design: .monospaced))
                    .frame(width: 260)
                    .accessibilityLabel("Allowed Telegram user IDs")
            }

            SettingsRow(label: "Owner access", detail: "Paired accounts and manual IDs share local memory and tools; access is not isolated.") {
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

            if let inputError {
                Text(inputError)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
            }

            SettingsRow(label: "Configuration") {
                Button("Save configuration") {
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
            await refreshTelegram()
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
                await refreshTelegram()
            }
        }
        .confirmationDialog("Clear Telegram bot token?", isPresented: $confirmingTokenClear) {
            Button("Clear token", role: .destructive) {
                Task {
                    if await store.setCredential(.telegramBotToken, value: nil) {
                        token = ""
                        editingToken = false
                        pairingLink = nil
                        pairedUserIDsWhenLinkCreated = []
                        await refreshStatus()
                        await refreshPairingStatus()
                    }
                }
            }
        }
        .confirmationDialog(
            "Unpair Telegram account?",
            isPresented: $confirmingUnpair,
            presenting: userToUnpair
        ) { user in
            Button("Unpair \(user.displayName)", role: .destructive) {
                Task { await unpair(user.userID) }
            }
        } message: { _ in
            Text("Remove this account's pairing. If its ID is manually allowed, remove that ID too to revoke access.")
        }
    }

    private var tokenField: some View {
        SecureField(tokenIsSet ? "Paste replacement token" : "Paste bot token", text: $token)
            .textFieldStyle(.well)
            .frame(width: 220)
            .accessibilityLabel(tokenIsSet ? "Replacement Telegram bot token" : "Telegram bot token")
    }

    private var tokenActions: some View {
        HStack(spacing: 8) {
            StatusText(
                text: tokenIsSet ? "Saved" : "Not set",
                color: tokenIsSet ? Theme.success : Theme.textMuted
            )
            if tokenIsSet && !editingToken {
                Button("Replace") { editingToken = true }
                    .controlSize(.small)
                    .disabled(store.settingsBusy)
            } else {
                Button("Save token") {
                    Task { await saveToken() }
                }
                .controlSize(.small)
                .disabled(token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
                if tokenIsSet {
                    Button("Cancel") {
                        token = ""
                        editingToken = false
                    }
                    .controlSize(.small)
                    .disabled(store.settingsBusy)
                }
            }
            if tokenIsSet {
                Button("Clear") { confirmingTokenClear = true }
                    .controlSize(.small)
                    .disabled(store.settingsBusy)
            }
        }
        .fixedSize()
    }

    @ViewBuilder
    private var pairingControls: some View {
        let pairedUsers = pairingStatus?.pairedUsers ?? []
        let hasSavedToken = tokenIsSet

        SettingsRow(
            label: "Account pairing",
            detail: hasSavedToken
                ? "Pair an account to let it message the bot."
                : "Save a bot token to pair a Telegram account."
        ) {
            HStack(spacing: 8) {
                StatusText(
                    text: pairingStateText,
                    color: pairingStateColor
                )
                if hasSavedToken, pairingLink == nil {
                    Button(pairingButtonTitle) {
                        Task { await startPairing() }
                    }
                    .buttonStyle(.secondary)
                    .controlSize(.small)
                    .disabled(store.settingsBusy || pairingBusy)
                }
            }
        }

        if let pairingStatusError {
            SettingsRow(label: "Pairing status", value: pairingStatusError)
        }

        if pairingLink != nil, hasSavedToken {
            if let url = pairingLinkURL {
                SettingsRow(
                    label: "Pairing link",
                    detail: "Open @\(pairingLink?.botUsername ?? "bot") in Telegram and tap Start within 10 minutes."
                ) {
                    Link("Open Telegram", destination: url)
                        .buttonStyle(.secondary)
                }
            } else {
                SettingsRow(label: "Pairing link", value: "The server returned an invalid Telegram link.")
            }

            SettingsRow(
                label: "Fallback command",
                detail: "Send this in the bot chat if the link does not start it."
            ) {
                HStack(spacing: 8) {
                    Text(pairingCommand)
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .textSelection(.enabled)
                    Button(copiedPairingCommand ? "Copied" : "Copy") {
                        copyPairingCommand()
                    }
                    .buttonStyle(.secondary)
                    .controlSize(.small)
                    .disabled(pairingBusy)
                }
            }

            SettingsRow(label: "Pairing request", detail: "Waiting for Telegram Start") {
                Button("Cancel") {
                    Task { await cancelPairing() }
                }
                .buttonStyle(.secondary)
                .controlSize(.small)
                .disabled(store.settingsBusy || pairingBusy)
            }
        } else if pairingStatus?.state == "pending" {
            SettingsRow(
                label: "Pairing request",
                detail: hasSavedToken
                    ? "The pending link is unavailable here. Create a new link or cancel."
                    : "Cancel this pending request or save a bot token to create a new link."
            ) {
                HStack(spacing: 8) {
                    if hasSavedToken {
                        Button("Create new link") {
                            Task { await startPairing() }
                        }
                        .buttonStyle(.secondary)
                        .controlSize(.small)
                        .disabled(store.settingsBusy || pairingBusy)
                    }
                    Button("Cancel") {
                        Task { await cancelPairing() }
                    }
                    .buttonStyle(.secondary)
                    .controlSize(.small)
                    .disabled(store.settingsBusy || pairingBusy)
                }
            }
        }

        ForEach(pairedUsers) { user in
            SettingsRow(
                label: user.displayName,
                detail: Self.pairedUserDetail(user)
            ) {
                Button("Unpair") {
                    userToUnpair = user
                    confirmingUnpair = true
                }
                .buttonStyle(.secondary)
                .controlSize(.small)
                .disabled(store.settingsBusy || pairingBusy)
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
        return "Telegram reported a connection issue. Check the bot token and refresh status."
    }

    private var pairingStateText: String {
        if pairingBusy, pairingLink == nil { return "Creating link…" }
        if pairingStatusLoading, pairingStatus == nil { return "Checking…" }
        if pairingStatusError != nil, pairingStatus == nil { return "Unavailable" }
        if pairingLink != nil { return "Waiting for Start" }
        return switch pairingStatus?.state {
        case "pending": "Pending"
        case "expired": "Expired"
        case "paired": "Paired"
        case "idle": pairingStatus?.pairedUsers.isEmpty == false ? "Paired" : "Not paired"
        default: "Unavailable"
        }
    }

    private var pairingStateColor: Color {
        if pairingBusy { return Theme.attentionFill }
        if pairingLink != nil || pairingStatus?.state == "pending" { return Theme.attentionFill }
        if pairingStatus?.state == "paired" || pairingStatus?.pairedUsers.isEmpty == false { return Theme.success }
        if pairingStatus?.state == "expired" { return Theme.danger }
        return Theme.textMuted
    }

    private var pairingButtonTitle: String {
        if pairingStatus?.state == "pending" { return "Create new link" }
        if pairingStatus?.state == "paired" || pairingStatus?.pairedUsers.isEmpty == false {
            return "Pair another account"
        }
        return "Pair Telegram account"
    }

    private var pairingLinkURL: URL? {
        guard let deepLink = pairingLink?.deepLink,
              let url = URL(string: deepLink),
              url.scheme == "https",
              url.host == "t.me" else { return nil }
        return url
    }

    private var pairingCommand: String {
        "/pair \(pairingLink?.code ?? "")"
    }

    private static func pairedUserDetail(_ user: TelegramPairedUser) -> String {
        var details = [String]()
        if let username = user.username, !username.isEmpty {
            details.append("@\(username)")
        }
        details.append("ID \(user.userID)")
        return details.joined(separator: " · ")
    }

    private func seedConfiguration(_ value: JSONValue?) {
        guard let value else { return }
        if didSeedConfiguration {
            enabled = value["enabled"]?.boolValue ?? false
            return
        }
        didSeedConfiguration = true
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
            editingToken = false
            await startPairing()
            await refreshStatus()
        }
    }

    @MainActor
    private func startPairing() async {
        guard tokenIsSet, !pairingBusy else { return }
        pairingBusy = true
        pairingStatusRevision += 1
        pairingLink = nil
        pairedUserIDsWhenLinkCreated = []
        pairingWasPending = false
        copiedPairingCommand = false
        defer { pairingBusy = false }
        guard let link = await store.createTelegramPairing() else { return }
        enabled = true
        pairingLink = link
        pairedUserIDsWhenLinkCreated = Set(pairingStatus?.pairedUsers.map(\.userID) ?? [])
        pairingWasPending = true
        pairingStatusError = nil
        pairingStatusRevision += 1
    }

    @MainActor
    private func cancelPairing() async {
        guard !pairingBusy else { return }
        pairingBusy = true
        pairingStatusRevision += 1
        let canceled = await store.cancelTelegramPairing()
        pairingBusy = false
        if canceled {
            pairingLink = nil
            pairedUserIDsWhenLinkCreated = []
            pairingWasPending = false
            copiedPairingCommand = false
            await refreshPairingStatus()
        }
    }

    @MainActor
    private func unpair(_ userID: Int64) async {
        guard !pairingBusy else { return }
        pairingBusy = true
        pairingStatusRevision += 1
        let removed = await store.unpairTelegramUser(userID)
        pairingBusy = false
        userToUnpair = nil
        if removed { await refreshPairingStatus() }
    }

    @MainActor
    private func copyPairingCommand() {
        guard pairingLink != nil else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(pairingCommand, forType: .string)
        copiedPairingCommand = true
    }

    @MainActor
    private func refreshTelegram() async {
        async let statusRefresh: Void = refreshStatus()
        async let pairingRefresh: Void = refreshPairingStatus()
        await statusRefresh
        await pairingRefresh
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

    @MainActor
    private func refreshPairingStatus() async {
        guard !pairingBusy else { return }
        guard let api = store.api else {
            pairingStatusLoading = false
            pairingStatusError = "The local server is not connected."
            return
        }
        pairingStatusRevision += 1
        let revision = pairingStatusRevision
        pairingStatusLoading = true
        defer {
            if revision == pairingStatusRevision { pairingStatusLoading = false }
        }
        do {
            let latest = try await api.telegramPairingStatus()
            guard revision == pairingStatusRevision else { return }
            pairingStatus = latest
            pairingStatusError = nil
            let pairedIDs = Set(latest.pairedUsers.map(\.userID))
            let newlyPaired = !pairedIDs.subtracting(pairedUserIDsWhenLinkCreated).isEmpty
            if latest.state == "pending" {
                pairingWasPending = true
            } else if latest.state == "expired" || latest.state == "idle"
                        || (latest.state == "paired" && (newlyPaired || pairingWasPending)) {
                pairingLink = nil
                pairedUserIDsWhenLinkCreated = []
                pairingWasPending = false
                copiedPairingCommand = false
            }
        } catch let error as APIError where error.statusCode == 404 {
            guard revision == pairingStatusRevision else { return }
            pairingStatusError = "Account pairing is unavailable on this server version."
        } catch {
            guard revision == pairingStatusRevision else { return }
            pairingStatusError = "Could not read account pairing status. Check the server connection and retry."
        }
    }
}
