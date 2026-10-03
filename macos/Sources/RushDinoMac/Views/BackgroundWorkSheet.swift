import RushDinoCore
import SwiftUI

@MainActor
struct BackgroundWorkToggle: View {
    @Bindable var store: AppStore

    private var activeCount: Int { store.backgroundRuns.filter(\.isActive).count }
    private var latestIsFailure: Bool {
        guard let latest = store.backgroundRuns.first else { return false }
        return latest.error != nil || ["failed", "aborted"].contains(latest.state.lowercased())
    }

    var body: some View {
        Button { store.showingBackgroundWork = true } label: {
            Image(systemName: "list.bullet.rectangle")
                .font(.system(size: 14))
                .frame(width: 28, height: 28)
                .overlay(alignment: .topTrailing) {
                    if activeCount > 0 || latestIsFailure || !store.backgroundRuns.isEmpty
                        || store.backgroundRunsError != nil || store.backgroundActionError != nil {
                        Text(activeCount > 0 ? "\(activeCount)" : latestIsFailure || store.backgroundRunsError != nil || store.backgroundActionError != nil ? "!" : "✓")
                            .font(.system(size: 9.5, weight: .bold))
                            .foregroundStyle(latestIsFailure || store.backgroundRunsError != nil || store.backgroundActionError != nil ? Theme.danger : Theme.accent)
                            .frame(minWidth: 14, minHeight: 14)
                            .background(latestIsFailure || store.backgroundRunsError != nil || store.backgroundActionError != nil ? Theme.dangerSurface : Theme.accentSurface, in: Capsule())
                            .offset(x: 1)
                    }
                }
        }
        .buttonStyle(.icon)
        .foregroundStyle(store.showingBackgroundWork ? Theme.text : Theme.icon)
        .frame(width: RootView.headerHeight, height: RootView.headerHeight)
        .help("Background work")
        .accessibilityLabel("Background work")
        .accessibilityValue(activeCount > 0 ? "\(activeCount) active" : latestIsFailure ? "Latest run failed" : "\(store.backgroundRuns.count) runs")
    }
}

@MainActor
struct BackgroundWorkSheet: View {
    @Bindable var store: AppStore
    @State private var expandedRunID: String?
    @State private var sourceTarget: SourceConversationTarget?
    @State private var sourceTitle = "Source session"
    @State private var traceTarget: TraceTarget?

    init(store: AppStore) {
        self.store = store
        _expandedRunID = State(initialValue: store.selectedBackgroundRunID)
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let error = store.backgroundActionError ?? store.backgroundRunsError {
                ErrorBanner(message: error) {
                    store.backgroundActionError = nil
                    store.backgroundRunsError = nil
                }
                    .padding(.horizontal, 18)
                    .padding(.bottom, 10)
            }
            if store.backgroundRuns.isEmpty {
                Spacer()
                EmptyNote(
                    symbol: "list.bullet.rectangle",
                    title: store.backgroundRunsLoading ? "Loading background work…" : "No background work yet",
                    message: "Actions started from Projects and Machine appear here with their progress and results."
                )
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(store.backgroundRuns) { run in
                            BackgroundRunCard(
                                run: run,
                                expanded: expandedRunID == run.id,
                                stopping: store.stoppingBackgroundRunIDs.contains(run.id),
                                stop: { Task { await store.stopBackgroundRun(run) } },
                                inspectSession: {
                                    sourceTitle = "\(run.displayTitle) · Source session"
                                    sourceTarget = run.sessionId.map { SourceConversationTarget(id: $0) }
                                },
                                inspectTrace: run.traceId == nil ? nil : {
                                    traceTarget = TraceTarget(
                                        traceID: run.traceId,
                                        scope: TraceQuery(conversationId: run.sessionId ?? run.conversationId)
                                    )
                                },
                                toggle: { expandedRunID = expandedRunID == run.id ? nil : run.id }
                            )
                            if run.id != store.backgroundRuns.last?.id {
                                Rectangle().fill(Theme.border).frame(height: 1)
                            }
                        }
                    }
                    .padding(.horizontal, 18)
                    .padding(.bottom, 18)
                }
                .scrollIndicators(.never)
            }
        }
        .frame(minWidth: 620, idealWidth: 760, minHeight: 420, idealHeight: 590)
        .task {
            await store.refreshBackgroundRuns()
            while !Task.isCancelled, store.backgroundRuns.contains(where: \.isActive) {
                do { try await Task.sleep(for: .seconds(3)) } catch { return }
                guard !Task.isCancelled else { return }
                await store.refreshBackgroundRuns()
            }
        }
        .onChange(of: store.selectedBackgroundRunID) { _, id in
            expandedRunID = id
        }
        .onAppear {
            expandedRunID = store.selectedBackgroundRunID ?? store.backgroundRuns.first?.id
        }
        .onDisappear { store.selectedBackgroundRunID = nil }
        .sheet(item: $sourceTarget) { target in
            if let api = store.api {
                SourceConversationView(api: api, conversationID: target.id, title: sourceTitle) {
                    sourceTarget = nil
                }
                .hintHost()
                .frame(minWidth: 760, idealWidth: 920, minHeight: 560, idealHeight: 720)
            }
        }
        .sheet(item: $traceTarget) { target in
            if let api = store.api {
                TracePanel(api: api, target: target) { traceTarget = nil }
                    .hintHost()
                    .frame(minWidth: 1080, idealWidth: 1240, minHeight: 620, idealHeight: 760)
            }
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Background work")
                    .font(.system(size: 16, weight: .semibold))
                Text("\(store.backgroundRuns.count) \(store.backgroundRuns.count == 1 ? "run" : "runs")")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            Spacer()
            Button {
                Task { await store.refreshBackgroundRuns() }
            } label: {
                if store.backgroundRunsLoading {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.icon)
            .disabled(store.backgroundRunsLoading)
            .hoverHint("Refresh")
            Button("Done") { store.showingBackgroundWork = false }
                .buttonStyle(.secondary)
                .controlSize(.small)
        }
        .padding(.horizontal, 20)
        .frame(height: 60)
    }
}

