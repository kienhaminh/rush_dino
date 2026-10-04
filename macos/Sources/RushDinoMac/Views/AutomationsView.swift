import RushDinoCore
import SwiftUI

/// Cron jobs: the list on the left, the selected automation on the right.
struct AutomationsView: View {
    @Bindable var store: AppStore
    @State private var model = AutomationsModel()
    @Environment(\.automationsPreview) private var preview

    private var jobs: [CronJob] { store.cronJobs.filter { model.filter.includes($0) } }

    private var selected: CronJob? {
        store.cronJobs.first { $0.id == model.selectedID } ?? jobs.first
    }

    private var gate: AutomationGate {
        if store.killSwitchEngaged { return .masterSwitchOff }
        return store.limitsToday?.global?.exceeded == true ? .capReached : .open
    }

    var body: some View {
        PageScaffold(store: store, symbol: Destination.automations.symbol, title: Destination.automations.title) {
            HStack(spacing: 0) {
                list
                    .frame(maxWidth: .infinity)
                if selected != nil {
                    Rectangle().fill(Theme.border).frame(width: 1)
                    detail
                        .frame(width: 340)
                }
            }
        }
        .onAppear {
            guard let preview else { return }
            model.runs = preview.runs
            model.selectedID = preview.selectedID
        }
        .task { await store.refreshAutonomy() }
        .task(id: store.cronJobs.map { "\($0.id)\($0.lastRunAt ?? "")\($0.state)\($0.enabled)" }) {
            if model.selectedID == nil { model.selectedID = defaultSelection }
            guard let api = store.api else { return }
            await model.loadRuns(for: store.cronJobs, api: api)
        }
        .alert("Automation", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: {
            Text(model.error ?? "")
        }
        .confirmationDialog(
            "Delete \(model.confirmingDelete?.name ?? "this automation")?",
            isPresented: Binding(
                get: { model.confirmingDelete != nil },
                set: { if !$0 { model.confirmingDelete = nil } }
            ),
            titleVisibility: .visible,
            presenting: model.confirmingDelete
        ) { job in
            Button("Delete Automation", role: .destructive) {
                guard let api = store.api else { return }
                Task {
                    if await model.delete(job, api: api) {
                        await store.refreshAutonomy()
                        model.selectedID = defaultSelection
                    }
                }
            }
        } message: { _ in
            Text("Its schedule and run history are removed. This can't be undone.")
        }
    }

    /// The automation that needs attention, so the reason is visible at once.
    private var defaultSelection: String? {
        store.cronJobs.first { $0.health.autoPaused }?.id ?? store.cronJobs.first?.id
    }

    // MARK: List

    private var list: some View {
        VStack(alignment: .leading, spacing: 0) {
            if gate == .capReached { banner }
            HStack(spacing: 10) {
                filterSwitch
                Spacer(minLength: 8)
                Button { draftAutomationRequest("Create an automation: ") } label: {
                    Label("New automation", systemImage: "plus")
                }
                .buttonStyle(.primary)
            }
            .frame(minHeight: 28)
            .padding(.bottom, 2)
            if store.cronJobs.isEmpty {
                empty
            } else if jobs.isEmpty {
                Text("No automations match")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        group("Needs attention", jobs.filter { $0.health.autoPaused }, tone: .danger)
                        group("Active", jobs.filter(\.enabled))
                        group("Paused", jobs.filter { !$0.enabled && !$0.health.autoPaused })
                    }
                    .padding(.bottom, 90)
                }
                .scrollIndicators(.never)
            }
        }
        .padding(.leading, 28)
        .padding(.trailing, 20)
        .padding(.top, 4)
    }

    private var filterSwitch: some View {
        HStack(spacing: 1) {
            ForEach(AutomationFilter.allCases) { item in
                Button { model.filter = item } label: {
                    HStack(spacing: 6) {
                        Text(item.title)
                        Text("\(store.cronJobs.filter(item.includes).count)").fontWeight(.regular).opacity(0.65)
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(model.filter == item ? Theme.text : Theme.textSubtle)
                    .padding(.horizontal, 9)
                    .frame(height: 24)
                    .background {
                        if model.filter == item {
                            RoundedRectangle(cornerRadius: Theme.Radius.sm)
                                .fill(Theme.surface)
                                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).strokeBorder(Theme.border))
                                .shadow(color: .black.opacity(0.06), radius: 1, y: 1)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(model.filter == item ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
    }

    private var banner: some View {
        HStack(spacing: 10) {
            Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
            Text("The global daily cap is reached: scheduled runs are skipped until it resets or is raised.")
                .font(.system(size: 12.5))
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
        }
        .padding(.vertical, 9)
        .padding(.leading, 14)
        .padding(.trailing, 10)
        .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
        .padding(.bottom, 12)
    }

    @ViewBuilder private func group(_ title: String, _ items: [CronJob], tone: Tone = .neutral) -> some View {
        if !items.isEmpty {
            HStack(spacing: 8) {
                Text(title).fontWeight(.medium)
                Text("\(items.count)")
            }
            .font(.system(size: 11.5))
            .foregroundStyle(tone == .danger ? Theme.danger : Theme.textSubtle)
            .padding(.top, 16)
            .padding(.bottom, 4)
            .accessibilityAddTraits(.isHeader)
            ForEach(items) { job in
                AutomationRow(
                    job: job,
                    runs: model.runs[job.id] ?? [],
                    selected: selected?.id == job.id,
                    gate: gate,
                    resuming: store.resumingItemID == job.id
                ) {
                    model.selectedID = job.id
                } resume: {
                    Task { await store.resumeCronJob(job.id) }
                }
                if job.id != items.last?.id { Rectangle().fill(Theme.border).frame(height: 1) }
            }
        }
    }

    private var empty: some View {
        VStack(spacing: 8) {
            Image(systemName: Destination.automations.symbol)
                .font(.system(size: 24))
                .foregroundStyle(Theme.icon)
            Text("No automations yet").font(.system(size: 14, weight: .semibold))
            Text("Ask the agent to run something on a schedule, such as a morning digest of open decisions.")
                .font(.system(size: 13))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 380)
            Button { draftAutomationRequest("Create an automation: ") } label: {
                Label("New automation", systemImage: "plus")
            }
            .buttonStyle(.primary)
            .padding(.top, 6)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: Detail

    @ViewBuilder private var detail: some View {
        if let job = selected {
            AutomationDetail(
                job: job,
                runs: model.runs[job.id] ?? [],
                gate: gate,
                agentName: agentName,
                planTitle: { id in store.plans.first { $0.planId == id }?.objective ?? "Plan \(id.prefix(8))" },
                agentPaused: agentIsPaused(job),
                busy: model.busy.contains(job.id) || store.resumingItemID == job.id,
                running: job.state == "running" || model.runs[job.id]?.first?.outcome == .running,
                pause: { pause(job) },
                resume: { Task { await store.resumeCronJob(job.id) } },
                runNow: { run(job) },
                investigate: {
                    Task {
                        await store.startBackgroundAction(
                            prompt: "Why was the automation “\(job.name)” auto-paused? Look at its failing runs (\(job.health.failingRunIds.suffix(3).joined(separator: ", "))) and tell me what to fix.",
                            title: "Investigate automation · \(job.name)",
                            kind: .automationInvestigation
                        )
                    }
                },
                change: { draftAutomationRequest("Change the automation “\(job.name)”: ") },
                delete: { model.confirmingDelete = job },
                openAgents: { store.loadDestination(.agents) },
                openPlan: { store.openPlan($0) },
                openConversation: { store.openSourceConversation($0) }
            )
            .id(job.id)
        } else {
            Color.clear
        }
    }

    private func agentName(_ job: CronJob) -> String {
        guard case .agentTurn(_, let id) = job.action, let id, !id.isEmpty else { return "RushDino" }
        return store.agents.first { $0.id == id }?.name ?? id
    }

    private func agentIsPaused(_ job: CronJob) -> Bool {
        job.health.pausedReason == PauseReason.agentPaused
    }

    private func pause(_ job: CronJob) {
        guard let api = store.api else { return }
        Task {
            await model.pause(job, api: api)
            await store.refreshAutonomy()
        }
    }

    private func run(_ job: CronJob) {
        guard let api = store.api else { return }
        Task {
            await model.run(job, api: api)
            await store.refreshAutonomy()
        }
    }

    private func draftAutomationRequest(_ text: String) {
        store.revealMainChat()
        store.editInComposer(text)
    }
}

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

/// Fills the page with pinned runs and a selection; used by the pages smoke.
struct AutomationsPreview {
    let runs: [String: [CronRun]]
    let selectedID: String?
}

extension EnvironmentValues {
    @Entry var automationsPreview: AutomationsPreview?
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

// MARK: Row

private struct AutomationRow: View {
    let job: CronJob
    let runs: [CronRun]
    let selected: Bool
    let gate: AutomationGate
    let resuming: Bool
    let select: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var running: Bool { job.enabled && runs.first?.outcome == .running }

    var body: some View {
        HStack(spacing: 12) {
            Button(action: select) {
                HStack(spacing: 12) {
                    statusMark.frame(width: 12)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 8) {
                            Text(job.name)
                                .font(.system(size: 13.5, weight: .medium))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                            if let pause = AutomationPause(job) { PausePill(pause: pause) }
                        }
                        Text([job.scheduleSentence, job.timezone].compactMap { $0 }.joined(separator: " · "))
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textSubtle)
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .trailing, spacing: 7) {
                        nextRun
                        RunDots(runs: runs)
                    }
                    .frame(width: 88, alignment: .trailing)
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(selected ? .isSelected : [])
            Group {
                if !job.enabled {
                    Button("Resume", action: resume)
                        .buttonStyle(AutomationButtonStyle(kind: job.health.autoPaused ? .tint : .soft))
                        .fixedSize()
                        .disabled(resuming)
                }
            }
            .frame(width: 76, alignment: .trailing)
        }
        .padding(10)
        .frame(minHeight: 60)
        .background(selected ? Theme.selection : hovering ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: 10))
        .padding(.horizontal, -10)
        .onHover { hovering = $0 }
    }

    @ViewBuilder private var statusMark: some View {
        if running {
            Circle().fill(Theme.accent).frame(width: 7, height: 7)
        } else if let pause = AutomationPause(job) {
            switch pause.tone {
            case .danger: Circle().fill(Theme.danger).frame(width: 7, height: 7)
            case .attention: Circle().fill(Theme.attentionFill).frame(width: 7, height: 7)
            default: Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 7, height: 7)
            }
        } else {
            Circle().fill(Tone.success.mark).frame(width: 7, height: 7)
        }
    }

    @ViewBuilder private var nextRun: some View {
        if running {
            Text("Running").font(.system(size: 12.5)).foregroundStyle(Theme.accentText)
        } else if !job.enabled {
            Text("Not scheduled").font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
        } else if gate != .open {
            Text("Won’t fire").font(.system(size: 12.5)).foregroundStyle(Theme.attention)
        } else {
            Text(AutomationDates.relative(job.nextRunAt) ?? "—").font(.system(size: 12.5)).foregroundStyle(Theme.textMuted)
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

private struct PausePill: View {
    let pause: AutomationPause

    var body: some View {
        Text(pause.label)
            .font(.system(size: 11, weight: .medium))
            .foregroundStyle(pause.tone == .neutral ? Theme.textMuted : pause.tone.text)
            .padding(.horizontal, 7)
            .frame(height: 19)
            .background(
                pause.tone == .danger ? Theme.danger.opacity(0.12) : pause.tone == .attention ? Theme.attentionSurface : Theme.fill,
                in: Capsule()
            )
            .fixedSize()
    }
}

/// The outcome of the last seven runs, oldest first.
private struct RunDots: View {
    let runs: [CronRun]

    var body: some View {
        HStack(spacing: 4) {
            ForEach(Array(runs.prefix(7).reversed())) { run in
                Circle().fill(color(run.outcome)).frame(width: 6, height: 6)
            }
        }
        .accessibilityLabel("Outcome of the last \(min(runs.count, 7)) runs")
    }

    private func color(_ outcome: CronRun.Outcome) -> Color {
        switch outcome {
        case .ok: Tone.success.mark
        case .failed: Theme.danger
        case .blocked: Theme.attentionFill
        case .running: Theme.accent
        }
    }
}

// MARK: Detail

private struct AutomationDetail: View {
    let job: CronJob
    let runs: [CronRun]
    let gate: AutomationGate
    let agentName: (CronJob) -> String
    let planTitle: (String) -> String
    let agentPaused: Bool
    let busy: Bool
    let running: Bool
    let pause: () -> Void
    let resume: () -> Void
    let runNow: () -> Void
    let investigate: () -> Void
    let change: () -> Void
    let delete: () -> Void
    let openAgents: () -> Void
    let openPlan: (String) -> Void
    let openConversation: (String) -> Void

    private var agentID: String {
        guard case .agentTurn(_, let id) = job.action else { return "" }
        return id ?? ""
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                heading
                if !job.description.isEmpty {
                    Text(job.description)
                        .font(.system(size: 12.5))
                        .lineSpacing(3)
                        .foregroundStyle(Theme.textMuted)
                        .padding(.top, 6)
                }
                actions
                alert
                facts
                recentRuns
                HStack(spacing: 2) {
                    Button("Ask agent to change…", action: change).buttonStyle(.textLink)
                        .padding(.horizontal, 8).frame(height: 28)
                    Button("Delete", action: delete)
                        .buttonStyle(.ghost)
                        .foregroundStyle(Theme.danger)
                        .controlSize(.small)
                }
                .font(.system(size: 12.5, weight: .medium))
                .padding(.top, 14)
                .padding(.leading, -8)
            }
            .padding(.leading, 24)
            .padding(.trailing, 22)
            .padding(.top, 8)
            .padding(.bottom, 90)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollIndicators(.never)
    }

    private var heading: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) { title; badge }
            VStack(alignment: .leading, spacing: 6) { title; badge }
        }
    }

    private var title: some View {
        Text(job.name).font(.system(size: 17, weight: .bold)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private var badge: some View {
        if let pause = AutomationPause(job) {
            PausePill(pause: pause)
        } else if running {
            Text("Running")
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(Theme.accentText)
                .padding(.horizontal, 7)
                .frame(height: 19)
                .background(Theme.accentSurface, in: Capsule())
        }
    }

    private var actions: some View {
        HStack(spacing: 6) {
            if job.enabled {
                Button(action: pause) { Label("Pause", systemImage: "pause") }
                    .buttonStyle(AutomationButtonStyle(kind: .soft))
            } else {
                Button("Resume", action: resume).buttonStyle(AutomationButtonStyle(kind: .tint))
            }
            Button(action: runNow) { Label("Run now", systemImage: "play") }
                .buttonStyle(AutomationButtonStyle(kind: .soft))
                .disabled(running)
                .help(running ? "A run is already in progress" : "Run it once now")
        }
        .disabled(busy)
        .padding(.top, 14)
    }

    @ViewBuilder private var alert: some View {
        if job.health.autoPaused {
            AlertBox(title: "Auto-paused after \(job.health.consecutiveFailures) failures", tone: .danger) {
                if let error = job.lastError { Text(error) }
                if !job.health.failingRunIds.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Failing runs:")
                        Text(job.health.failingRunIds.suffix(3).joined(separator: ", "))
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(Theme.textMuted)
                            .textSelection(.enabled)
                    }
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.top, 6)
                }
                Button(action: investigate) { Label("Ask agent to investigate", systemImage: "sparkles") }
                    .buttonStyle(AutomationButtonStyle(kind: .soft))
                    .padding(.top, 10)
            }
        } else if agentPaused {
            AlertBox(title: "Its agent is paused", tone: .attention) {
                Text("\(agentName(job)) is paused, so this automation is blocked. Resume the agent first, then resume this automation.")
                Button(action: openAgents) { Label("Open Agents", systemImage: "chevron.right") }
                    .buttonStyle(AutomationButtonStyle(kind: .soft))
                    .padding(.top, 10)
            }
        }
    }

    private var facts: some View {
        Grid(alignment: .topLeading, horizontalSpacing: 12, verticalSpacing: 12) {
            GridRow {
                FactLabel("Schedule")
                VStack(alignment: .leading, spacing: 0) {
                    Text(job.scheduleSentence)
                    Fact(secondary: [job.timezone, job.cronExpression].compactMap { $0 }.joined(separator: " · "), mono: job.cronExpression != nil)
                }
            }
            GridRow {
                FactLabel("Next run")
                nextRun
            }
            GridRow {
                FactLabel("Last run")
                lastRun
            }
            GridRow {
                FactLabel("Does")
                action
            }
            GridRow {
                FactLabel("Overlap")
                Text(job.reentrant ? "Allowed" : "Skipped while the previous run is still going")
            }
        }
        .font(.system(size: 12.5))
        .padding(.top, 18)
    }

    @ViewBuilder private var nextRun: some View {
        if job.enabled, let next = job.nextRunAt {
            VStack(alignment: .leading, spacing: 0) {
                Text(AutomationDates.stamp(next) ?? next)
                Fact(secondary: [AutomationDates.relative(next), gateNote].compactMap { $0 }.joined(separator: " · "))
            }
        } else {
            VStack(alignment: .leading, spacing: 0) {
                Text("Not scheduled").foregroundStyle(Theme.textMuted)
                if let next = job.nextRunAt {
                    Fact(secondary: "Would run \(AutomationDates.stamp(next) ?? next) once resumed")
                }
            }
        }
    }

    private var gateNote: String? {
        switch gate {
        case .open: nil
        case .masterSwitchOff: "won’t fire while the master switch is off"
        case .capReached: "skipped until the daily cap resets"
        }
    }

    @ViewBuilder private var lastRun: some View {
        if let last = job.lastRunAt ?? runs.first?.startedAt {
            VStack(alignment: .leading, spacing: 0) {
                Text(AutomationDates.stamp(last) ?? last)
                if let run = runs.first {
                    Fact(secondary: [AutomationDates.outcomeWord(run.outcome), AutomationDates.duration(run)].compactMap { $0 }.joined(separator: " · "))
                }
            }
        } else {
            Text("Never ran").foregroundStyle(Theme.textMuted)
        }
    }

    @ViewBuilder private var action: some View {
        switch job.action {
        case .agentTurn(let message, _):
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Text("Asks")
                    AgentAvatar(id: agentID, size: 18)
                    Text(agentName(job)).fontWeight(.medium)
                }
                Quote(text: message)
            }
        case .planRun(let planID, let input):
            VStack(alignment: .leading, spacing: 6) {
                Text("Runs the plan")
                Button { openPlan(planID) } label: {
                    HStack(spacing: 6) {
                        Image(systemName: Destination.plans.symbol).font(.system(size: 11)).foregroundStyle(Theme.icon)
                        Text(planTitle(planID)).font(.system(size: 12.5, weight: .medium)).lineLimit(2)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").font(.system(size: 9)).foregroundStyle(Theme.icon)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                if let input, !input.isEmpty { Quote(text: "Input: \(input)") }
            }
        case .unknown:
            Text("Unknown").foregroundStyle(Theme.textMuted)
        }
    }

    @ViewBuilder private var recentRuns: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text("Recent runs").font(.system(size: 12.5, weight: .semibold))
            Text("\(runs.count) shown").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
        }
        .padding(.top, 24)
        .padding(.bottom, 4)
        ForEach(runs) { run in
            RunRow(run: run, openConversation: openConversation, openPlan: openPlan)
            if run.id != runs.last?.id { Rectangle().fill(Theme.border).frame(height: 1) }
        }
    }
}

