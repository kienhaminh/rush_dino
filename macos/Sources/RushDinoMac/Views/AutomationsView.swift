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
                workflowTitle: { id in store.workflows.first { $0.workflowId == id }?.objective ?? "Workflow \(id.prefix(8))" },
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
                openWorkflow: { store.openWorkflow($0) },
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

/// Fills the page with pinned runs and a selection; used by the pages smoke.
struct AutomationsPreview {
    let runs: [String: [CronRun]]
    let selectedID: String?
}

extension EnvironmentValues {
    @Entry var automationsPreview: AutomationsPreview?
}
