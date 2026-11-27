import RushDinoCore
import SwiftUI

/// Home's side list: Dino, the Main bot, then the team. Choosing a teammate opens its page; the
/// header holds Search, New Chat and the side-list toggle.
struct SidebarView: View {
    @Bindable var store: AppStore

    private var chatSelected: Bool { store.showsChat }

    private var updates: Int {
        store.conversationActivityCount[AppStore.defaultDesktopConversationID] ?? 0
    }

    private var team: [AgentSummary] {
        store.agents.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    dino
                        .padding(.bottom, 14)
                    SidebarLabel("Team", count: store.agents.isEmpty ? nil : store.agents.count) {
                        Button { store.openTeam() } label: {
                            Image(systemName: "square.grid.2x2").font(.system(size: 12))
                        }
                        .buttonStyle(.icon)
                        .controlSize(.small)
                        .hoverHint("Open team")
                        .accessibilityLabel("Open team")
                    }
                    if team.isEmpty {
                        NavRow(symbol: "person.2", title: "Your team", selected: store.selection == .workspace(.agents)) {
                            store.openTeam()
                        }
                    }
                    ForEach(team) { agent in
                        TeammateRow(
                            agent: agent,
                            selected: store.selection == .workspace(.agents) && store.agentMemberOpen && store.selectedAgentID == agent.id
                        ) {
                            store.openAgent(agent.id)
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
            }
            .scrollIndicators(.never)
        }
        .background(Theme.canvas)
        .task { if store.agents.isEmpty, store.api != nil { await store.loadAgents() } }
    }

    /// Clear on the left for the traffic lights; tools on the right.
    private var header: some View {
        HStack(spacing: 2) {
            Spacer(minLength: 0)
            TitleBarHosted(content: HStack(spacing: 2) {
                SearchToggle(store: store)
                Button {
                    if !store.showsChat { store.openMainChat() }
                    if store.canStartNewChat { store.confirmingNewChat = true }
                } label: {
                    Image(systemName: "plus").font(.system(size: 14))
                }
                .buttonStyle(WindowNavigationButtonStyle())
                .help("New Chat (⌘N)")
                .accessibilityLabel("New chat")
                SidebarToggle(store: store)
            })
            .fixedSize()
        }
        .padding(.horizontal, 10)
        .frame(height: RootView.headerHeight)
    }

    private var dino: some View {
        Button { store.openMainChat() } label: {
            VStack(spacing: 6) {
                MascotAvatar(size: 56, animated: false)
                    .frame(width: 56, height: 56)
                HStack(spacing: 6) {
                    Text(Mascot.name).font(.ui(Theme.headline, .medium))
                    if updates > 0 {
                        SidebarBadge(count: updates, tone: .live)
                            .accessibilityLabel("\(updates) new updates")
                    }
                }
                Text("Main")
                    .font(.ui(Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.md))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(updates > 0 ? "\(Mascot.name), \(updates) new updates" : Mascot.name)
        .accessibilityAddTraits(chatSelected ? .isSelected : [])
    }
}

/// A teammate in Home's side list: avatar, name and what it does.
private struct TeammateRow: View {
    let agent: AgentSummary
    let selected: Bool
    let action: () -> Void

    var body: some View {
        SidebarRow(selected: selected, height: 54, action: action) {
            HStack(spacing: 10) {
                AgentAvatar(id: agent.id, name: agent.name, size: 32)
                    .overlay(alignment: .bottomTrailing) {
                        if agent.health.autoPaused {
                            Circle().fill(Theme.attentionFill).frame(width: 8, height: 8)
                                .overlay(Circle().strokeBorder(Theme.canvas, lineWidth: 1.5))
                        }
                    }
                VStack(alignment: .leading, spacing: 1) {
                    Text(agent.name)
                        .font(.ui(Theme.body, .medium))
                        .foregroundStyle(Theme.text)
                    Text(agent.health.autoPaused ? "Paused" : agent.description)
                        .font(.ui(Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .lineLimit(1)
            }
        }
        .accessibilityLabel(agent.health.autoPaused ? "\(agent.name), paused" : agent.name)
    }
}

/// Small group heading in a side list, with an optional count and trailing control.
struct SidebarLabel<Trailing: View>: View {
    let title: String
    var count: Int?
    @ViewBuilder var trailing: Trailing

    init(_ title: String, count: Int? = nil, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.count = count
        self.trailing = trailing()
    }

    var body: some View {
        HStack(spacing: 6) {
            Text(title)
            if let count {
                Text(count, format: .number).monospacedDigit()
            }
            Spacer(minLength: 0)
            trailing
        }
        .font(.ui(Theme.secondary))
        .foregroundStyle(Theme.textSubtle)
        .frame(height: 24)
        .padding(.leading, 8)
        .padding(.top, 12)
        .padding(.bottom, 2)
        .padding(.trailing, 2)
        .accessibilityAddTraits(.isHeader)
    }
}

extension SidebarLabel where Trailing == EmptyView {
    init(_ title: String, count: Int? = nil) {
        self.init(title, count: count) { EmptyView() }
    }
}

private struct SidebarBadge: View {
    let count: Int
    let tone: Tone

    var body: some View {
        Text(count > 99 ? "99+" : String(count))
            .font(.ui(11, .semibold))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 5)
            .frame(minWidth: 18, minHeight: 16)
            .background(tone.surface, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// Side-list row: a `selection` face when selected, a `hover` tint under the pointer.
struct SidebarRow<Content: View>: View {
    let selected: Bool
    var height: CGFloat = 34
    let action: () -> Void
    @ViewBuilder let label: Content
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: action) {
            label
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8)
                .frame(height: height)
                .contentShape(Rectangle())
                .foregroundStyle(selected ? Theme.text : Theme.textMuted)
                .background(
                    selected ? Theme.selection : hovering ? Theme.hover : .clear,
                    in: RoundedRectangle(cornerRadius: Theme.Radius.md)
                )
        }
        .buttonStyle(.plain)
        .focused($focused)
        .focusRing(focused, radius: Theme.Radius.md)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// Navigation row: an icon, a title and an optional trailing view.
struct NavRow<Icon: View, Title: View, Trailing: View>: View {
    let selected: Bool
    var height: CGFloat = 34
    let action: () -> Void
    @ViewBuilder let icon: Icon
    @ViewBuilder let title: Title
    @ViewBuilder let trailing: Trailing

    var body: some View {
        SidebarRow(selected: selected, height: height, action: action) {
            HStack(spacing: 10) {
                icon
                title
                    .font(.ui(Theme.body))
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
            .font(.system(size: 14))
            .foregroundStyle(selected ? Theme.text : Theme.icon)
            .frame(width: 18)
    }
}
