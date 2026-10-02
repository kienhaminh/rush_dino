import RushDinoCore
import SwiftUI

/// Workspace navigation and pinned Settings.
struct SidebarView: View {
    @Bindable var store: AppStore
    @State private var projectsExpanded = true
    @State private var pendingDelete: ProjectSummary?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Spacer()
                TitleBarHosted(content: SidebarToggle(store: store))
                    .frame(width: 26, height: 26)
                    .padding(.trailing, 4)
            }
            .frame(height: 56)
            Button { store.searchVisible = true } label: {
                HStack(spacing: 8) {
                    AppIcon(.search, size: 14)
                    Text("Search")
                    Spacer()
                    Text("⌘K").font(.system(size: 11))
                }
                .font(.system(size: 13))
                .foregroundStyle(Theme.textSubtle)
                .padding(.horizontal, 10)
                .frame(height: 30)
                .background(Theme.surface.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 0.5) }
            }
            .buttonStyle(.plain)
            .padding(.bottom, 10)
            ScrollView {
                VStack(spacing: 0) {
                    SidebarRow(selected: !store.hasWorkspaceSelection && !store.isShowingSettings) {
                        store.openMainChat()
                    } label: {
                        HStack {
                            sidebarLabel("Chat", icon: .chat, selected: !store.hasWorkspaceSelection)
                            Spacer()
                            if store.decisionCount > 0 {
                                Text("\(store.decisionCount)")
                                    .font(.system(size: 11, weight: .semibold))
                                    .padding(.horizontal, 6).padding(.vertical, 2)
                                    .background(Theme.attentionSurface, in: Capsule())
                                    .foregroundStyle(Theme.attention)
                            }
                        }
                    }
                    destinationRow(.plans)
                    sectionLabel("Workspace")
                    ForEach(Destination.sections.filter { $0 != .plans }, id: \.self) { destination in
                        destinationRow(destination)
                    }
                    HStack {
                        Button {
                            withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.15)) {
                                projectsExpanded.toggle()
                            }
                        } label: {
                            Text("Projects")
                        }.buttonStyle(.plain)
                            .accessibilityValue(projectsExpanded ? "Expanded" : "Collapsed")
                        Spacer()
                        Button { store.showingNewProjectSheet = true } label: {
                            AppIcon(.plus, size: 13).frame(width: 20, height: 20)
                        }.buttonStyle(.plain).help("New project").accessibilityLabel("New project")
                    }
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.horizontal, 10).padding(.top, 18).padding(.bottom, 4)
                    if projectsExpanded {
                        ForEach(store.projects) { project in
                            SidebarRow(selected: store.selection == .project(project.id)) {
                                store.openProject(project.id)
                            } label: { ProjectRow(project: project) }
                            .contextMenu {
                                Button("Open Project") { store.openProject(project.id) }
                                if !project.path.isEmpty {
                                    Button("Reveal in Finder") {
                                        NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: project.path)
                                    }
                                }
                                Divider()
                                Button("Delete Project…", role: .destructive) { pendingDelete = project }
                            }
                        }
                        if store.projects.isEmpty {
                            Text("No projects yet")
                                .font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
                                .frame(maxWidth: .infinity, alignment: .leading).padding(10)
                        }
                    }
                    if showsTelegram {
                        sectionLabel("Channels")
                        SidebarRow(selected: store.selection == .telegramChannel) {
                            store.openTelegramChannel()
                        } label: { Label("Telegram", icon: .telegram) }
                    }
                    ForEach(store.conversations.filter { $0.source == "telegram" }) { conversation in
                        SidebarRow(selected: store.selection == .telegramConversation(conversation.id)) {
                            store.selectTelegramConversation(id: conversation.id)
                        } label: {
                            HStack {
                                Label(conversation.displayTitle, icon: .chat).lineLimit(1)
                                Spacer(minLength: 4)
                                if let count = store.conversationActivityCount[conversation.id], count > 0 {
                                    Text("\(count)").font(.system(size: 11)).foregroundStyle(Theme.accentText)
                                }
                            }.padding(.leading, 10)
                        }
                    }
                }
            }
            .scrollIndicators(.hidden)
            footer.padding(.top, 10)
        }
        .padding(.horizontal, 10)
        .padding(.bottom, 12)
        .background(Theme.chrome)
        .confirmationDialog(
            "Delete \(pendingDelete?.name ?? "this project")?",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingDelete
        ) { project in
            Button("Delete Project", role: .destructive) {
                Task { await store.deleteProject(project.id) }
            }
        } message: { _ in
            Text("Linked plans and files on disk are kept.")
        }
    }

    private func destinationRow(_ destination: Destination) -> some View {
        SidebarRow(selected: store.selection == .workspace(destination)) {
            store.loadDestination(destination)
        } label: {
            sidebarLabel(destination == .agents ? "Agents" : destination.title,
                         icon: navigationIcon(destination), selected: store.selection == .workspace(destination))
        }
    }

    private var showsTelegram: Bool {
        store.settings?.config?["telegram"]?["enabled"]?.boolValue != false
            || store.conversations.contains { $0.source == "telegram" }
            || store.selection == .telegramChannel
    }

    private func sidebarLabel(_ title: String, icon: AppIcon.Name, selected: Bool = false) -> some View {
        HStack(spacing: 10) {
            AppIcon(icon, size: 15).foregroundStyle(selected ? Theme.text : Theme.icon)
            Text(title)
        }
    }

    private func navigationIcon(_ destination: Destination) -> AppIcon.Name {
        switch destination {
        case .plans: .plans
        case .automations: .auto
        case .agents: .agents
        case .brain: .brain
        case .metrics: .metrics
        case .experiments: .exp
        case .machine: .machine
        default: .chat
        }
    }

    private func sectionLabel(_ title: String) -> some View {
        Text(title).font(.system(size: 11.5, weight: .medium)).foregroundStyle(Theme.textSubtle)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.top, 20).padding(.bottom, 4)
    }

    private var footer: some View {
        SidebarRow(selected: store.isShowingSettings) { store.openSettings() } label: {
            HStack(spacing: 8) {
                sidebarLabel("Settings", icon: .settings)
                Spacer(minLength: 0)
                Circle().fill(store.booted ? Theme.statusDot : Theme.textSubtle).frame(width: 6, height: 6)
                Text(store.booted ? "Connected" : "Offline")
                    .font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            }
        }.help("Settings (⌘,)")
    }

}

