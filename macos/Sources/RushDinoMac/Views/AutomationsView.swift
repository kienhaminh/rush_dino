import RushDinoCore
import SwiftUI

/// Schedules in a selectable list, with the selected job's current state at right.
struct AutomationsView: View {
    @Bindable var store: AppStore
    @State private var selectedID: String?
    @State private var filter: AutomationFilter = .all
    @State private var compactDetail = false
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var compact: Bool { contentWidth < 660 }

    private var jobs: [CronJob] {
        store.cronJobs.filter { filter.includes($0) }.sorted {
            sortRank($0) == sortRank($1)
                ? $0.name.localizedStandardCompare($1.name) == .orderedAscending
                : sortRank($0) < sortRank($1)
        }
    }

    private var selectedJob: CronJob? {
        jobs.first { $0.id == selectedID } ?? jobs.first
    }

    var body: some View {
        GeometryReader { geometry in
            if geometry.size.width < 660 {
                if compactDetail, let selectedJob {
                    PagePanel {
                        compactBackButton
                    } content: {
                        detail(selectedJob)
                    }
                } else {
                    list(compact: true)
                }
            } else {
                HStack(spacing: 0) {
                    list(compact: false)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    Rectangle().fill(Theme.border).frame(width: 1)
                    if let selectedJob {
                        detail(selectedJob)
                            .frame(width: min(360, max(320, geometry.size.width * 0.38)))
                    } else {
                        emptyDetail
                            .frame(width: min(360, max(320, geometry.size.width * 0.38)))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task { await store.refreshAutonomy() }
        .onChange(of: store.cronJobs.map(\.id)) { _, ids in
            if let selectedID, ids.contains(selectedID) { return }
            selectedID = store.cronJobs.first(where: \.health.autoPaused)?.id ?? store.cronJobs.first?.id
        }
    }

    private var compactBackButton: some View {
        HStack {
            Button("Back to Automations", icon: .chevL) {
                compactDetail = false
            }
            .buttonStyle(.ghost)
            Spacer()
        }
        .padding(.horizontal, 14)
        .frame(height: 42)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
    }

    private func list(compact: Bool) -> some View {
        PagePanel {
            if store.killSwitchEngaged {
                gateBanner(
                    "The master switch is off. Scheduled automations will not run.",
                    actionTitle: "Turn on",
                    action: { Task { await store.setKillSwitch(engaged: false) } }
                )
            } else if let cap = store.limitsToday?.global, cap.exceeded {
                gateBanner("The global daily cap has been reached. Scheduled automations are paused.")
            }

            HStack(spacing: 8) {
                if compact {
                    MenuPicker("Filter automations", selection: Binding(
                        get: { filter }, set: { filter = $0 }
                    ), options: AutomationFilter.allCases, title: \.label)
                    .controlSize(.small)
                } else {
                    SegmentedControl("Filter automations", selection: $filter, title: \.label)
                        .controlSize(.small)
                        .fixedSize()
                }
                Spacer(minLength: 6)
                Text("\(jobs.count) of \(store.cronJobs.count)")
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
            }
            .padding(.horizontal, compact ? 14 : 24)
            .padding(.vertical, 10)

        } content: {
            if jobs.isEmpty {
                AppUnavailableView("No automations", icon: .auto, description: Text("Schedules will appear here when an agent creates them."))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        group("Needs attention", jobs.filter(\.health.autoPaused), tone: Theme.danger)
                        group("Active", jobs.filter { $0.enabled && !$0.health.autoPaused }, tone: Theme.textMuted)
                        group("Paused", jobs.filter { !$0.enabled && !$0.health.autoPaused }, tone: Theme.textMuted)
                    }
                    .padding(.horizontal, compact ? 14 : 24)
                    .padding(.bottom, 84)
                }
            }
        }
    }

    @ViewBuilder
    private func group(_ title: String, _ values: [CronJob], tone: Color) -> some View {
        if !values.isEmpty {
            HStack(spacing: 8) {
                Text(title)
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(tone)
                Text("\(values.count)")
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textSubtle)
            }
            .padding(.top, 12)
            .padding(.bottom, 4)

            ForEach(values) { job in
                AutomationRow(job: job, selected: selectedJob?.id == job.id) {
                    selectedID = job.id
                    if compact { compactDetail = true }
                } resume: {
                    Task { await store.resumeCronJob(job.id) }
                } resuming: {
                    store.resumingItemID == job.id
                }
            }
        }
    }

    private func gateBanner(_ message: String, actionTitle: String? = nil, action: (() -> Void)? = nil) -> some View {
        HStack(spacing: 10) {
            Circle().fill(Theme.attentionFill).frame(width: 7, height: 7)
            Text(message)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .controlSize(.small)
                    .disabled(store.killSwitchPending)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .padding(.horizontal, 14)
        .padding(.top, 10)
    }

    private func detail(_ job: CronJob) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .top, spacing: 8) {
                    Text(job.name)
                        .font(.system(size: Theme.headline, weight: .semibold))
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    if job.health.autoPaused {
                        StatusBadge(text: "Auto-paused", tone: .danger)
                    } else if !job.enabled {
                        StatusBadge(text: PauseReason.label(job.health.pausedReason) ?? "Paused", tone: .neutral)
                    } else {
                        StatusBadge(text: "Active", tone: .success)
                    }
                }
                if !job.description.isEmpty {
                    Text(job.description)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 6)
                }
                if !job.enabled {
                    Button {
                        Task { await store.resumeCronJob(job.id) }
                    } label: {
                        if store.resumingItemID == job.id {
                            ProgressView().controlSize(.small)
                        } else {
                            Label("Resume", icon: .play)
                        }
                    }
                    .disabled(store.resumingItemID != nil)
                    .controlSize(.small)
                    .padding(.top, 12)
                }

