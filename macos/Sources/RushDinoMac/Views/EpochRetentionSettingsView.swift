import RushDinoCore
import SwiftUI

struct EpochRetentionSettingsView: View {
    @Bindable var store: AppStore
    @State private var choice: EpochRetentionChoice = .forever
    @State private var daysText = "0"
    @State private var hasUnsavedChanges = false

    private var serverDays: Int? {
        guard let settings = store.settings else { return nil }
        return settings.config?["prompt"]?["epoch_retention_days"]?.intValue ?? 0
    }

    private var validationMessage: String? {
        guard choice == .custom else { return nil }
        let value = daysText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return "Enter a whole number from 0 to 36,500." }
        guard let days = Int(value) else { return "Enter a whole number of days." }
        guard days >= 0 else { return "Days cannot be negative." }
        guard days <= 36_500 else { return "The maximum is 36,500 days." }
        return nil
    }

    private var draftDays: Int? {
        guard choice == .custom else { return choice.days }
        guard validationMessage == nil else { return nil }
        return Int(daysText.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var canCleanUp: Bool {
        guard !store.settingsBusy,
              !store.epochRetentionBusy,
              !retentionStatusStale,
              store.epochRetentionError == nil,
              !hasUnsavedChanges,
              let serverDays,
              serverDays > 0,
              let report = store.epochRetentionReport,
              report.retentionDays == serverDays
        else { return false }
        let status = report.status
        return status.eligibleEpochs > 0 || status.eligibleHistoryEntries > 0
    }

    private var retentionStatusStale: Bool {
        guard let serverDays, let report = store.epochRetentionReport else { return store.epochRetentionStale }
        return store.epochRetentionStale || report.retentionDays != serverDays
    }

    private var cleanupDetail: String {
        if hasUnsavedChanges { return "Save the retention changes before cleanup." }
        if store.epochRetentionBusy {
            return store.epochRetentionCleanupRunning ? "Removing eligible records…" : "Refreshing cleanup status…"
        }
        if let error = store.epochRetentionError { return error }
        if retentionStatusStale { return "Refresh cleanup status to use the saved retention period." }
        if serverDays == 0 { return "Choose a positive retention period to enable cleanup." }
        guard let status = store.epochRetentionReport?.status else { return "Current cleanup status is unavailable." }
        if status.eligibleEpochs == 0 && status.eligibleHistoryEntries == 0 {
            return "No eligible Epochs or history entries are available."
        }
        return "Removes records beyond the saved retention period; protected references stay in place."
    }

    private var statusDetail: String {
        if store.epochRetentionBusy {
            return store.epochRetentionCleanupRunning ? "Cleaning up eligible records…" : "Refreshing cleanup status…"
        }
        if let error = store.epochRetentionError { return error }
        if let message = store.epochRetentionMessage { return message }
        if retentionStatusStale { return "Counts are out of date for the saved retention period." }
        if let checkedAt = store.epochRetentionReport?.status.checkedAt {
            return "Checked \(formattedTime(checkedAt))."
        }
        return store.api == nil ? "Connect to load current cleanup counts." : "Loading current cleanup counts."
    }

    private var statusDetailColor: Color {
        if store.epochRetentionError != nil { return Theme.danger }
        if store.epochRetentionMessage != nil { return Theme.success }
        return Theme.textMuted
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            SettingsGroup(title: "Epoch retention", loading: store.settings == nil) {
                SettingsRow(label: "Retention period") {
                    SegmentedControl(
                        label: "Epoch retention",
                        selection: choiceBinding,
                        options: EpochRetentionChoice.allCases,
                        title: \.title
                    )
                    .fixedSize()
                    .disabled(store.settingsBusy || store.epochRetentionBusy)
                }

                SettingsRow(
                    label: "Custom days",
                    detail: validationMessage ?? "Enter any whole number from 0 to 36,500.",
                    detailColor: validationMessage == nil ? Theme.textMuted : Theme.danger
                ) {
                    HStack(spacing: 8) {
                        TextField("Days", text: daysBinding)
                            .textFieldStyle(.roundedBorder)
                            .multilineTextAlignment(.trailing)
                            .frame(width: 92)
                            .disabled(store.settingsBusy || store.epochRetentionBusy)
                        Text("days")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                    }
                }

                SettingsRow(label: "Configuration") {
                    Button(store.settingsBusy ? "Saving…" : "Save") {
                        save()
                    }
                    .buttonStyle(.primary)
                    .disabled(
                        !hasUnsavedChanges || draftDays == nil || store.settingsBusy
                            || store.epochRetentionBusy
                    )
                }

                if let report = store.epochRetentionReport {
                    statistics(report)
                } else {
                    SettingsRow(
                        label: "Current counts",
                        detail: store.api == nil ? "Connect to load current cleanup counts." : "Loading current cleanup counts."
                    ) {
                        Text("—")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                    }
                }

                SettingsRow(label: "Cleanup status", detail: statusDetail, detailColor: statusDetailColor) {
                    HStack(spacing: 10) {
                        if store.epochRetentionBusy {
                            ProgressView().controlSize(.small)
                        } else {
                            StatusText(
                                text: retentionStatusStale ? "Refresh needed" : "Current",
                                color: retentionStatusStale ? Theme.danger : Theme.success
                            )
                        }
                        Button("Refresh", systemImage: "arrow.clockwise") {
                            Task { await store.refreshEpochRetentionReport() }
                        }
                        .buttonStyle(.ghost)
                        .disabled(store.settingsBusy || store.epochRetentionBusy || store.api == nil)
                    }
                }

                SettingsRow(label: "Manual cleanup", detail: cleanupDetail) {
                    Button(store.epochRetentionCleanupRunning ? "Cleaning…" : "Clean up now") {
                        Task { await store.cleanUpEpochsNow() }
                    }
                    .buttonStyle(.primary)
                    .disabled(!canCleanUp)
                }
            }

            Text("Cleanup runs daily. The current conversation, Plans, tasks, and Experiments are protected. Traces and Learning entries that reference an Epoch protect it too, so linked Epochs can remain older than this limit. Saving changes future cleanup; it does not delete anything immediately.")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 2)
        }
        .onAppear { synchronizeFromServerIfClean() }
        .onChange(of: serverDays) { _, _ in synchronizeFromServerIfClean() }
        .task { await store.refreshEpochRetentionReport() }
    }

    private var choiceBinding: Binding<EpochRetentionChoice> {
        Binding(
            get: { choice },
            set: { newChoice in
                choice = newChoice
                hasUnsavedChanges = true
                if let days = newChoice.days { daysText = String(days) }
            }
        )
    }

    private var daysBinding: Binding<String> {
        Binding(
            get: { daysText },
            set: { value in
                daysText = value
                choice = .custom
                hasUnsavedChanges = true
            }
        )
    }

    @ViewBuilder private func statistics(_ report: EpochRetentionReport) -> some View {
        let status = report.status
        SettingsRow(
            label: "Epochs",
            detail: "\(status.protectedEpochs.formatted()) protected · \(status.eligibleEpochs.formatted()) eligible"
        ) {
            Text("\(status.totalEpochs.formatted()) total")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
        }

        let protectedHistory = max(status.totalHistoryEntries - status.eligibleHistoryEntries, 0)
        SettingsRow(
            label: "History entries",
            detail: "\(protectedHistory.formatted()) retained · \(status.eligibleHistoryEntries.formatted()) eligible"
        ) {
            Text("\(status.totalHistoryEntries.formatted()) total")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
        }

        SettingsRow(
            label: "Snapshot payload",
            detail: "\(formatBytes(status.eligibleSnapshotBytes)) eligible · logical payload size"
        ) {
            Text("\(formatBytes(status.snapshotBytes)) total")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
        }

        if let cleanup = report.lastCleanup {
            SettingsRow(
                label: "Last cleanup",
                detail: "\(cleanup.epochsDeleted.formatted()) Epochs, \(cleanup.historyEntriesDeleted.formatted()) history entries removed · \(formatBytes(cleanup.snapshotBytesDeleted)) · \(cleanup.retentionDays)d policy"
            ) {
                Text(formattedTime(cleanup.completedAt))
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                    .multilineTextAlignment(.trailing)
                    .frame(maxWidth: 150)
            }
        } else {
            SettingsRow(label: "Last cleanup", detail: "No cleanup has completed yet.") {
                Text("—")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
        }
    }

    private func synchronizeFromServerIfClean() {
        guard !hasUnsavedChanges, let serverDays else { return }
        daysText = String(serverDays)
        choice = EpochRetentionChoice(days: serverDays)
    }

    private func save() {
        guard let days = draftDays else { return }
        Task {
            if await store.setEpochRetentionDays(days) {
                hasUnsavedChanges = false
                synchronizeFromServerIfClean()
            }
        }
    }

    private func formatBytes(_ value: Int) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(value), countStyle: .file)
    }

    private func formattedTime(_ value: String) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let date = formatter.date(from: value) ?? ISO8601DateFormatter().date(from: value)
        return date?.formatted(date: .abbreviated, time: .shortened) ?? value
    }
}

private enum EpochRetentionChoice: String, CaseIterable, Identifiable {
    case forever
    case thirty
    case ninety
    case oneEighty
    case threeSixtyFive
    case custom

    var id: String { rawValue }

    var title: String {
        switch self {
        case .forever: "Forever"
        case .thirty: "30 days"
        case .ninety: "90 days"
        case .oneEighty: "180 days"
        case .threeSixtyFive: "365 days"
        case .custom: "Custom"
        }
    }

    var days: Int? {
        switch self {
        case .forever: 0
        case .thirty: 30
        case .ninety: 90
        case .oneEighty: 180
        case .threeSixtyFive: 365
        case .custom: nil
        }
    }

    init(days: Int) {
        switch days {
        case 0: self = .forever
        case 30: self = .thirty
        case 90: self = .ninety
        case 180: self = .oneEighty
        case 365: self = .threeSixtyFive
        default: self = .custom
        }
    }
}
