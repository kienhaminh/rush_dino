import AppKit
import RushDinoCore
import SwiftUI

/// Top-level window content: a flush sidebar (not the floating glass
/// split-view column) beside the detail area, with an error banner.
///
/// Sidebar width follows the macOS HIG source-list range: 240pt by default,
/// resizable between 200 and 320pt.
struct RootView: View {
    @Bindable var store: AppStore
    @State private var sidebarWidth: CGFloat = 240
    @GestureState private var dragStartWidth: CGFloat?

    private static let widthRange: ClosedRange<CGFloat> = 200...320
    /// Height of the title-bar band; traffic lights sit inside it.
    static let titleBarHeight: CGFloat = 52
    /// Leading space the traffic lights and the toolbar sidebar toggle occupy
    /// when the sidebar is hidden.
    private static let collapsedTitleInset: CGFloat = 134

    var body: some View {
        HStack(spacing: 0) {
            if store.sidebarVisible {
                SidebarView(store: store)
                    .frame(width: sidebarWidth)
                    .background(Theme.panel)
                    .overlay(alignment: .trailing) { resizeHandle }
                    .transition(.move(edge: .leading))
            }
            VStack(spacing: 0) {
                header
                if let error = store.error {
                    ErrorBanner(message: error) { store.dismissError() }
                }
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .background(Theme.ink)
            if store.showsChat && store.decisionsVisible {
                DecisionsPanel(store: store)
                    .transition(.move(edge: .trailing))
            } else if store.showsAgents && store.agentChatVisible {
                MainAgentChatPanel(store: store)
                    .transition(.move(edge: .trailing))
            }
        }
        .ignoresSafeArea()
        .background(WindowConfigurator())
        // An empty unified toolbar gives the 52pt title band (traffic lights
        // centered); its material is hidden so the content shows through.
        .toolbar {
            placeholderToolbarItem
            // A real toolbar item, not a header button: clicks in the title
            // band outside toolbar items start a window drag instead.
            if !store.sidebarVisible {
                ToolbarItem(placement: .navigation) { SidebarToggle(store: store) }
                    .sharedBackgroundVisibility(.hidden)
            }
            if store.showsChat {
                ToolbarItem(placement: .primaryAction) { DecisionsToggle(store: store) }
                    .sharedBackgroundVisibility(.hidden)
            } else if store.showsAgents {
                ToolbarItem(placement: .primaryAction) { MainAgentChatToggle(store: store) }
                    .sharedBackgroundVisibility(.hidden)
            }
        }
        .confirmationDialog("Start a new chat?", isPresented: $store.confirmingNewChat) {
            Button("Start New Chat", role: .destructive) { store.startNewChat() }
        } message: {
            Text("This clears the current conversation and its run history. It cannot be undone.")
        }
        // The header draws its own title; the window title would render
        // underneath it once the sidebar is hidden.
        .toolbar(removing: .title)
        .toolbarBackground(.hidden, for: .windowToolbar)
        .tint(Theme.moss)
        .foregroundStyle(Theme.bone)
        .environment(\.openURL, OpenURLAction { url in
            if let link = WorkflowLink(url: url) {
                store.openWorkflow(link.workId)
                return .handled
            }
            return .systemAction
        })
        .animation(.easeInOut(duration: 0.2), value: store.sidebarVisible)
        .animation(.easeInOut(duration: 0.2), value: store.decisionsVisible)
        .animation(.easeInOut(duration: 0.2), value: store.agentChatVisible)
        .enableHotReload()
    }

    /// Invisible item that keeps the unified toolbar (and its 52pt band) alive.
    private var placeholderToolbarItem: some ToolbarContent {
        ToolbarItem(placement: .principal) { Color.clear.frame(width: 1, height: 1) }
            .sharedBackgroundVisibility(.hidden)
    }

    private var header: some View {
        HStack(spacing: 10) {
            Text(store.detailTitle)
                .font(.system(size: 13, weight: .semibold))
                .lineLimit(1)
            Spacer()
        }
        .padding(.leading, store.sidebarVisible ? 20 : Self.collapsedTitleInset)
        .frame(height: Self.titleBarHeight)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.ridge).frame(height: 1) }
    }

    /// 1pt ridge line with a wider invisible grab area for resizing.
    private var resizeHandle: some View {
        Rectangle()
            .fill(Theme.ridge)
            .frame(width: 1)
            .frame(maxHeight: .infinity)
            .overlay {
                Color.clear
                    .frame(width: 8)
                    .contentShape(Rectangle())
                    .onHover { inside in
                        if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
                    }
                    .gesture(
                        DragGesture(minimumDistance: 1, coordinateSpace: .global)
                            .updating($dragStartWidth) { _, start, _ in
                                if start == nil { start = sidebarWidth }
                            }
                            .onChanged { value in
                                let start = dragStartWidth ?? sidebarWidth
                                sidebarWidth = min(max(start + value.translation.width, Self.widthRange.lowerBound),
                                                   Self.widthRange.upperBound)
                            }
                    )
            }
    }

    @ViewBuilder private var detail: some View {
        switch store.selection {
        case .settings:
            SettingsView(store: store)
        case .conversation:
            ChatView(store: store)
        case .workspace(.search):
            SearchView(store: store)
        case .workspace(.workflows):
            WorkflowsView(store: store)
        case .workspace(.agents):
            AgentsView(store: store)
        case .workspace(let destination) where destination.apiPath != nil:
            ResourceListView(destination: destination, value: store.resources[destination])
        default:
            ChatView(store: store)
        }
    }
}

struct SidebarToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.sidebarVisible.toggle()
        } label: {
            Image(systemName: "sidebar.left")
                .font(.system(size: 14))
                .foregroundStyle(Theme.ash)
        }
        .buttonStyle(.borderless)
        .help("Toggle Sidebar (⌃⌘S)")
    }
}

/// Transparent 52pt title bar (empty unified toolbar) with content drawn
/// underneath, so the sidebar runs flush to the top edge and the traffic
/// lights sit centered in the header band.
private struct WindowConfigurator: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { ConfiguringView() }

    func updateNSView(_ nsView: NSView, context: Context) {}

    /// Configures the window once the view is attached, so setup never
    /// races window creation.
    private final class ConfiguringView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.titlebarAppearsTransparent = true
            window.isMovableByWindowBackground = true
        }
    }
}

struct ErrorBanner: View {
    let message: String
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Rectangle().fill(Theme.brick).frame(width: 3)
            Eyebrow(text: "error", color: Theme.brick)
            Text(message)
                .font(.system(size: Theme.secondary))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .padding(.trailing, 16)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
        // Stay out of the title-bar band; the default would paint over the header.
        .background(Theme.errorSurface, ignoresSafeAreaEdges: [])
    }
}