                if job.health.autoPaused || job.health.consecutiveFailures > 0 || (job.lastError != nil && !job.enabled) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(job.health.autoPaused
                             ? "Paused after \(job.health.consecutiveFailures) consecutive failures"
                             : job.enabled
                                ? "\(job.health.consecutiveFailures) consecutive \(job.health.consecutiveFailures == 1 ? "failure" : "failures")"
                                : "This automation is paused")
                            .font(.system(size: Theme.secondary, weight: .semibold))
                            .foregroundStyle(job.health.autoPaused ? Theme.danger : Theme.attention)
                        if let lastError = job.lastError {
                            Text(lastError)
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                                .textSelection(.enabled)
                        }
                        if !job.health.failingRunIds.isEmpty {
                            Meta(text: "Failing runs: \(job.health.failingRunIds.suffix(3).joined(separator: ", "))")
                                .textSelection(.enabled)
                        }
                    }
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(job.health.autoPaused ? Theme.dangerSurface : Theme.attentionSurface,
                                in: RoundedRectangle(cornerRadius: Theme.Radius.md))
                    .padding(.top, 14)
                }

                VStack(alignment: .leading, spacing: 12) {
                    detailField("Schedule", value: job.scheduleLabel)
                    detailField("Next run", value: job.nextRunAt ?? "Not scheduled")
                    detailField("Last run", value: job.lastRunAt ?? "No recorded run")
                    detailField("State", value: job.state.replacingOccurrences(of: "_", with: " ").capitalized)
                }
                .padding(.top, 20)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, compact ? 16 : 22)
            .padding(.top, compact ? 16 : 12)
            .padding(.bottom, 84)
        }
    }

    private func detailField(_ title: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
            Text(value)
                .font(.system(size: Theme.secondary, design: title == "Schedule" ? .monospaced : .default))
                .foregroundStyle(Theme.text)
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var emptyDetail: some View {
        AppUnavailableView("Select an automation", icon: .auto, description: Text("Choose a schedule to inspect its state."))
    }

    private func sortRank(_ job: CronJob) -> Int {
        job.health.autoPaused ? 0 : job.enabled ? 1 : 2
    }
}

private enum AutomationFilter: String, CaseIterable, Identifiable {
    case all, active, paused

    var id: String { rawValue }
    var label: String { rawValue.capitalized }

    func includes(_ job: CronJob) -> Bool {
        switch self {
        case .all: true
        case .active: job.enabled && !job.health.autoPaused
        case .paused: !job.enabled
        }
    }
}

private struct AutomationRow: View {
    let job: CronJob
    let selected: Bool
    let select: () -> Void
    let resume: () -> Void
    let resuming: () -> Bool

    private var secondaryLine: String {
        var parts = [job.scheduleLabel]
        if let nextRun = job.nextRunAt { parts.append("Next \(nextRun)") }
        return parts.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: 8) {
            Button(action: select) {
                HStack(spacing: 10) {
                    Circle()
                        .fill(job.health.autoPaused ? Theme.danger : job.enabled ? Theme.success : Theme.textSubtle)
                        .frame(width: 7, height: 7)
                        .frame(width: 12)
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 7) {
                            Text(job.name)
                                .font(.system(size: Theme.secondary, weight: .medium))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                            if job.health.autoPaused {
                                StatusBadge(text: "Auto-paused", tone: .danger)
                            } else if !job.enabled {
                                StatusBadge(text: PauseReason.label(job.health.pausedReason) ?? "Paused", tone: .neutral)
                            }
                        }
                        Text(secondaryLine)
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 2)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Show \(job.name)")

            if !job.enabled {
                Button(action: resume) {
                    if resuming() { ProgressView().controlSize(.mini) }
                    else { Text("Resume") }
                }
                .controlSize(.small)
                .disabled(resuming())
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 8)
        .frame(minHeight: 56)
        .background(selected ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .overlay(alignment: .bottom) {
            if !selected { Rectangle().fill(Theme.border.opacity(0.7)).frame(height: 0.5) }
        }
    }
}
