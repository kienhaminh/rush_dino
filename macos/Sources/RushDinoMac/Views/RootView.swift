import AppKit
import RushDinoCore
import SwiftUI

/// Workspace shell with a persistent conversation and floating chat dock.
struct RootView: View {
    @Bindable var store: AppStore
    @State private var widths = PanelWidths()
    @State private var compactChat = false
    @State private var windowWidth: CGFloat = 1180
    @State private var dockMinimized = false
    @State private var dockWidth: CGFloat = 440
    @State private var dockHeight: CGFloat = 400
    @State private var brainSection: BrainSection = .memory
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let widthRange: ClosedRange<CGFloat> = 200...320
    /// Height of the title-bar band; traffic lights sit inside it.
    static let titleBarHeight: CGFloat = 44
    /// Leading space the traffic lights and the toolbar navigation toggles occupy
    /// when the sidebar is hidden.
    private static let collapsedTitleInset: CGFloat = 172

    var body: some View {
        workspace
        .background(Theme.chrome)
        .opacity(store.isShowingSettings ? 0 : 1)
        .allowsHitTesting(!store.isShowingSettings)
        .accessibilityHidden(store.isShowingSettings)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowWidth = $0 }
        .ignoresSafeArea()
        .background(WindowConfigurator())
        .overlay {
            if store.isShowingSettings {
                SettingsView(store: store)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.chrome)
                    .ignoresSafeArea()
            }
        }
        .overlay {
            Group {
                if store.searchVisible {
                    GeometryReader { geometry in
                        ZStack(alignment: .top) {
                            Color.black.opacity(0.25)
                                .ignoresSafeArea()
                                .onTapGesture { store.searchVisible = false }
                            SearchView(store: store)
                                .frame(width: min(640, geometry.size.width - 40))
                                .padding(.top, min(110, geometry.size.height * 0.12))
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    .transition(.opacity)
                }
            }
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.16), value: store.searchVisible)
        }
        .overlay {
            Group {
                if store.launching {
                    LaunchSplash(store: store)
                        .ignoresSafeArea()
                        .transition(.opacity)
                }
            }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.32), value: store.launching)
        }
        // An empty unified toolbar gives the 52pt title band (traffic lights
        // centered); its material is hidden so the content shows through.
        .toolbar {
            placeholderToolbarItem
            if !store.launching && !store.isShowingSettings && !store.sidebarVisible {
                ToolbarItem(placement: .navigation) {
                    HStack(spacing: 14) {
                        SidebarToggle(store: store)
                    }
                }
                .sharedBackgroundVisibility(.hidden)
            }
        }
        .confirmationDialog("Start a new chat?", isPresented: $store.confirmingNewChat) {
            Button("Start New Chat", role: .destructive) { store.startNewChat() }
        } message: {
            Text("This clears the current conversation and its run history. It cannot be undone.")
        }
        .toolbar(removing: .title)
        .toolbarBackground(.hidden, for: .windowToolbar)
        .tint(Theme.accent)
        .foregroundStyle(Theme.text)
        .environment(\.openURL, OpenURLAction { url in
            if let link = PlanLink(url: url) {
                store.openPlan(link.planId)
                return .handled
            }
            if url.scheme == "rushdino", url.host == "projects", !url.lastPathComponent.isEmpty {
                store.openProject(url.lastPathComponent)
                return .handled
            }
            return .systemAction
        })
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: store.sidebarVisible)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: store.decisionsVisible)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: store.workspaceSidebarVisible)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: floatingChat)
        .sheet(isPresented: $store.showingNewProjectSheet) {
            NewProjectSheet(store: store, isPresented: $store.showingNewProjectSheet)
                .hintHost()
        }
        .sheet(item: $store.traceTarget) { target in
            if let api = store.api {
                TracePanel(api: api, target: target) { store.traceTarget = nil }
                    .hintHost()
                    .frame(minWidth: 1080, idealWidth: 1240, minHeight: 620, idealHeight: 760)
            }
        }
        .sheet(item: $store.taskActivityTarget) { target in
            if let api = store.api {
                TaskActivityPanel(store: store, api: api, target: target)
                    .hintHost()
                    .frame(minWidth: 980, idealWidth: 1160, minHeight: 600, idealHeight: 740)
            }
        }
        .sheet(item: $store.sourceConversation) { target in
            if let api = store.api {
                SourceConversationView(
                    api: api, conversationID: target.id,
                    title: store.conversations.first(where: { $0.id == target.id })?.displayTitle ?? "Source conversation"
                ) { store.sourceConversation = nil }
                .id(target.id)
                .hintHost()
                .frame(minWidth: 760, idealWidth: 920, minHeight: 560, idealHeight: 720)
            }
        }
        .hintHost()
        .controlKit()
        .enableHotReload()
    }

    private var workspace: some View {
        HStack(spacing: 0) {
            if store.sidebarVisible {
                ResizablePanel(widths: widths, width: \.sidebar, range: Self.widthRange, edge: .trailing) {
                    SidebarView(store: store)
                }
                .background(Theme.chrome)
                .transition(.move(edge: .leading))
            }
            GeometryReader { geometry in
                HStack(spacing: 0) {
                    Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity)
                    if !store.hasWorkspaceSelection && store.decisionsVisible {
                        ResizablePanel(widths: widths, width: \.decisions, range: decisionsWidthRange, edge: .leading) {
                            DecisionsPanel(store: store)
                        }
                    } else if store.hasWorkspaceSelection && store.workspaceSidebarVisible {
                        MainAgentChatPanel(store: store, brainSection: $brainSection,
                                           floatingChat: true) { detail }
                            .frame(width: geometry.size.width)
                            .simultaneousGesture(TapGesture().onEnded {
                                if !store.isSending { store.floatingChatExpanded = false }
                            })
                    }
                }
                .overlay(alignment: .bottomTrailing) {
                    if !floatingChat || store.preferences.floatingChatEnabled {
                        chat
                            .frame(width: chatContentWidth)
                            .animation(nil, value: chatContentWidth)
                            .frame(width: floatingChat ? min(dockWidth, max(0, geometry.size.width - 32)) : max(0, geometry.size.width - rightPanelWidth),
                                   height: floatingChat ? (store.floatingChatExpanded ? min(dockHeight, geometry.size.height - 84) : nil) : geometry.size.height)
                            .background(Theme.surface, in: RoundedRectangle(cornerRadius: floatingChat ? 26 : 0))
                            .clipShape(RoundedRectangle(cornerRadius: floatingChat ? 26 : 0))
                            .overlay {
                                if floatingChat { RoundedRectangle(cornerRadius: 26).strokeBorder(Theme.border, lineWidth: 0.5) }
                            }
                            .shadow(color: .black.opacity(floatingChat ? 0.12 : 0), radius: 20, y: 8)
                            .overlay(alignment: .topLeading) {
                                if floatingChat && store.floatingChatExpanded {
                                    DockResizeHandle(width: $dockWidth, height: $dockHeight,
                                                     maximum: CGSize(width: geometry.size.width - 32, height: geometry.size.height - 84))
                                        .frame(width: 18, height: 18)
                                }
                            }
                            .opacity(floatingChat && (dockMinimized || !store.showsFloatingChat) ? 0 : 1)
                            .allowsHitTesting(!floatingChat || (!dockMinimized && store.showsFloatingChat))
                            .accessibilityHidden(floatingChat && (dockMinimized || !store.showsFloatingChat))
                            .offset(x: floatingChat ? -16 : -rightPanelWidth, y: floatingChat ? -16 : 0)
                    }
                    if store.showsFloatingChat && dockMinimized {
                        Button { dockMinimized = false } label: {
                            AppIcon(.chat, size: 18)
                                .frame(width: 48, height: 48)
                                .background(Theme.surface, in: Circle())
                                .overlay { Circle().strokeBorder(Theme.border, lineWidth: 0.5) }
                                .shadow(color: .black.opacity(0.12), radius: 12, y: 5)
                        }
                        .buttonStyle(.plain).help("Open chat").accessibilityLabel("Open chat")
                        .padding(16)
                    }
                }
                .background(Theme.canvas)
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.border, lineWidth: 1) }
            }
            .padding(.vertical, 8)
            .padding(.trailing, 8)
            .padding(.leading, store.sidebarVisible ? 0 : 8)
        }
    }

    private var floatingChat: Bool {
        store.hasWorkspaceSelection && store.workspaceSidebarVisible
    }

    private var chatContentWidth: CGFloat {
        let sidebar = store.sidebarVisible ? min(max(widths.sidebar, Self.widthRange.lowerBound), Self.widthRange.upperBound) : 0
        let workspace = max(0, windowWidth - sidebar - (store.sidebarVisible ? 8 : 16))
        return floatingChat ? min(dockWidth, max(0, workspace - 32)) : max(0, workspace - rightPanelWidth)
    }

    private var rightPanelWidth: CGFloat {
        if store.hasWorkspaceSelection { return 0 }
        return store.decisionsVisible ? min(widths.decisions, decisionsWidthRange.upperBound) : 0
    }

    private var chat: some View {
        VStack(spacing: 0) {
            header
                .frame(height: floatingChat ? 0 : Self.titleBarHeight)
                .clipped()
                .accessibilityHidden(floatingChat)
            HStack {
                Button {
                    store.floatingChatExpanded = false
                    dockMinimized = true
                } label: { AppIcon(.minus) }
                .buttonStyle(.icon).help("Minimize chat").accessibilityLabel("Minimize chat")
                Text("RushDino").font(.system(size: 13, weight: .semibold))
                Spacer()
                if store.decisionCount > 0 {
                    Button { store.showDecisions() } label: {
                        Text("\(store.decisionCount)").font(.system(size: 11, weight: .semibold))
                            .padding(.horizontal, 7).padding(.vertical, 3)
                            .background(Theme.attentionSurface, in: Capsule())
                            .foregroundStyle(Theme.attention)
                    }.buttonStyle(.plain).help("Review pending decisions")
                }
                Button { store.openMainChat() } label: {
                    AppIcon(.expand)
                }.buttonStyle(.icon).help("Open in Chat").accessibilityLabel("Open in Chat")
                Button {
                    store.floatingChatExpanded.toggle()
                } label: {
                    AppIcon(store.floatingChatExpanded ? .chevD : .chevU)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(store.floatingChatExpanded ? "Collapse Main Agent chat" : "Show Main Agent chat")
                .help(store.floatingChatExpanded ? "Collapse conversation" : "Show conversation")
            }
            .padding(.horizontal, 16)
            .frame(height: floatingChat && store.floatingChatExpanded ? 38 : 0)
            .clipped()
            .accessibilityHidden(!floatingChat || !store.floatingChatExpanded)
            if store.killSwitchEngaged { MasterSwitchBanner(store: store) }
            if let error = store.error { ErrorBanner(message: error) { store.dismissError() } }
            ChatView(store: store, compact: compactChat, floating: floatingChat,
                     visible: !store.isShowingSettings && (!floatingChat || (store.showsFloatingChat && !dockMinimized)))
                .onGeometryChange(for: Bool.self) { $0.size.width < 600 } action: { compactChat = $0 }
                .environment(\.accentYielded, !store.hasWorkspaceSelection && store.decisionsVisible && store.decisionCount > 0)
                .frame(maxWidth: .infinity, maxHeight: floatingChat && !store.floatingChatExpanded ? nil : .infinity)
                .clipped()
        }
        .background(floatingChat ? Color.clear : Theme.canvas)
        .onChange(of: floatingChat) { _, floating in
            if floating && store.isSending { store.floatingChatExpanded = true }
        }
        .onChange(of: store.isSending) { _, sending in
            if sending && floatingChat { dockMinimized = false; store.floatingChatExpanded = true }
        }
        .onChange(of: store.floatingChatExpanded) { _, expanded in
            if expanded { dockMinimized = false }
        }
    }

    private var decisionsWidthRange: ClosedRange<CGFloat> {
        260...max(260, min(640, windowWidth - (store.sidebarVisible ? widths.sidebar : 0) - 360))
    }

    /// Invisible item that keeps the unified toolbar (and its 52pt band) alive.
    private var placeholderToolbarItem: some ToolbarContent {
        ToolbarItem(placement: .principal) { Color.clear.frame(width: 1, height: 1) }
            .sharedBackgroundVisibility(.hidden)
    }

    private var header: some View {
        HStack(spacing: 8) {
            AppIcon(.chat)
            Text("Chat").font(.system(size: 13, weight: .semibold))
            if let conversation = store.selectedConversation {
                Text("/").foregroundStyle(Theme.textSubtle)
                Text(conversation.displayTitle)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Spacer(minLength: 8)
            TitleBarHosted(content: MasterSwitchButton(store: store))
                .fixedSize()
            MainAgentChatToggle(store: store).padding(.trailing, 14)
        }
        .padding(.leading, store.sidebarVisible ? 20 : Self.collapsedTitleInset)
        .frame(height: Self.titleBarHeight)
        .background(Theme.canvas)

    }

    @ViewBuilder private var detail: some View {
        switch store.selection {
        case .telegramChannel:
            TelegramChannelView(store: store)
        case .telegramConversation(let id):
            TelegramConversationView(store: store, conversationID: id)
                .id(id)
        case .project(let id):
            ProjectWorkspaceView(store: store, projectID: id)
        case .workspace(.plans):
            PlansView(store: store)
        case .workspace(.agents):
            AgentsView(store: store)
        case .workspace(.metrics):
            MetricsView(store: store)
        case .workspace(.experiments):
            ExperimentsView(store: store)
        case .workspace(.brain):
            BrainView(store: store, section: $brainSection)
        case .workspace(.automations):
            AutomationsView(store: store)
        case .workspace(.machine):
            MachineView(store: store)
        case .workspace(let destination) where destination.apiPath != nil:
            ResourceListView(destination: destination, value: store.resources[destination])
        default:
            EmptyView()
        }
    }
}

@Observable
private final class PanelWidths {
    var sidebar: CGFloat = 236
    var decisions: CGFloat = 296
}

/// Fixed-width side panel with a resize handle on `edge`.
private struct ResizablePanel<Content: View>: View {
    let widths: PanelWidths
    let width: ReferenceWritableKeyPath<PanelWidths, CGFloat>
    let range: ClosedRange<CGFloat>
    let edge: HorizontalEdge
    @ViewBuilder let content: Content

    var body: some View {
        content
            .frame(width: min(max(widths[keyPath: width], range.lowerBound), range.upperBound))
            .overlay(alignment: edge == .trailing ? .trailing : .leading) {
                ResizeHandle(
                        width: Binding(get: { min(max(widths[keyPath: width], range.lowerBound), range.upperBound) }, set: { widths[keyPath: width] = $0 }),
                        range: range,
                        edge: edge
                )
            }
    }
}

/// 1pt ridge line with a wider invisible grab area for resizing. `edge` is
/// the side of the panel the handle sits on; dragging away from it grows the panel.
private struct ResizeHandle: View {
    @Binding var width: CGFloat
    let range: ClosedRange<CGFloat>
    let edge: HorizontalEdge

    var body: some View {
        Rectangle()
            .fill(Theme.border)
            .frame(width: 1)
            .frame(maxHeight: .infinity)
            .overlay {
                ResizeGrabArea(width: $width, range: range, edge: edge)
                    .frame(width: 8)
            }
    }
}

/// AppKit grab area: the window is movable by its background, so a SwiftUI
/// drag gesture here would move the window instead of resizing the panel.
private struct ResizeGrabArea: NSViewRepresentable {
    @Binding var width: CGFloat
    let range: ClosedRange<CGFloat>
    let edge: HorizontalEdge

    func makeNSView(context: Context) -> GrabView { GrabView() }

    func updateNSView(_ view: GrabView, context: Context) {
        view.onDrag = { start, delta in
            let signed = edge == .trailing ? delta : -delta
            width = min(max(start + signed, range.lowerBound), range.upperBound)
        }
        view.currentWidth = { width }
    }

    final class GrabView: NSView {
        var onDrag: (CGFloat, CGFloat) -> Void = { _, _ in }
        var currentWidth: () -> CGFloat = { 0 }
        private var startX: CGFloat = 0
        private var startWidth: CGFloat = 0

        override var mouseDownCanMoveWindow: Bool { false }

        override func resetCursorRects() {
            addCursorRect(bounds, cursor: .resizeLeftRight)
        }

        override func mouseDown(with event: NSEvent) {
            startX = event.locationInWindow.x
            startWidth = currentWidth()
        }

        override func mouseDragged(with event: NSEvent) {
            onDrag(startWidth, event.locationInWindow.x - startX)
        }
    }
}

struct SidebarToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.sidebarVisible.toggle()
        } label: {
            AppIcon(.side)
                .foregroundStyle(Theme.icon)
                .frame(width: 26, height: 26)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Toggle Sidebar")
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
            Rectangle().fill(Theme.danger).frame(width: 3)
            Eyebrow(text: "error", color: Theme.danger)
            Text(message)
                .font(.system(size: Theme.secondary))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) { AppIcon(.x) }
                .buttonStyle(.icon)
                .hoverHint("Dismiss")
                .padding(.trailing, 16)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
        // Stay out of the title-bar band; the default would paint over the header.
        .background(Theme.dangerSurface, ignoresSafeAreaEdges: [])
    }
}
