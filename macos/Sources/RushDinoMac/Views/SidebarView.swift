import RushDinoCore
import SwiftUI

/// Sidebar: search, the desktop chat, workspace sections, Projects, Channels and a pinned Settings row.
struct SidebarView: View {
    @Bindable var store: AppStore
    @State private var pendingDelete: ProjectSummary?

    private var chatSelected: Bool {
        switch store.selection {
        case .workspace(.chat), .conversation: true
        default: false
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    SearchField { store.searchVisible = true }
                        .padding(.bottom, 12)
                    chatRow
                    NavRow(symbol: Destination.workflows.symbol, title: Destination.workflows.title,
                           selected: store.selection == .workspace(.workflows)) {
                        store.loadDestination(.workflows)
                    }
                    SidebarLabel("Workspace")
                    ForEach(Destination.workspaceSections, id: \.self) { destination in
                        NavRow(symbol: destination.symbol, title: destination.title,
                               selected: store.selection == .workspace(destination)) {
                            store.loadDestination(destination)
                        }
                    }
                    SidebarLabel("Projects") {
                        Button { store.showingNewProjectSheet = true } label: {
                            Image(systemName: "plus")
                                .font(.system(size: 11, weight: .medium))
                                .frame(width: 20, height: 20)
                        }
                        .buttonStyle(.icon)
                        .controlSize(.small)
                        .hoverHint("New project")
                        .accessibilityLabel("New project")
                    }
                    projects
                    SidebarLabel("Channels")
                    channels
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 12)
            }
            .scrollIndicators(.never)
            footer
        }
        .padding(.top, RootView.titleBarHeight)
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
            Text("Linked workflows and files on disk are kept.")
        }
    }

    private var chatRow: some View {
        NavRow(selected: chatSelected) {
            store.openMainChat()
        } icon: {
            MascotAvatar(size: 20, animated: false)
                .frame(width: 16, height: 20)
        } title: {
            Text(Mascot.name)
        } trailing: {
            if let count = store.conversationActivityCount[AppStore.defaultDesktopConversationID], count > 0 {
                SidebarBadge(count: count, tone: .live)
                    .accessibilityLabel("\(count) new updates")
            }
        }
    }

    @ViewBuilder private var projects: some View {
        ForEach(store.projects) { project in
            NavRow(selected: store.selection == .project(project.id)) {
                store.openProject(project.id)
            } icon: {
                ProjectTile(name: project.name)
            } title: {
                Text(project.name)
            } trailing: {
                if project.workflowCount > 0 {
                    Text("\(project.workflowCount)")
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                        .accessibilityLabel("\(project.workflowCount) workflows")
                }
            }
            .help(project.path.isEmpty ? project.name : project.path)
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
                .foregroundStyle(Theme.textSubtle)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
        }
    }

    @ViewBuilder private var channels: some View {
        NavRow(selected: store.selection == .telegramChannel) {
            store.openTelegramChannel()
        } icon: {
            TelegramLogo().frame(width: 16, height: 16)
        } title: {
            Text("Telegram")
        } trailing: {
            EmptyView()
        }
        .help("Manage Telegram connection and accounts")
        ForEach(store.conversations.filter { $0.source == "telegram" }) { conversation in
            NavRow(selected: store.selection == .telegramConversation(conversation.id), height: 28) {
                store.selectTelegramConversation(id: conversation.id)
            } icon: {
                Color.clear.frame(width: 16, height: 1)
            } title: {
                Text(conversation.displayTitle).font(.system(size: 12.5))
            } trailing: {
                if let count = store.conversationActivityCount[conversation.id], count > 0 {
                    Text(count > 99 ? "99+" : String(count))
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.accentText)
                        .accessibilityLabel("\(count) new updates")
                }
            }
            .contextMenu {
                Button("Manage Telegram connection") {
                    store.openTelegramChannel()
                }
            }
        }
    }

    /// Pinned Settings row with the server connection state.
    private var footer: some View {
        let live = store.booted && store.error == nil
        return NavRow(symbol: "slider.horizontal.3", title: "Settings", selected: store.selection == .settings) {
            store.openSettings()
        } trailing: {
            HStack(spacing: 6) {
                Circle().fill(live ? Tone.success.mark : Theme.textSubtle).frame(width: 6, height: 6)
                Text(live ? "Connected" : "Starting")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            .accessibilityElement(children: .combine)
        }
        .help("Settings (⌘,)")
        .padding(.horizontal, 10)
        .padding(.vertical, 10)
    }
}

