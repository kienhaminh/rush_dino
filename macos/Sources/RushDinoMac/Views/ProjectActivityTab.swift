import RushDinoCore
import SwiftUI

/// Activity tab: the runs in the Project's conversations, newest first and grouped by day.
@MainActor
struct ProjectActivityTab: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var filter: ActivityFilter = .all

    private var runs: [ProjectActivity] {
        (store.projectDetail?.activity ?? []).filter { filter.includes(ProjectState.kind(run: $0.state)) }
    }

    private var groups: [(day: String, runs: [ProjectActivity])] {
        var result: [(String, [ProjectActivity])] = []
        for run in runs {
            let day = Stamp.day(run.createdAt)
            if let last = result.indices.last, result[last].0 == day {
                result[last].1.append(run)
            } else {
                result.append((day, [run]))
            }
        }
        return result
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                SegmentedControl(
                    label: "Filter", selection: $filter, options: ActivityFilter.allCases, title: \.rawValue
                )
                .controlSize(.small)
                .fixedSize()
                Text("\(runs.count) \(runs.count == 1 ? "run" : "runs") in this project’s conversations")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textSubtle)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 24)
            .padding(.top, 14)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if runs.isEmpty {
                        EmptyNote(
                            symbol: "list.bullet",
                            title: filter == .all ? "No runs yet" : "No runs match",
                            message: filter == .all ? "No runs in this project’s conversations yet." : "Try another filter."
                        )
                    }
                    ForEach(Array(groups.enumerated()), id: \.element.day) { index, group in
                        Text(group.day)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(Theme.textSubtle)
                            .padding(.top, index == 0 ? 0 : 14)
                            .padding(.bottom, 4)
                        ForEach(Array(group.runs.enumerated()), id: \.element.id) { row, run in
                            if row > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                            let backgroundRun = store.backgroundRuns.first { $0.id == run.id }
                            ActivityRow(
                                run: run,
                                conversation: conversationTitle(run.conversationId),
                                backgroundRun: backgroundRun,
                                open: { open(run) },
                                inspect: run.taskId.map { taskID in { store.openTaskActivity(taskID: taskID) } },
                                inspectBackgroundResult: backgroundRun.map { background in { store.openBackgroundRun(background) } },
                                inspectBackgroundSession: backgroundRun?.sessionId == nil ? nil : {
                                    if let backgroundRun { store.openBackgroundSession(backgroundRun) }
                                },
                                stop: stoppable(run) ? { stop(run, backgroundRun: backgroundRun) } : nil,
                                stopping: store.projectCommandPending || store.stoppingBackgroundRunIDs.contains(run.id)
                            )
                        }
                    }
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .task { await store.refreshBackgroundRuns() }
    }

    private func stoppable(_ run: ProjectActivity) -> Bool {
        run.kind == "assistant" && run.taskId == nil
            && ["queued", "running", "awaiting_input", "awaiting_approval", "blocked"].contains(run.state.lowercased())
    }

    private func open(_ run: ProjectActivity) {
        if run.traceId != nil {
            store.openRunTrace(run)
        } else {
            store.openSourceConversation(run.conversationId)
        }
    }

    private func stop(_ run: ProjectActivity, backgroundRun: BackgroundRun?) {
        if let backgroundRun {
            Task { await store.stopBackgroundRun(backgroundRun, projectID: projectID) }
        } else {
            Task { await store.stopProjectRun(run.id, projectID: projectID) }
        }
    }

    private func conversationTitle(_ id: String) -> String {
        if id == AppStore.defaultDesktopConversationID { return "Main" }
        return store.projectDetail?.conversations.first { $0.id == id }?.displayTitle ?? id
    }
}

private enum ActivityFilter: String, CaseIterable {
    case all = "All"
    case active = "Active"
    case failed = "Failed"
    case completed = "Completed"

    func includes(_ kind: StateMark.Kind) -> Bool {
        switch self {
        case .all: true
        case .active: kind == .running || kind == .waiting
        case .failed: kind == .failed
        case .completed: kind == .completed
        }
    }
}

private struct ActivityRow: View {
    let run: ProjectActivity
    let conversation: String
    var backgroundRun: BackgroundRun?
    let open: () -> Void
    var inspect: (() -> Void)?
    var inspectBackgroundResult: (() -> Void)?
    var inspectBackgroundSession: (() -> Void)?
    var stop: (() -> Void)?
    var stopping = false

    var body: some View {
        let kind = ProjectState.kind(run: run.state)
        HoverRow(action: open) {
            HStack(spacing: 12) {
                StateMark(kind: kind)
                VStack(alignment: .leading, spacing: 3) {
                    Text(run.title)
                        .font(.system(size: 13.5, weight: .medium))
                        .lineLimit(1)
                    HStack(spacing: 8) {
                        Text(conversation)
                        Text("·").opacity(0.55)
                        Text(ProjectState.label(run.state))
                    }
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
                    if let output = backgroundRun?.outputText,
                       !output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Text(output)
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(2)
                    } else if let error = backgroundRun?.error, !error.isEmpty {
                        Text(error)
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.danger)
                            .lineLimit(2)
                    }
                }
                Spacer(minLength: 8)
                HStack(spacing: 12) {
                    if let executions = run.executions, let inspect {
                        ExecutionChip(executions: executions, inspect: inspect)
                    }
                    if let inspectBackgroundResult {
                        Button("Result", action: inspectBackgroundResult)
                            .buttonStyle(.plain)
                    }
                    if let inspectBackgroundSession {
                        Button("Session", action: inspectBackgroundSession)
                            .buttonStyle(.plain)
                    }
                    if let stop {
                        Button("Stop", action: stop)
                            .controlSize(.small)
                            .disabled(stopping)
                            .hoverHint("Stop this Project request after the current step returns")
                    }
                    Text(Stamp.duration(from: run.createdAt, to: run.completedAt))
                        .font(.system(size: 11.5, design: .monospaced))
                    Text(Stamp.clock(run.createdAt))
                        .font(.system(size: 11.5, design: .monospaced))
                        .frame(width: 52, alignment: .trailing)
                    Image(systemName: "chevron.right").font(.system(size: 11)).foregroundStyle(Theme.icon)
                }
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
            }
        }
        .help(run.traceId == nil ? "Open the conversation for this run" : "Open the trace of this run")
    }
}

private struct ExecutionChip: View {
    let executions: ProjectActivityExecutions
    let inspect: () -> Void

    var body: some View {
        Button(action: inspect) {
            HStack(spacing: 6) {
                Image(systemName: "list.bullet").font(.system(size: 10))
                Text(executions.total == 1 ? "1 execution" : "\(executions.total) executions")
                if executions.failed > 0 {
                    Text("·")
                    Text("\(executions.failed) failed").foregroundStyle(Theme.danger)
                }
                let unresolved = executions.unknown + executions.cleanupUnconfirmed
                if unresolved > 0 {
                    Text("·")
                    Text("\(unresolved) unresolved").foregroundStyle(Theme.attention)
                }
                if executions.running > 0 {
                    Text("·")
                    Text("\(executions.running) running").foregroundStyle(Tone.live.text)
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 22)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.plain)
        .hoverHint("Inspect this task's executions")
    }
}
