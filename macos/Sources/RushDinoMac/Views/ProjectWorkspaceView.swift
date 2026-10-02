import AppKit
import RushDinoCore
import SwiftUI

/// A Project's plans, Library, and recent activity.
@MainActor
struct ProjectWorkspaceView: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var filter: PlanBucket?
    @State private var searchQuery = ""
    @State private var showingEditSheet = false
    @State private var showingLinkSheet = false
    @State private var pendingUnlink: PlanSummary?
    @State private var selectedTab: ProjectWorkspaceTab = .overview
    @State private var activityFilter: ProjectActivityFilter = .all
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var wide: Bool { contentWidth >= 820 }
    private var compactHeader: Bool { contentWidth < 600 }
    private var compactStats: Bool { contentWidth < 480 }
    private var compactPlanControls: Bool { contentWidth < 700 }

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
                    VStack(alignment: .leading, spacing: 0) {
                        header(project)
                        tabBar
                            .padding(.top, 18)
                            .padding(.bottom, 16)
                        selectedContent(project)
                    }
                    .pagePadding()
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else if store.projectDetailLoading {
                DinoLoader()
            } else {
                notFound
            }
        }
        .background(Theme.canvas)
        .task(id: projectID) {
            selectedTab = .overview
            filter = nil
            searchQuery = ""
            activityFilter = .all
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
            AppIcon(.questionFolder, size: 32)
                .foregroundStyle(Theme.textMuted)
            Text("Project not found")
                .font(.system(size: Theme.headline, weight: .semibold))
            Button("Go to Chat") { store.loadDestination(.chat) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private func selectedContent(_ project: ProjectSummary) -> some View {
        switch selectedTab {
        case .overview:
            if wide {
                HStack(alignment: .top, spacing: 36) {
                    overviewMain
                        .frame(maxWidth: .infinity, alignment: .leading)
                    overviewSidebar(project)
                        .frame(width: 288, alignment: .leading)
                }
            } else {
                VStack(alignment: .leading, spacing: 28) {
                    overviewMain
                    overviewSidebar(project)
                }
            }
        case .plans:
            plansSection(project)
        case .library:
            libraryContent
        case .activity:
            activitySection
        }
    }

    private var overviewMain: some View {
        VStack(alignment: .leading, spacing: 24) {
            stats
            overviewPlans
            ProjectSpecsSection(
                store: store,
                projectID: projectID,
                limit: 3,
                onShowAll: { selectedTab = .library }
            )
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func overviewSidebar(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 24) {
            ProjectCapsSection(store: store, project: project)
            foldersSection
            ProjectPinsSection(store: store, projectID: projectID)
        }
    }

    private var libraryContent: some View {
        Group {
            if wide {
                HStack(alignment: .top, spacing: 36) {
                    VStack(alignment: .leading, spacing: 24) {
                        ProjectSpecsSection(store: store, projectID: projectID)
                        ProjectUploadsSection(store: store, projectID: projectID)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .leading, spacing: 24) {
                        foldersSection
                        ProjectPinsSection(store: store, projectID: projectID)
                    }
                    .frame(width: 288, alignment: .leading)
                }
            } else {
                VStack(alignment: .leading, spacing: 24) {
                    ProjectSpecsSection(store: store, projectID: projectID)
                    ProjectUploadsSection(store: store, projectID: projectID)
                    foldersSection
                    ProjectPinsSection(store: store, projectID: projectID)
                }
            }
        }
    }

    // MARK: Header

    private func header(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            if compactHeader {
                VStack(alignment: .leading, spacing: 10) {
                    projectIdentity(project)
                    projectActions
                }
            } else {
                HStack(alignment: .center, spacing: 14) {
                    projectMark(project)
                    projectIdentityText(project)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    projectActions
                }
            }

            if selectedTab == .overview, !project.description.isEmpty {
                Text(project.description)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var projectActions: some View {
        HStack(spacing: 6) {
            iconButton(.refresh, help: "Refresh project") {
                Task { await store.loadProjectDetail(projectID) }
            }
            iconButton(.settings, help: "Project settings") { showingEditSheet = true }
            linkPlanButton
            mainChatButton
        }
    }

    private func projectIdentity(_ project: ProjectSummary) -> some View {
        HStack(alignment: .center, spacing: 12) {
            projectMark(project)
            projectIdentityText(project)
        }
    }

    private func projectMark(_ project: ProjectSummary) -> some View {
        Text(String(project.name.first ?? "P").uppercased())
            .font(.system(size: 17, weight: .semibold))
            .foregroundStyle(Theme.textMuted)
            .frame(width: 40, height: 40)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 11))
            .overlay(RoundedRectangle(cornerRadius: 11).stroke(Theme.border))
    }

    private func projectIdentityText(_ project: ProjectSummary) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(project.name)
                .font(.system(size: 22, weight: .semibold))
                .foregroundStyle(Theme.text)
                .lineLimit(1)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 7) {
                    projectPath(project)
                    projectManager(project)
                }
                VStack(alignment: .leading, spacing: 4) {
                    projectPath(project)
                    projectManager(project)
                }
            }
        }
    }

    @ViewBuilder
    private func projectPath(_ project: ProjectSummary) -> some View {
        if !project.path.isEmpty {
            Button {
                NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: project.path)
            } label: {
                Label { Text(project.path) } icon: { AppIcon(.folder, size: Theme.micro) }
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .buttonStyle(.plain)
            .help("Reveal in Finder")
        }
    }

    private var linkPlanButton: some View {
        Button("Link Plan") { showingLinkSheet = true }
            .help("Link a plan")
    }

    private var mainChatButton: some View {
        Button {
            if let conversation = store.projectDetail?.conversations.first {
                store.selectConversation(id: conversation.id, navigate: false)
                store.floatingChatExpanded = true
            } else {
                store.revealMainChat()
            }
        } label: {
            Label("Project Chat", icon: .chat)
        }
        .buttonStyle(.primary)
        .help("Open the latest conversation associated with this Project")
    }

    private func projectManager(_ project: ProjectSummary) -> some View {
        let state = project.pmState?.lowercased() ?? (project.pmAgentId == nil ? "missing" : "assigned")
        let hasActivePMRun = store.projectDetail?.activity.contains {
            $0.kind == "assistant" && $0.taskId == nil
                && ["queued", "running", "awaiting_input", "awaiting_approval"].contains($0.state)
        } == true
        let displayState = state == "pending" || (state == "initializing" && !hasActivePMRun) ? "assigned" : state
        let needsSetup = project.pmAgentId == nil || state == "failed"
        let action = state == "failed" ? "Retry PM" : "Set Up PM"

        return HStack(spacing: 7) {
            projectManagerIdentity(project)
            StatusBadge(text: displayState, tone: projectManagerTone(displayState))
            projectManagerSetupButton(project, action: action, needed: needsSetup)
        }
    }

    private func projectManagerIdentity(_ project: ProjectSummary) -> some View {
        HStack(spacing: 5) {
            AppIcon(.user, size: 12)
                .foregroundStyle(Theme.textMuted)
            Text(project.pmAgentId ?? "Project Manager")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .lineLimit(1)
        }
    }

    @ViewBuilder
    private func projectManagerSetupButton(_ project: ProjectSummary, action: String, needed: Bool) -> some View {
        if needed {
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

    private func projectManagerTone(_ state: String) -> Tone {
        switch state {
        case "ready": .success
        case "failed": .danger
        case "initializing", "pending": .attention
        default: .neutral
        }
    }

    private var stats: some View {
        Group {
            if compactStats {
                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 0) {
                    ForEach(statItems.indices, id: \.self) { index in
                        let item = statItems[index]
                        stat(item.0, item.1, tint: item.2)
                    }
                }
            } else {
                HStack(spacing: 0) {
                    ForEach(statItems.indices, id: \.self) { index in
                        if index > 0 { Rectangle().fill(Theme.border).frame(width: 1, height: 28) }
                        let item = statItems[index]
                        stat(item.0, item.1, tint: item.2)
                    }
                }
            }
        }
        .card(fill: Theme.surface)
    }

    private var statItems: [(String, Int, Color)] {
        [("Plans", allPlans.count, Theme.text)] + PlanBucket.summarized.map { ($0.title, count($0), $0.tint) }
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

    private var tabBar: some View {
        HStack(spacing: 18) {
            ForEach(ProjectWorkspaceTab.allCases) { tab in
                Button {
                    selectedTab = tab
                } label: {
                    VStack(spacing: 8) {
                        HStack(spacing: 6) {
                            Text(tab.title)
                                .font(.system(size: Theme.secondary, weight: selectedTab == tab ? .semibold : .regular))
                                .foregroundStyle(selectedTab == tab ? Theme.text : Theme.textMuted)
                            if tab == .plans, !allPlans.isEmpty {
                                Text("\(allPlans.count)")
                                    .font(.system(size: Theme.micro))
                                    .foregroundStyle(Theme.textMuted)
                            }
                        }
                        Capsule()
                            .fill(selectedTab == tab ? Theme.accent : .clear)
                            .frame(height: 2)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            Spacer(minLength: 0)
        }
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
    }

    private var overviewPlans: some View {
        let active = allPlans.filter { PlanBucket(state: $0.state) == .running }
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "Plans", count: allPlans.isEmpty ? nil : allPlans.count)
                Spacer()
                Button("View all") { selectedTab = .plans }
                    .buttonStyle(.ghost)
                    .controlSize(.small)
            }
            if active.isEmpty {
                Text("No active plans.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .card(fill: Theme.surface)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(active.prefix(5).enumerated()), id: \.element.id) { index, plan in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        planRow(plan)
                    }
                }
                .card(fill: Theme.surface)
            }
        }
    }

    // MARK: Folders

    private var activity: [ProjectActivity] {
        store.projectDetail?.activity ?? []
    }

    private var filteredActivity: [ProjectActivity] {
        activity.filter { run in
            switch activityFilter {
            case .all:
                return true
            case .active:
                return ["queued", "running", "awaiting_input", "awaiting_approval"].contains(run.state)
                    || (run.executions?.running ?? 0) > 0
            case .failed:
                return run.state == "failed" || (run.executions?.failed ?? 0) > 0
            case .completed:
                return ["completed", "succeeded", "verified"].contains(run.state)
            }
        }
    }

    private var activitySection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                SectionTitle(text: "Activity", count: activity.isEmpty ? nil : activity.count)
                Spacer()
                SegmentedControl(
                    label: "Activity filter",
                    selection: $activityFilter,
                    options: ProjectActivityFilter.allCases,
                    title: \.title
                )
                .controlSize(.small)
            }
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
            } else if filteredActivity.isEmpty {
                Text("No activity matches this filter.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .card(fill: Theme.surface)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(filteredActivity.enumerated()), id: \.element.id) { index, run in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        ActivityRow(
                            run: run,
                            conversation: conversationTitle(run.conversationId),
                            open: { store.openSourceConversation(run.conversationId) },
                            inspect: run.taskId.map { taskID in { store.openTaskActivity(taskID: taskID) } },
                            stop: run.kind == "assistant" && run.taskId == nil && ["queued", "running", "awaiting_input", "awaiting_approval"].contains(run.state)
                                ? { Task { await store.stopProjectRun(run.id, projectID: projectID) } } : nil,
                            stopping: store.projectCommandPending,
                            compactLayout: compactHeader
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
                iconButton(.plus, help: "Add folder") { addFolderWithPicker() }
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
            if compactPlanControls {
                VStack(alignment: .leading, spacing: 8) {
                    SectionTitle(text: "Plans")
                    if !allPlans.isEmpty {
                        HStack(spacing: 8) {
                            MenuPicker(
                                "Filter plans",
                                selection: $filter,
                                options: [nil] + PlanBucket.allCases.map(Optional.some),
                                title: { $0?.title ?? "All" }
                            )
                            .controlSize(.small)
                            TextField("Search", text: $searchQuery)
                                .textFieldStyle(.well)
                                .controlSize(.small)
                                .frame(minWidth: 110, maxWidth: .infinity)
                        }
                    }
                }
            } else {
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
                            .textFieldStyle(.well)
                            .controlSize(.small)
                            .frame(width: 180)
                    }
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
            Group {
                if compactStats {
                    HStack(alignment: .top, spacing: 12) {
                        PlanStatus(state: plan.state)
                        planCopy(plan)
                        Spacer(minLength: 0)
                        planChevron
                    }
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        PlanStatus(state: plan.state)
                            .frame(width: 96, alignment: .leading)
                        planCopy(plan)
                        Spacer(minLength: 12)
                        Meta(text: rowMeta(plan))
                        planChevron
                    }
                }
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

    private func planCopy(_ plan: PlanSummary) -> some View {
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
            if compactStats {
                Meta(text: rowMeta(plan)).lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var planChevron: some View {
        AppIcon(.chevR, size: 12)
            .foregroundStyle(Theme.textMuted)
    }

    private func rowMeta(_ plan: PlanSummary) -> String {
        let version = "v\(plan.planVersion)"
        guard let stamp = plan.updatedAt ?? plan.createdAt else { return version }
        return "\(version) · \(stamp.prefix(16).replacingOccurrences(of: "T", with: " "))"
    }

    private func emptyPlans(_ project: ProjectSummary) -> some View {
        VStack(spacing: 10) {
            AppIcon(.plans, size: 24)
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

    private func iconButton(_ icon: AppIcon.Name, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { AppIcon(icon, size: 16) }
            .buttonStyle(.icon)
            .hoverHint(help)
            .accessibilityLabel(help)
    }

}

private struct ActivityRow: View {
    let run: ProjectActivity
    let conversation: String
    let open: () -> Void
    var inspect: (() -> Void)?
    var stop: (() -> Void)?
    var stopping = false
    var compactLayout = false

    var body: some View {
        Group {
            if compactLayout {
                VStack(alignment: .leading, spacing: 8) {
                    openButton
                    HStack(alignment: .top, spacing: 8) {
                        if let inspect, let executions = run.executions {
                            inspectButton(inspect, executions: executions)
                        }
                        Spacer(minLength: 0)
                        stopButton
                    }
                }
            } else {
                HStack(spacing: 10) {
                    openButton
                    if let inspect, let executions = run.executions {
                        inspectButton(inspect, executions: executions)
                    }
                    stopButton
                }
            }
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 12)
    }

    private var openButton: some View {
        Button(action: open) {
            Group {
                if compactLayout {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(run.title)
                            .font(.system(size: Theme.body))
                            .lineLimit(2)
                        HStack(spacing: 8) {
                            Meta(text: conversation).lineLimit(1)
                            Spacer(minLength: 0)
                            Text(run.state)
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(run.state == "failed" ? Theme.danger : Theme.textMuted)
                        }
                    }
                } else {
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
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Open the conversation for this run")
    }

    private func inspectButton(_ inspect: @escaping () -> Void, executions: ProjectActivityExecutions) -> some View {
        Button(action: inspect) {
            if compactLayout {
                VStack(alignment: .leading, spacing: 3) {
                    Label {
                        Text(executions.total == 1 ? "1 execution" : "\(executions.total) executions")
                    } icon: { AppIcon(.list, size: Theme.micro) }
                    HStack(spacing: 6) {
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
                }
            } else {
                HStack(spacing: 6) {
                    AppIcon(.list, size: 12)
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
            }
        }
        .font(.system(size: Theme.micro, weight: .medium))
        .buttonStyle(.ghost)
        .hoverHint("Inspect this task's executions")
    }

    @ViewBuilder
    private var stopButton: some View {
        if let stop {
            Button("Stop", action: stop)
                .controlSize(.small)
                .disabled(stopping)
                .hoverHint("Stop this Project request after the current step returns")
        }
    }
}

private struct FolderRow: View {
    let folder: ProjectFolder
    let remove: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 10) {
            AppIcon(.folder, size: Theme.secondary)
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
                action(.arrowNE, help: "Reveal in Finder") {
                    NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: folder.path)
                }
                action(.copy, help: "Copy path") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(folder.path, forType: .string)
                }
                action(.x, help: "Remove from project", perform: remove)
            }
            .opacity(hovering ? 1 : 0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }

    private func action(_ icon: AppIcon.Name, help: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            AppIcon(icon, size: 12)
                .foregroundStyle(Theme.textMuted)
        }
        .buttonStyle(.plain)
        .hoverHint(help)
        .accessibilityLabel(help)
    }
}

private enum ProjectWorkspaceTab: String, CaseIterable, Identifiable {
    case overview
    case plans
    case library
    case activity

    var id: String { rawValue }
    var title: String { rawValue.capitalized }
}

private enum ProjectActivityFilter: String, CaseIterable, Identifiable {
    case all
    case active
    case failed
    case completed

    var id: String { rawValue }
    var title: String { rawValue.capitalized }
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