private struct FactLabel: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .foregroundStyle(Theme.textSubtle)
            .frame(width: 70, alignment: .leading)
            .gridColumnAlignment(.leading)
    }
}

private struct Fact: View {
    let secondary: String
    var mono = false

    var body: some View {
        if !secondary.isEmpty {
            Text(secondary)
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .textSelection(.enabled)
        }
    }
}

private struct Quote: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 12))
            .lineSpacing(3)
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
            .textSelection(.enabled)
    }
}

private struct AlertBox<Content: View>: View {
    let title: String
    let tone: Tone
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(tone == .danger ? Theme.danger : Theme.attention)
            content
                .font(.system(size: 12.5))
                .lineSpacing(2)
                .foregroundStyle(Theme.textMuted)
        }
        .padding(.top, 11)
        .padding(.horizontal, 12)
        .padding(.bottom, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tone == .danger ? Theme.danger.opacity(0.08) : Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
        .padding(.top, 14)
    }
}

private struct RunRow: View {
    let run: CronRun
    let openConversation: (String) -> Void
    let openPlan: (String) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            glyph.padding(.top, 2)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 7) {
                    Text(AutomationDates.stamp(run.startedAt) ?? run.startedAt).font(.system(size: 12.5, weight: .medium))
                    Text(subtitle).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
                }
                if let detail = run.detail {
                    Text(detail)
                        .font(.system(size: 12))
                        .lineSpacing(2)
                        .foregroundStyle(detailColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 0) {
                if let session = run.sessionId {
                    link("bubble.left", "Open conversation") { openConversation(session) }
                }
                if let plan = run.planId {
                    link(Destination.plans.symbol, "Open plan") { openPlan(plan) }
                }
            }
            .opacity(0.5)
            .padding(.trailing, -6)
        }
        .padding(.vertical, 10)
        .accessibilityElement(children: .contain)
    }

    private var subtitle: String {
        let trigger = run.triggerKind == "manual" ? "Manual" : "Scheduled"
        guard let duration = AutomationDates.duration(run) else { return trigger }
        return "\(trigger) · \(duration)"
    }

    private var detailColor: Color {
        switch run.outcome {
        case .failed: Theme.danger
        case .blocked: Theme.attention
        default: Theme.textSubtle
        }
    }

    @ViewBuilder private var glyph: some View {
        switch run.outcome {
        case .ok: PlanStateIcon(state: .done)
        case .running: PlanStateIcon(state: .running)
        case .failed: PlanStateIcon(state: .failed)
        case .blocked:
            Image(systemName: "nosign").font(.system(size: 13)).foregroundStyle(Theme.attentionFill).frame(width: 15, height: 15)
        }
    }

    private func link(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 11.5)).frame(width: 24, height: 24)
        }
        .buttonStyle(.icon)
        .help(label)
        .accessibilityLabel(label)
    }
}

