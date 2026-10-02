import SwiftUI

/// Full-width workspace page and its compact header.
struct MainAgentChatPanel<Content: View>: View {
    @Bindable var store: AppStore
    @Binding var brainSection: BrainSection
    var floatingChat = false
    @ViewBuilder let content: Content
    @State private var compactHeader = false

    var body: some View {
        PagePanel(bottomInset: floatingChat && store.preferences.floatingChatEnabled ? 76 : 0) {
            HStack {
                Text(title).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                if store.selection == .workspace(.brain) && !compactHeader {
                    SegmentedControl("Brain section", selection: $brainSection, title: \.rawValue)
                        .frame(maxWidth: 320)
                }
                Spacer()
                if floatingChat {
                    TitleBarHosted(content: AutonomyHeaderControls(store: store)).fixedSize()
                }

            }
            .padding(.leading, floatingChat && !store.sidebarVisible ? 172 : 16)
            .padding(.trailing, 14)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.surface)

            if store.selection == .workspace(.brain) && compactHeader {
                SegmentedControl("Brain section", selection: $brainSection, title: \.rawValue)
                    .frame(maxWidth: 300)
                    .padding(.vertical, 8)
            }
        } content: {
            content
        }
        .background(Theme.surface)
        .onGeometryChange(for: Bool.self) { $0.size.width < 760 } action: { compactHeader = $0 }
    }

    private var title: String {
        switch store.selection {
        case .workspace(let destination): destination == .agents ? "Agents" : destination.title
        case .project(let id): store.projects.first { $0.id == id }?.name ?? "Project"
        case .telegramChannel: "Telegram"
        case .telegramConversation(let id): store.conversations.first { $0.id == id }?.displayTitle ?? "Telegram conversation"
        default: "Workspace"
        }
    }
}

/// Title-bar toggle for the existing right panel.
struct MainAgentChatToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.toggleRightSidebar()
        } label: {
            AppIcon(.panelR)
                .foregroundStyle(Theme.text)
                .frame(width: 28, height: 28)
                .background(store.decisionsVisible ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 7))
                .overlay(alignment: .topTrailing) {
                    if store.decisionCount > 0 {
                        Text("\(store.decisionCount)")
                            .font(.system(size: 9.5, weight: .bold))
                            .foregroundStyle(Theme.attention)
                            .frame(minWidth: 14, minHeight: 14)
                            .background(Theme.attentionSurface, in: Capsule())
                            .offset(y: -1)
                    }
                }
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Toggle right sidebar")
        .help("Toggle Right Sidebar (⌥⌘0)")
    }
}
