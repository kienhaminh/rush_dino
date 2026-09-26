import RushDinoCore
import SwiftUI

/// Cron jobs with their pause state and a one-click resume.
struct AutomationsView: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            PageTitle(text: Destination.automations.title, count: store.cronJobs.count)
            if store.killSwitchEngaged {
                Meta(text: "The kill switch is engaged: no automation fires until it is released.")
            } else if store.limitsToday?.global?.exceeded == true {
                Meta(text: "The global daily cap is reached: scheduled runs are skipped until it resets or is raised.")
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    if store.cronJobs.isEmpty {
                        Meta(text: "Nothing here yet.")
                    }
                    ForEach(store.cronJobs) { job in
                        AutomationRow(
                            job: job,
                            resuming: store.resumingItemID == job.id,
                            resume: { Task { await store.resumeCronJob(job.id) } }
                        )
                    }
                }
                .padding(.vertical, 8)
            }
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await store.refreshAutonomy() }
    }
}

private struct AutomationRow: View {
    let job: CronJob
    let resuming: Bool
    let resume: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(job.name).font(.system(size: Theme.body))
                    if job.health.autoPaused {
                        PauseBadge(text: "Auto-paused: \(job.health.consecutiveFailures) failures", tint: Theme.brick)
                    } else if !job.enabled {
                        PauseBadge(text: "Paused", tint: Theme.ash)
                    }
                }
                Meta(text: [job.scheduleLabel, job.nextRunAt.map { "next \($0)" }].compactMap { $0 }.joined(separator: " · "))
                if job.health.autoPaused || job.health.consecutiveFailures > 0, let lastError = job.lastError {
                    Text(lastError)
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.brick)
                        .lineLimit(2)
                        .textSelection(.enabled)
                }
                if job.health.autoPaused, !job.health.failingRunIds.isEmpty {
                    Meta(text: "Failing runs: \(job.health.failingRunIds.suffix(3).joined(separator: ", "))")
                        .textSelection(.enabled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !job.enabled {
                Button("Resume", action: resume)
                    .controlSize(.small)
                    .disabled(resuming)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .card()
    }
}