/// Soft (`fill`) or tint (`selection`, bolder) button used on automations.
private struct AutomationButtonStyle: ButtonStyle {
    enum Kind { case soft, tint }

    let kind: Kind

    func makeBody(configuration: Configuration) -> some View {
        AutomationButton(configuration: configuration, kind: kind)
    }
}

private struct AutomationButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: AutomationButtonStyle.Kind
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    var body: some View {
        configuration.label
            .labelStyle(CompactLabelStyle())
            .font(.system(size: 12.5, weight: kind == .tint ? .semibold : .medium))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 11)
            .frame(height: 28)
            .background(
                (kind == .tint ? Theme.selection : Theme.fill).opacity(configuration.isPressed ? 0.7 : hovering ? 0.85 : 1),
                in: RoundedRectangle(cornerRadius: 7)
            )
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(RoundedRectangle(cornerRadius: 7))
            .onHover { hovering = $0 }
    }
}

private struct CompactLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 6) {
            configuration.icon.font(.system(size: 11)).foregroundStyle(Theme.icon)
            configuration.title
        }
    }
}

enum AutomationDates {
    private static let iso = ISO8601DateFormatter()

    static func date(_ raw: String?) -> Date? {
        guard let raw else { return nil }
        let whole = raw.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression)
        return iso.date(from: whole)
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
