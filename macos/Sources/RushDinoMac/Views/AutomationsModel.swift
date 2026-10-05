import RushDinoCore
import SwiftUI

/// Why scheduled runs would not fire right now.
enum AutomationGate {
    case open, masterSwitchOff, capReached
}

enum AutomationFilter: String, CaseIterable, Identifiable {
    case all, active, paused

    var id: String { rawValue }
    var title: String { rawValue.capitalized }

    func includes(_ job: CronJob) -> Bool {
        switch self {
        case .all: true
        case .active: job.enabled
        case .paused: !job.enabled
        }
    }
}

/// Selection, filter and run history of the Automations page.
@MainActor @Observable
final class AutomationsModel {
    var selectedID: String?
    var filter: AutomationFilter = .all
    var runs: [String: [CronRun]] = [:]
    var busy: Set<String> = []
    var error: String?
    var confirmingDelete: CronJob?

    func loadRuns(for jobs: [CronJob], api: APIClient) async {
        await withTaskGroup(of: (String, [CronRun]?).self) { group in
            for job in jobs {
                group.addTask { (job.id, try? await api.getCronRuns(job.id, limit: 20)) }
            }
            for await (id, loaded) in group {
                if let loaded { runs[id] = loaded }
            }
        }
    }

    func pause(_ job: CronJob, api: APIClient) async {
        await perform(job, "paused") { _ = try await api.pauseCronJob(job.id) }
    }

    func run(_ job: CronJob, api: APIClient) async {
        await perform(job, "run") { _ = try await api.runCronJob(job.id) }
        runs[job.id] = (try? await api.getCronRuns(job.id, limit: 20)) ?? runs[job.id]
    }

    /// Returns true once the job is gone.
    func delete(_ job: CronJob, api: APIClient) async -> Bool {
        var deleted = false
        await perform(job, "deleted") {
            try await api.deleteCronJob(job.id)
            deleted = true
        }
        if deleted { runs[job.id] = nil }
        return deleted
    }

    private func perform(_ job: CronJob, _ verb: String, _ work: () async throws -> Void) async {
        busy.insert(job.id)
        defer { busy.remove(job.id) }
        do {
            try await work()
        } catch {
            self.error = "“\(job.name)” could not be \(verb == "run" ? "run" : verb): \(error.localizedDescription)"
        }
    }
}

/// Why an automation is not scheduled, in the app's own words.
struct AutomationPause {
    let label: String
    let tone: Tone

    init?(_ job: CronJob) {
        guard !job.enabled else { return nil }
        switch job.health.pausedReason {
        case PauseReason.autoPausedFailures:
            label = "Auto-paused: \(job.health.consecutiveFailures) failures"
            tone = .danger
        case PauseReason.agentPaused, PauseReason.budgetExhausted, PauseReason.killSwitch:
            label = PauseReason.label(job.health.pausedReason) ?? "Paused"
            tone = .attention
        default:
            label = "Paused"
            tone = .neutral
        }
    }
}

enum AutomationDates {
    static func date(_ raw: String?) -> Date? {
        ServerDate.parse(raw, fraction: .dropped)
    }

    private static let stampFormat: DateFormatter = {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US")
        format.dateFormat = "EEE d MMM, HH:mm"
        return format
    }()

    /// "Mon 28 Sep, 10:00".
    static func stamp(_ raw: String?) -> String? {
        date(raw).map(stampFormat.string(from:))
    }

    /// "in 2 days".
    static func relative(_ raw: String?) -> String? {
        date(raw).map { $0.formatted(.relative(presentation: .numeric, unitsStyle: .wide)) }
    }

    /// "1m 04s" or "30 s"; nil while the run has not finished.
    static func duration(_ run: CronRun) -> String? {
        guard let start = date(run.startedAt), let end = date(run.completedAt) else { return nil }
        let seconds = max(Int(end.timeIntervalSince(start)), 0)
        return seconds < 60 ? "\(seconds) s" : String(format: "%dm %02ds", seconds / 60, seconds % 60)
    }

    static func outcomeWord(_ outcome: CronRun.Outcome) -> String {
        switch outcome {
        case .ok: "Completed"
        case .failed: "Failed"
        case .blocked: "Blocked"
        case .running: "Running"
        }
    }
}