/// Search entry at the top of the sidebar; opens the search overlay.
private struct SearchField: View {
    let open: () -> Void
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: open) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                Text("Search")
                    .font(.system(size: Theme.secondary))
                Spacer(minLength: 4)
                Text("⌘K")
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textSubtle)
            }
            .foregroundStyle(Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(hovering ? Theme.hover : Theme.surface.opacity(0.6), in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md).strokeBorder(Theme.border))
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.md))
        }
        .buttonStyle(.plain)
        .focused($focused)
        .focusRing(focused, radius: Theme.Radius.md)
        .onHover { hovering = $0 }
        .accessibilityLabel("Search")
        .help("Search (⌘K)")
    }
}

/// Small group heading in the sidebar, with an optional trailing control.
struct SidebarLabel<Trailing: View>: View {
    let title: String
    @ViewBuilder var trailing: Trailing

    init(_ title: String, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.trailing = trailing()
    }

    var body: some View {
        HStack {
            Text(title)
            Spacer(minLength: 0)
            trailing
        }
        .font(.system(size: Theme.secondary, weight: .semibold))
        .foregroundStyle(Theme.textMuted)
        .padding(.leading, 10)
        .padding(.top, 24)
        .padding(.bottom, 4)
        .padding(.trailing, 2)
        .accessibilityAddTraits(.isHeader)
    }
}

extension SidebarLabel where Trailing == EmptyView {
    init(_ title: String) {
        self.init(title) { EmptyView() }
    }
}

private struct SidebarBadge: View {
    let count: Int
    let tone: Tone

    var body: some View {
        Text(count > 99 ? "99+" : String(count))
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 5)
            .frame(minWidth: 18, minHeight: 16)
            .background(tone.surface, in: Capsule())
    }
}

private struct ProjectTile: View {
    let name: String

    var body: some View {
        Text(monogram)
            .font(.system(size: 10, weight: .semibold))
            .foregroundStyle(Theme.textMuted)
            .frame(width: 18, height: 18)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.xs))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.xs).strokeBorder(Theme.border))
    }

    private var monogram: String {
        name.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "#"
    }
}

/// Sidebar row: a `selection` tint when selected, a `hover` tint under the pointer.
struct SidebarRow<Content: View>: View {
    let selected: Bool
    var height: CGFloat = 32
    let action: () -> Void
    @ViewBuilder let label: Content
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: action) {
            label
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 10)
                .frame(height: height)
                .contentShape(Rectangle())
                .foregroundStyle(selected ? Theme.text : Theme.textMuted)
                .background(
                    selected ? Theme.selection : hovering ? Theme.hover : .clear,
                    in: RoundedRectangle(cornerRadius: Theme.Radius.sm)
                )
        }
        .buttonStyle(.plain)
        .focused($focused)
        .focusRing(focused, radius: Theme.Radius.sm)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// Navigation row: an icon, a title and an optional trailing view.
struct NavRow<Icon: View, Title: View, Trailing: View>: View {
    let selected: Bool
    var height: CGFloat = 32
    let action: () -> Void
    @ViewBuilder let icon: Icon
    @ViewBuilder let title: Title
    @ViewBuilder let trailing: Trailing

    var body: some View {
        SidebarRow(selected: selected, height: height, action: action) {
            HStack(spacing: 10) {
                icon
                title
                    .font(.system(size: Theme.secondary, weight: selected ? .semibold : .regular))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
                trailing
            }
        }
    }
}

extension NavRow where Icon == SymbolIcon, Title == Text {
    init(
        symbol: String, title: String, selected: Bool, action: @escaping () -> Void,
        @ViewBuilder trailing: () -> Trailing
    ) {
        self.init(
            selected: selected, action: action,
            icon: { SymbolIcon(name: symbol, selected: selected) }, title: { Text(title) }, trailing: trailing
        )
    }
}

extension NavRow where Icon == SymbolIcon, Title == Text, Trailing == EmptyView {
    init(symbol: String, title: String, selected: Bool, action: @escaping () -> Void) {
        self.init(symbol: symbol, title: title, selected: selected, action: action) { EmptyView() }
    }
}

struct SymbolIcon: View {
    let name: String
    var selected = false

    var body: some View {
        Image(systemName: name)
            .font(.system(size: 13))
            .foregroundStyle(selected ? Theme.text : Theme.icon)
            .frame(width: 16)
    }
}