private struct BackgroundRunCard: View {
    let run: BackgroundRun
    let expanded: Bool
    let stopping: Bool
    let stop: () -> Void
    let inspectSession: () -> Void
    var inspectTrace: (() -> Void)?
    let toggle: () -> Void

    private var result: String? {
        run.error?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? run.outputText?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
    }

    private var sourceLabel: String? {
        switch run.source {
        case .some("project_pm"): "Project action"
        case .some("ui_action"): "Workspace action"
        default: nil
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 10) {
                StateMark(kind: ProjectState.kind(run: run.state))
                VStack(alignment: .leading, spacing: 3) {
                    Text(run.displayTitle)
                        .font(.system(size: 13.5, weight: .medium))
                        .lineLimit(1)
                    HStack(spacing: 7) {
                        Text(ProjectState.label(run.state))
                        if let sourceLabel {
                            Text("· \(sourceLabel)")
                        }
                    }
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
                }
                Spacer(minLength: 8)
                if run.isActive {
                    Button("Stop", action: stop)
                        .controlSize(.small)
                        .disabled(stopping)
                        .hoverHint("Stop this background run")
                }
                Button(action: toggle) {
                    Image(systemName: expanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Theme.icon)
                .accessibilityLabel(expanded ? "Collapse result" : "Expand result")
            }
            if expanded {
                if let input = run.inputText?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Request").font(.system(size: 11, weight: .semibold)).foregroundStyle(Theme.textSubtle)
                        Text(input).font(.system(size: 12.5)).foregroundStyle(Theme.textMuted).textSelection(.enabled)
                    }
                }
                if let result {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(run.error == nil ? "Result" : "Failure")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(run.error == nil ? Theme.textSubtle : Theme.danger)
                        Text(result)
                            .font(.system(size: 12.5))
                            .foregroundStyle(run.error == nil ? Theme.text : Theme.danger)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } else if run.isActive {
                    HStack(spacing: 7) {
                        ProgressView().controlSize(.mini)
                        Text("Waiting for the result…")
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.textSubtle)
                    }
                }
                HStack(spacing: 12) {
                    if run.sessionId != nil {
                        Button("Open source session", action: inspectSession)
                            .buttonStyle(.plain)
                            .font(.system(size: 11.5, weight: .medium))
                    }
                    if let inspectTrace {
                        Button("Open trace", action: inspectTrace)
                            .buttonStyle(.plain)
                            .font(.system(size: 11.5, weight: .medium))
                    }
                    Spacer()
                    Text(run.activityDate.prefix(19).replacingOccurrences(of: "T", with: " "))
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(Theme.textSubtle)
                }
            }
        }
        .padding(.vertical, 12)
    }
}

private extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}
