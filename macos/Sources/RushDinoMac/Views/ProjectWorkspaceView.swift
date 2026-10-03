import AppKit
import RushDinoCore
import SwiftUI

/// Project page: header, workspace folders, Specs, activity, and the project's plans.
@MainActor
struct ProjectWorkspaceView: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var filter: PlanBucket?
    @State private var searchQuery = ""
    @State private var showingEditSheet = false
    @State private var showingLinkSheet = false
    @State private var pendingUnlink: PlanSummary?
    @State private var wide = true

    private var project: ProjectSummary? {
        store.projectDetail?.project ?? store.projects.first { $0.id == projectID }
    }

    private var folders: [ProjectFolder] {
        store.projectDetail?.folders ?? project?.folders ?? []
    }

    private var allPlans: [PlanSummary] {
        store.projectDetail?.plans ?? store.projectPlans
    }

    private var filteredPlans: [PlanSummary] {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        return allPlans.filter { plan in
            (filter == nil || PlanBucket(state: plan.state) == filter)
                && (query.isEmpty
                    || plan.objective.localizedCaseInsensitiveContains(query)
                    || plan.planId.localizedCaseInsensitiveContains(query))
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.projectError {
                ErrorBanner(message: error) { store.dismissProjectError() }
            }

            if let project {
                ScrollView {
                    VStack(alignment: .leading, spacing: 28) {
                        header(project)
                        if wide {
                            HStack(alignment: .top, spacing: 32) {
                                mainColumn(project)
                                sideColumn(project).frame(width: 300)
                            }
                        } else {
                            mainColumn(project)
                            sideColumn(project)
                        }
                    }
                    .pagePadding()
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onGeometryChange(for: Bool.self) { $0.size.width >= 900 } action: { wide = $0 }
                }
            } else if store.projectDetailLoading {
                DinoLoader()
            } else {
                notFound
            }
        }
        .background(Theme.canvas)
        .task(id: projectID) {
            await store.loadProjectDetail(projectID)
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled, store.selectedProjectID == projectID else { return }
                await store.loadProjectDetail(projectID)
            }
        }
        .sheet(isPresented: $showingEditSheet) {
            if let project {
                EditProjectSheet(store: store, project: project, isPresented: $showingEditSheet)
                    .hintHost()
            }
        }
        .sheet(isPresented: $showingLinkSheet) {
            LinkPlanSheet(store: store, projectID: projectID, isPresented: $showingLinkSheet)
                .hintHost()
        }
        .confirmationDialog(
            "Unlink this plan?",
            isPresented: Binding(
                get: { pendingUnlink != nil },
                set: { if !$0 { pendingUnlink = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingUnlink
        ) { plan in
            Button("Unlink", role: .destructive) {
                Task { await store.unlinkPlanFromProject(projectID: projectID, planID: plan.planId) }
            }
        } message: { _ in
            Text("The plan keeps running; it just leaves this project.")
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

    private func mainColumn(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 28) {
            plansSection(project)
            ProjectSpecsSection(store: store, projectID: projectID)
            ProjectLearningSection(store: store, projectID: projectID)
            activitySection
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func sideColumn(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 28) {
            ProjectCapsSection(store: store, project: project)
            foldersSection
            ProjectPinsSection(store: store, projectID: projectID)
            ProjectUploadsSection(store: store, projectID: projectID)
        }
    }

    // MARK: Header

    private func header(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                PageTitle(text: project.name)
                Spacer()
                iconButton("arrow.clockwise", help: "Refresh project") {
                    Task { await store.loadProjectDetail(projectID) }
                }
                iconButton("gearshape", help: "Project settings") { showingEditSheet = true }
                Button("Link Plan") { showingLinkSheet = true }
                    .help("Link a plan")
                Button {
                    store.revealMainChat()
                } label: {
                    Label("Main Chat", systemImage: "bubble.left.and.bubble.right")
                }
                .buttonStyle(.primary)
                .help("Show Main Agent Chat")
            }

            if !project.path.isEmpty, !folders.contains(where: { $0.path == project.path }) {
                Button {
                    NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: project.path)
                } label: {
                    Meta(text: project.path)
                }
                .buttonStyle(.plain)
                .help("Reveal in Finder")
            }

            if !project.description.isEmpty {
                Text(project.description)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            projectManager(project)
            stats
        }
    }

    private func projectManager(_ project: ProjectSummary) -> some View {
        let state = project.pmState?.lowercased() ?? (project.pmAgentId == nil ? "missing" : "assigned")
        let hasActivePMRun = store.projectDetail?.activity.contains {
            $0.kind == "assistant" && $0.taskId == nil
                && ["queued", "running", "awaiting_input", "awaiting_approval"].contains($0.state)
        } == true
        let needsSetup = project.pmAgentId == nil || state == "failed" || (state == "initializing" && !hasActivePMRun)
        let action = state == "failed" ? "Retry PM" : "Set Up PM"

        return HStack(spacing: 10) {
            Image(systemName: "person.crop.circle")
                .font(.system(size: 16))
                .foregroundStyle(Theme.textMuted)
            VStack(alignment: .leading, spacing: 3) {
                Text("Project Manager")
                    .font(.system(size: Theme.secondary, weight: .semibold))
                Text(project.pmAgentId.map { "Owner · \($0)" } ?? "No Project Manager assigned")
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(1)
                    .textSelection(.enabled)
            }
            Spacer(minLength: 8)
            StatusBadge(text: state, tone: projectManagerTone(state))
            if needsSetup {
                Button(action) {
                    Task {
                        await store.askMainAboutProject(
                            project,
                            prompt: "Initialize the assigned Project Manager for this Project. Read the Project instructions, folders, and Library, then report when you are ready."
                        )
                    }
                }
                .controlSize(.small)
                .disabled(store.projectCommandPending)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .card(fill: Theme.surface)
    }

    private func projectManagerTone(_ state: String) -> Tone {
        switch state {
        case "ready": .success
        case "failed": .danger
        case "initializing", "pending": .attention
        default: .neutral
        }
    }

    private var stats: some View {
        HStack(spacing: 0) {
            stat("Plans", allPlans.count, tint: Theme.text)
            ForEach(PlanBucket.summarized, id: \.self) { bucket in
                Rectangle().fill(Theme.border).frame(width: 1, height: 28)
                stat(bucket.title, count(bucket), tint: bucket.tint)
            }
        }
        .card(fill: Theme.surface)
    }

    private func stat(_ label: String, _ value: Int, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("\(value)")
                .font(.system(size: Theme.headline, weight: .semibold, design: .monospaced))
                .foregroundStyle(value == 0 ? Theme.textMuted : tint)
            SectionTitle(text: label, size: .panel)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func count(_ bucket: PlanBucket) -> Int {
        allPlans.filter { PlanBucket(state: $0.state) == bucket }.count
    }

    // MARK: Folders

    private var activity: [ProjectActivity] {
        store.projectDetail?.activity ?? []
    }

    private var activitySection: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: "Activity", count: activity.isEmpty ? nil : activity.count)
            if activity.isEmpty {
                Text("No Project requests yet.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .overlay(
                        RoundedRectangle(cornerRadius: Theme.Radius.sm)
                            .strokeBorder(Theme.border, style: StrokeStyle(lineWidth: 1, dash: [4]))
                    )
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(activity.enumerated()), id: \.element.id) { index, run in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        ActivityRow(
                            run: run,
                            conversation: conversationTitle(run.conversationId),
                            open: { store.openSourceConversation(run.conversationId) },
                            inspect: run.taskId.map { taskID in { store.openTaskActivity(taskID: taskID) } },
                            stop: run.kind == "assistant" && run.taskId == nil && ["queued", "running", "awaiting_input", "awaiting_approval"].contains(run.state)
                                ? { Task { await store.stopProjectRun(run.id, projectID: projectID) } } : nil,
                            stopping: store.projectCommandPending
                        )
                    }
                }
                .card(fill: Theme.surface)
            }
        }
    }

    private func conversationTitle(_ id: String) -> String {
        if id == AppStore.defaultDesktopConversationID { return "Main" }
        return store.projectDetail?.conversations.first { $0.id == id }?.displayTitle ?? id
    }

    private var foldersSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "Folders", count: folders.isEmpty ? nil : folders.count)
                Spacer()
                iconButton("plus", help: "Add folder") { addFolderWithPicker() }
            }

            if folders.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("No folders yet. Add the directories this project works in.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Add Folder…") { addFolderWithPicker() }
                        .controlSize(.small)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.Radius.sm)
                        .strokeBorder(Theme.border, style: StrokeStyle(lineWidth: 1, dash: [4]))
                )
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(folders.enumerated()), id: \.element.id) { index, folder in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        FolderRow(folder: folder) {
                            Task { await store.removeProjectFolder(projectID: projectID, folderID: folder.id) }
                        }
                    }
                }
                .card(fill: Theme.surface)
            }
        }
    }

    private func addFolderWithPicker() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.canCreateDirectories = true
        panel.prompt = "Add to Project"
        panel.message = "Choose folder(s) to add to \(project?.name ?? "project")"
        guard panel.runModal() == .OK else { return }
        for url in panel.urls {
            Task { await store.addProjectFolder(projectID: projectID, path: url.path) }
        }
    }

    // MARK: Plans

    private func plansSection(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                SectionTitle(text: "Plans")
                Spacer()
                if !allPlans.isEmpty {
                    SegmentedControl(
                        label: "Filter",
                        selection: $filter,
                        options: [nil] + PlanBucket.allCases.map(Optional.some),
                        title: { $0?.title ?? "All" }
                    )
                    .controlSize(.small)
                    .fixedSize()

                    TextField("Search", text: $searchQuery)
                        .textFieldStyle(.field)
                        .controlSize(.small)
                        .frame(width: 180)
                }
            }

            if allPlans.isEmpty {
                emptyPlans(project)
            } else if filteredPlans.isEmpty {
                Text("No plans match the filter.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity)
                    .padding(24)
                    .card()
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(filteredPlans.enumerated()), id: \.element.id) { index, plan in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        planRow(plan)
                    }
                }
                .card(fill: Theme.surface)
            }
        }
    }

    private func planRow(_ plan: PlanSummary) -> some View {
        Button {
            store.openPlan(plan.planId)
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                PlanStatus(state: plan.state)
                    .frame(width: 96, alignment: .leading)
                VStack(alignment: .leading, spacing: 3) {
                    Text(plan.objective)
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .foregroundStyle(Theme.text)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                    if let reason = plan.reason, !reason.isEmpty {
                        Text(reason)
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.attention)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 12)
                Meta(text: rowMeta(plan))
                Image(systemName: "chevron.right")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Open in Plans")
        .contextMenu {
            Button("Open in Plans") { store.openPlan(plan.planId) }
            if let conversationId = plan.conversationId {
                Button("Open Source Conversation") { store.openSourceConversation(conversationId) }
            }
            Divider()
            Button("Unlink from Project…", role: .destructive) { pendingUnlink = plan }
        }
    }

    private func rowMeta(_ plan: PlanSummary) -> String {
        let version = "v\(plan.planVersion)"
        guard let stamp = plan.updatedAt ?? plan.createdAt else { return version }
        return "\(version) · \(stamp.prefix(16).replacingOccurrences(of: "T", with: " "))"
    }

    private func emptyPlans(_ project: ProjectSummary) -> some View {
        VStack(spacing: 10) {
            Image(systemName: "arrow.triangle.branch")
                .font(.system(size: 24))
                .foregroundStyle(Theme.textMuted)
            Text("No plans yet")
                .font(.system(size: Theme.body, weight: .medium))
            Text("Link an existing plan, or start a chat and ask the assistant to plan work for \(project.name).")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 380)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .overlay(
            RoundedRectangle(cornerRadius: Theme.Radius.sm)
                .strokeBorder(Theme.border, style: StrokeStyle(lineWidth: 1, dash: [4]))
        )
    }

    private func iconButton(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol) }
            .buttonStyle(.icon)
            .hoverHint(help)
    }

}

