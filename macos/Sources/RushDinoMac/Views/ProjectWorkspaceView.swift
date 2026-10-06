import AppKit
import RushDinoCore
import SwiftUI

/// Project page: header, tabs, and the Overview, Workflows, Library and Activity of one Project.
@MainActor
struct ProjectWorkspaceView: View {
    @Bindable var store: AppStore
    let projectID: String

    @Environment(\.projectPreviewTab) private var previewTab
    @State private var tab: ProjectTab = .overview
    @State private var showingEditSheet = false
    @State private var showingLinkSheet = false
    @State private var pendingUnlink: WorkflowSummary?

    private var project: ProjectSummary? {
        store.projectDetail?.project ?? store.projects.first { $0.id == projectID }
    }

    private var workflows: [WorkflowSummary] {
        store.projectDetail?.workflows ?? store.projectWorkflows
    }

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.projectError {
                ErrorBanner(message: error) { store.dismissProjectError() }
            }

            if let project {
                header(project)
                tabs
                content(project)
            } else if store.projectDetailLoading {
                DinoLoader()
            } else {
                notFound
            }
        }
        .background(Theme.canvas)
        .onAppear { if let previewTab { tab = previewTab } }
        .task(id: projectID) {
            await store.loadProjectDetail(projectID)
            if tab == .activity, hasActiveActivityRuns { await store.refreshBackgroundRuns() }
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled, store.selectedProjectID == projectID else { return }
                await store.loadProjectDetail(projectID)
                if tab == .activity, hasActiveActivityRuns { await store.refreshBackgroundRuns() }
            }
        }
        .sheet(isPresented: $showingEditSheet) {
            if let project {
                EditProjectSheet(store: store, project: project, isPresented: $showingEditSheet)
                    .hintHost()
            }
        }
        .sheet(isPresented: $showingLinkSheet) {
            LinkWorkflowSheet(store: store, projectID: projectID, isPresented: $showingLinkSheet)
                .hintHost()
        }
        .confirmationDialog(
            "Unlink this workflow?",
            isPresented: Binding(
                get: { pendingUnlink != nil },
                set: { if !$0 { pendingUnlink = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingUnlink
        ) { workflow in
            Button("Unlink", role: .destructive) {
                Task { await store.unlinkWorkflowFromProject(projectID: projectID, workflowID: workflow.workflowId) }
            }
        } message: { _ in
            Text("The workflow keeps running; it just leaves this project.")
        }
    }

    private var notFound: some View {
        VStack(spacing: 12) {
            Image(systemName: "folder.badge.questionmark")
                .font(.system(size: 32))
                .foregroundStyle(Theme.textMuted)
            Text("Project not found")
                .font(.system(size: Theme.headline, weight: .semibold))
            Button("Go to Chat") { store.loadDestination(.chat) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var hasActiveActivityRuns: Bool {
        store.projectDetail?.activity.contains {
            ["queued", "running", "awaiting_input", "awaiting_approval", "blocked"].contains($0.state.lowercased())
        } == true
    }

    // MARK: Header

    private func header(_ project: ProjectSummary) -> some View {
        let pm = ProjectManagerState(project: project, store: store)
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 14) {
                Text(monogram(project.name))
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundStyle(Theme.textMuted)
                    .frame(width: 40, height: 40)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 11))
                    .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(Theme.border))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(project.name)
                        .font(.system(size: 22, weight: .semibold))
                        .tracking(-0.3)
                        .lineLimit(1)
                    pathLine(project, pm: pm)
                }
                Spacer(minLength: 12)
                HStack(spacing: 6) {
                    iconButton("arrow.clockwise", help: "Refresh project") {
                        Task { await store.loadProjectDetail(projectID) }
                    }
                    iconButton("slider.horizontal.3", help: "Project settings") { showingEditSheet = true }
                    if pm.needsSetup {
                        Button(pm.action) {
                            Task {
                                await store.startProjectAction(
                                    project,
                                    prompt: "Initialize the assigned Project Manager for this Project. Read the Project instructions, folders, and Library, then report when you are ready.",
                                    title: "Initialize \(project.name) PM"
                                )
                            }
                        }
                        .disabled(store.projectCommandPending)
                    }
                    Button("Link Workflow") { showingLinkSheet = true }
                        .help("Link a workflow")
                    Button {
                        store.revealMainChat()
                    } label: {
                        Label("Project Chat", systemImage: "bubble.left")
                    }
                    .buttonStyle(.primary)
                    .help("Show Main Agent Chat")
                }
            }
            if tab == .overview, !project.description.isEmpty {
                Text(project.description)
                    .font(.system(size: Theme.secondary))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: 620, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 12)
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func pathLine(_ project: ProjectSummary, pm: ProjectManagerState) -> some View {
        HStack(spacing: 6) {
            if !project.path.isEmpty {
                Button {
                    NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: project.path)
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "folder").font(.system(size: 11))
                        Text(NSString(string: project.path).abbreviatingWithTildeInPath)
                            .font(.system(size: 12, design: .monospaced))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
                .buttonStyle(.plain)
                .help("Reveal in Finder")
                Text("·").opacity(0.6)
            }
            DinoAvatar(size: 16)
            Text("\(project.name) PM")
            if let state = pm.stateLabel {
                Text("· \(state)").foregroundStyle(pm.tone.text)
            }
        }
        .font(.system(size: 12))
        .foregroundStyle(Theme.textSubtle)
    }

    private var tabs: some View {
        VStack(spacing: 0) {
            ProjectTabBar(selection: $tab, counts: [.workflows: workflows.count])
                .padding(.horizontal, 24)
                .padding(.top, 14)
                .padding(.bottom, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
            Rectangle().fill(Theme.border).frame(height: 1)
        }
    }

    @ViewBuilder private func content(_ project: ProjectSummary) -> some View {
        switch tab {
        case .overview:
            ProjectOverviewTab(store: store, project: project, workflows: workflows, select: { tab = $0 }, unlink: { pendingUnlink = $0 })
        case .workflows:
            ProjectWorkflowsTab(store: store, project: project, workflows: workflows, unlink: { pendingUnlink = $0 })
        case .library:
            ProjectLibraryTab(store: store, project: project)
        case .activity:
            ProjectActivityTab(store: store, projectID: projectID)
        }
    }

    private func iconButton(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol).font(.system(size: 13)) }
            .buttonStyle(.icon)
            .hoverHint(help)
    }

    private func monogram(_ name: String) -> String {
        name.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "#"
    }
}

/// What the Project Manager row needs: its state, whether it can be set up, and the action's label.
@MainActor
private struct ProjectManagerState {
    let state: String
    let needsSetup: Bool

    init(project: ProjectSummary, store: AppStore) {
        state = project.pmState?.lowercased() ?? (project.pmAgentId == nil ? "missing" : "assigned")
        let hasActivePMRun = store.projectDetail?.activity.contains {
            $0.kind == "assistant" && $0.taskId == nil
                && ["queued", "running", "awaiting_input", "awaiting_approval"].contains($0.state)
        } == true
        needsSetup = project.pmAgentId == nil || state == "failed" || (state == "initializing" && !hasActivePMRun)
    }

    var action: String { state == "failed" ? "Retry PM" : "Set Up PM" }

    var stateLabel: String? {
        switch state {
        case "ready", "assigned": nil
        case "missing": "not assigned"
        default: state
        }
    }

    var tone: Tone {
        switch state {
        case "failed": .danger
        case "initializing": .live
        case "pending": .attention
        default: .neutral
        }
    }
}

extension EnvironmentValues {
    /// Opens the Project page on this tab; the pages smoke sets it to render each tab.
    @Entry var projectPreviewTab: ProjectTab?
}