private struct ProjectRow: View {
    let project: ProjectSummary

    var body: some View {
        Label {
            HStack(spacing: 6) {
                Text(project.name)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
                if project.planCount > 0 {
                    Text("\(project.planCount)")
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                        .accessibilityLabel("\(project.planCount) plans")
                }
            }
        } icon: {
            Text(monogram)
                .font(.system(size: Theme.micro, weight: .bold, design: .rounded))
                .foregroundStyle(Theme.textMuted)
                .frame(width: 18, height: 18)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).strokeBorder(Theme.border))
        }
        .help(project.path.isEmpty ? project.name : project.path)
    }

    private var monogram: String {
        project.name.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "#"
    }
}

/// Compact workspace navigation row.
struct SidebarRow<Content: View>: View {
    let selected: Bool
    var height: CGFloat = 30
    let action: () -> Void
    @ViewBuilder let label: Content
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            label
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8)
                .frame(height: height)
                .contentShape(Rectangle())
                .font(.system(size: 13, weight: selected ? .medium : .regular))
                .foregroundStyle(selected ? Theme.text : Theme.textMuted)
                .background(
                    selected ? Theme.sidebarSelection : hovering ? Theme.fill : .clear,
                    in: RoundedRectangle(cornerRadius: 8)
                )
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
        .listRowInsets(EdgeInsets(top: 1, leading: 0, bottom: 1, trailing: 0))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }
}
