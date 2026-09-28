import RushDinoCore
import SwiftUI

/// Sidebar: the desktop chat, workspace sections, and a pinned Settings row.
struct SidebarView: View {
    @Bindable var store: AppStore
    @State private var projectsExpanded = true
    @State private var pendingDelete: ProjectSummary?

    private var chatSelected: Bool {
        switch store.selection {
        case .workspace(.chat), .conversation: true
        default: false
        }
    }

    var body: some View {
        List {
            Section {
                SidebarRow(selected: chatSelected) {
                    store.selectConversation(id: AppStore.defaultDesktopConversationID)
                } label: {
                    Label {
                        HStack {
                            Text(Destination.chat.title)
                            Spacer(minLength: 4)
                            if let count = store.conversationActivityCount[AppStore.defaultDesktopConversationID],
                               count > 0 {
                                Text(count > 99 ? "99+" : String(count))
                                    .font(.caption2.weight(.semibold))
                                    .foregroundStyle(Theme.onAccent)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(Theme.accent, in: Capsule())
                                    .accessibilityLabel("\(count) new updates")
                            }
                        }
                    } icon: {
                        Image(systemName: Destination.chat.symbol)
                    }
                }
                ForEach(Destination.sections, id: \.self) { destination in
                    SidebarRow(selected: store.selection == .workspace(destination)) {
                        store.loadDestination(destination)
                    } label: {
                        Label(destination.title, systemImage: destination.symbol)
                    }
                }
            }

            Section("Channels") {
                let telegram = store.conversations.filter { $0.source == "telegram" }
                if telegram.isEmpty {
                    VStack(alignment: .leading, spacing: 5) {
                        Text("No Telegram conversations")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                        Button("Configure Telegram in Settings") { store.openSettings() }
                            .buttonStyle(.textLink)
                            .font(.system(size: Theme.micro))
                    }
                    .padding(.horizontal, 8)
                    .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
                    .listRowInsets(EdgeInsets(top: 1, leading: 0, bottom: 1, trailing: 0))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                } else {
                    ForEach(telegram) { conversation in
                        SidebarRow(selected: store.selection == .telegramConversation(conversation.id)) {
                            store.selectTelegramConversation(id: conversation.id)
                        } label: {
                            Label {
                                HStack {
                                    Text(conversation.displayTitle).lineLimit(1)
                                    Spacer(minLength: 4)
                                    if let count = store.conversationActivityCount[conversation.id], count > 0 {
                                        Text(count > 99 ? "99+" : String(count))
                                            .font(.caption2.weight(.semibold))
                                            .foregroundStyle(Theme.onAccent)
                                            .padding(.horizontal, 6)
                                            .padding(.vertical, 2)
                                            .background(Theme.accent, in: Capsule())
                                            .accessibilityLabel("\(count) new updates")
                                    }
                                }
                            } icon: {
                                Image(systemName: "paperplane")
                            }
                        }
                    }
                }
            }

            Section {
                if projectsExpanded {
                    ForEach(store.projects) { project in
                        SidebarRow(selected: store.selection == .project(project.id), height: 34) {
                            store.openProject(project.id)
                        } label: {
                            ProjectRow(project: project)
                        }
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
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                            .padding(.horizontal, 8)
                            .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
                            .listRowInsets(EdgeInsets(top: 1, leading: 0, bottom: 1, trailing: 0))
                            .listRowBackground(Color.clear)
                            .listRowSeparator(.hidden)
                    }
                }
            } header: {
                HStack(spacing: 6) {
                    Button {
                        withAnimation(.easeInOut(duration: 0.15)) { projectsExpanded.toggle() }
                    } label: {
                        HStack(spacing: 5) {
                            Text("Projects")
                                .font(.system(size: Theme.secondary, weight: .semibold))
                                .foregroundStyle(Theme.text)
                            Image(systemName: "chevron.right")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundStyle(Theme.textMuted)
                                .rotationEffect(.degrees(projectsExpanded ? 90 : 0))
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(projectsExpanded ? "Collapse Projects" : "Expand Projects")
                    Spacer()
                    Button {
                        store.showingNewProjectSheet = true
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .frame(width: 22, height: 22)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(Theme.textMuted)
                    .hoverHint("New project")
                }
                .padding(.top, 14)
                .padding(.bottom, 4)
                .padding(.trailing, 6)
            }
        }
        .listStyle(.sidebar)
        // Flat panel color instead of the system's translucent sidebar material.
        .scrollContentBackground(.hidden)
        .background(Theme.surface)
        .safeAreaInset(edge: .top, spacing: 0) {
            Color.clear.frame(height: RootView.titleBarHeight)
        }
        .safeAreaInset(edge: .bottom) { footer }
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

    /// Pinned Settings row, styled like a list row and highlighted while open.
    private var footer: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Theme.border).frame(height: 1)
            SidebarRow(selected: store.selection == .settings) {
                store.openSettings()
            } label: {
                Label("Settings", systemImage: "gearshape")
            }
            .help("Settings (⌘,)")
            .padding(.horizontal, 10)
                .padding(.vertical, 8)
        }
        .background(Theme.surface)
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
                .frame(width: 22, height: 22)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).strokeBorder(Theme.border))
        }
        .help(project.path.isEmpty ? project.name : project.path)
    }

    private var monogram: String {
        project.name.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "#"
    }
}

/// Sidebar-style row: tinted accent when selected, `fill` on hover.
struct SidebarRow<Content: View>: View {
    let selected: Bool
    var height: CGFloat = 28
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
                .foregroundStyle(selected ? Theme.accentText : Theme.text)
                .background(
                    selected ? Theme.accentSurface : hovering ? Theme.fill : .clear,
                    in: RoundedRectangle(cornerRadius: Theme.Radius.sm)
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
