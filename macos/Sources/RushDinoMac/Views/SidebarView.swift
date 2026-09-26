import RushDinoCore
import SwiftUI

/// Sidebar: the desktop chat, workspace sections, and a pinned Settings row.
struct SidebarView: View {
    @Bindable var store: AppStore
    @State private var projectsExpanded = true
    @State private var pendingDelete: ProjectSummary?

    private static let chatTag = Selection.conversation(AppStore.defaultDesktopConversationID)

    private var selection: Binding<Selection?> {
        Binding(
            get: {
                switch store.selection {
                case .workspace(.chat), .conversation: Self.chatTag
                default: store.selection
                }
            },
            set: { newValue in
                switch newValue {
                case .workspace(let destination): store.loadDestination(destination)
                case .conversation: store.selectConversation(id: AppStore.defaultDesktopConversationID)
                case .project(let id): store.openProject(id)
                case .settings: store.openSettings()
                case nil: break
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Section {
                Label {
                    HStack {
                        Text(Destination.chat.title)
                        Spacer(minLength: 4)
                        if let count = store.conversationActivityCount[AppStore.defaultDesktopConversationID],
                           count > 0 {
                            Text(count > 99 ? "99+" : String(count))
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(Theme.panel)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Theme.moss, in: Capsule())
                                .accessibilityLabel("\(count) new updates")
                        }
                    }
                } icon: {
                    Image(systemName: Destination.chat.symbol)
                }
                .tag(Self.chatTag)
                ForEach(Destination.sections, id: \.self) { destination in
                    Label(destination.title, systemImage: destination.symbol)
                        .tag(Selection.workspace(destination))
                }
            }

            Section {
                if projectsExpanded {
                    ForEach(store.projects) { project in
                        ProjectRow(project: project)
                            .padding(.vertical, 3)
                            .tag(Selection.project(project.id))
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
                        Button {
                            store.showingNewProjectSheet = true
                        } label: {
                            Label("New Project", systemImage: "plus")
                                .foregroundStyle(Theme.ash)
                        }
                        .buttonStyle(.plain)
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
                                .foregroundStyle(Theme.bone)
                            Image(systemName: "chevron.right")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundStyle(Theme.ash)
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
                    .foregroundStyle(Theme.ash)
                    .help("New Project")
                }
                .padding(.top, 14)
                .padding(.bottom, 4)
                .padding(.trailing, 6)
            }
        }
        .listStyle(.sidebar)
        // Flat panel color instead of the system's translucent sidebar material.
        .scrollContentBackground(.hidden)
        .background(Theme.panel)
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
            Text("Linked workflows and files on disk are kept.")
        }
    }

    /// Pinned Settings row, styled like a list row and highlighted while open.
    private var footer: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Theme.ridge).frame(height: 1)
            SettingsRow(selected: store.selection == .settings) { store.openSettings() }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
        }
        .background(Theme.panel)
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
                if project.workflowCount > 0 {
                    Text("\(project.workflowCount)")
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.ash)
                        .accessibilityLabel("\(project.workflowCount) workflows")
                }
            }
        } icon: {
            Text(monogram)
                .font(.system(size: Theme.micro, weight: .bold, design: .rounded))
                .foregroundStyle(tint)
                .frame(width: 22, height: 22)
                .background(tint.opacity(0.18), in: RoundedRectangle(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(tint.opacity(0.35)))
        }
        .help(project.path.isEmpty ? project.name : project.path)
    }

    private var monogram: String {
        project.name.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "#"
    }

    private var tint: Color {
        let palette = [Theme.moss, Theme.amber, Theme.brick, Color(hex: 0x7FA7C9), Color(hex: 0xB48EC4)]
        let hash = project.id.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xFFFF }
        return palette[hash % palette.count]
    }
}

private struct SettingsRow: View {
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Label("Settings", systemImage: "gearshape")
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8)
                .frame(height: 28)
                .contentShape(Rectangle())
                .background(
                    selected ? Theme.ridge : hovering ? Theme.muted : .clear,
                    in: RoundedRectangle(cornerRadius: 6)
                )
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .help("Settings (⌘,)")
    }
}