private struct ActivityRow: View {
    let run: ProjectActivity
    let conversation: String
    let open: () -> Void
    var inspect: (() -> Void)?
    var stop: (() -> Void)?
    var stopping = false

    var body: some View {
        HStack(spacing: 10) {
            Button(action: open) {
                HStack(spacing: 10) {
                    Text(run.title)
                        .font(.system(size: Theme.body))
                        .lineLimit(1)
                    Spacer()
                    Meta(text: conversation)
                    Text(run.state)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(run.state == "failed" ? Theme.danger : Theme.textMuted)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Open the conversation for this run")
            if let inspect, let executions = run.executions {
                Button(action: inspect) {
                    HStack(spacing: 6) {
                        Image(systemName: "list.bullet.indent")
                        Text(executions.total == 1 ? "1 execution" : "\(executions.total) executions")
                        if executions.failed > 0 {
                            Text("\(executions.failed) failed").foregroundStyle(Theme.danger)
                        }
                        if executions.unknown + executions.cleanupUnconfirmed > 0 {
                            Text("\(executions.unknown + executions.cleanupUnconfirmed) unresolved")
                                .foregroundStyle(Theme.attention)
                        }
                        if executions.running > 0 {
                            Text("\(executions.running) running").foregroundStyle(Theme.attention)
                        }
                    }
                    .font(.system(size: Theme.micro, weight: .medium))
                }
                .buttonStyle(.ghost)
                .hoverHint("Inspect this task's executions")
            }
            if let stop {
                Button("Stop", action: stop)
                    .controlSize(.small)
                    .disabled(stopping)
                    .hoverHint("Stop this Project request after the current step returns")
            }
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 12)
    }
}

private struct FolderRow: View {
    let folder: ProjectFolder
    let remove: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "folder.fill")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.accent)
            Text(folder.name)
                .font(.system(size: Theme.secondary, weight: .medium))
                .foregroundStyle(Theme.text)
                .lineLimit(1)
            Text(folder.path)
                .font(.system(size: Theme.micro, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 8)
            HStack(spacing: 10) {
                action("arrow.up.forward.square", help: "Reveal in Finder") {
                    NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: folder.path)
                }
                action("doc.on.doc", help: "Copy path") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(folder.path, forType: .string)
                }
                action("xmark", help: "Remove from project", perform: remove)
            }
            .opacity(hovering ? 1 : 0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }

    private func action(_ symbol: String, help: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            Image(systemName: symbol)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
        }
        .buttonStyle(.plain)
        .hoverHint(help)
    }
}

private enum PlanBucket: CaseIterable {
    case running, draft, completed, failed

    static let summarized: [PlanBucket] = [.running, .completed, .failed]

    init?(state: String) {
        switch state.lowercased() {
        case "executing", "running", "waiting_for_input", "pending": self = .running
        case "draft", "queued": self = .draft
        case "completed", "succeeded", "verified", "done": self = .completed
        case "failed", "cancelled", "blocked": self = .failed
        default: return nil
        }
    }

    var title: String {
        switch self {
        case .running: "Running"
        case .draft: "Draft"
        case .completed: "Completed"
        case .failed: "Failed"
        }
    }

    var tint: Color {
        switch self {
        case .running: Theme.accentText
        case .draft: Theme.textMuted
        case .completed: Theme.success
        case .failed: Theme.danger
        }
    }
}
