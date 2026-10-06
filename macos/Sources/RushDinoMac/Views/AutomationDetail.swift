import RushDinoCore
import SwiftUI

struct AutomationDetail: View {
    let job: CronJob
    let runs: [CronRun]
    let gate: AutomationGate
    let agentName: (CronJob) -> String
    let workflowTitle: (String) -> String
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
    let openWorkflow: (String) -> Void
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
        case .workflowRun(let workflowID, let input):
            VStack(alignment: .leading, spacing: 6) {
                Text("Runs the workflow")
                Button { openWorkflow(workflowID) } label: {
                    HStack(spacing: 6) {
                        Image(systemName: Destination.workflows.symbol).font(.system(size: 11)).foregroundStyle(Theme.icon)
                        Text(workflowTitle(workflowID)).font(.system(size: 12.5, weight: .medium)).lineLimit(2)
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
            RunRow(run: run, openConversation: openConversation, openWorkflow: openWorkflow)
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
    let openWorkflow: (String) -> Void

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
                if let workflow = run.workflowId {
                    link(Destination.workflows.symbol, "Open workflow") { openWorkflow(workflow) }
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
        case .ok: WorkflowStateIcon(state: .done)
        case .running: WorkflowStateIcon(state: .running)
        case .failed: WorkflowStateIcon(state: .failed)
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
