import AppKit
import RushDinoCore
import SwiftUI

/// Top-level window content: a flush sidebar (not the floating glass
/// split-view column) beside the detail area, with an error banner.
///
/// Sidebar width follows the macOS HIG source-list range: 240pt by default,
/// resizable between 200 and 320pt. The right-hand panels resize too.
struct RootView: View {
    @Bindable var store: AppStore
    @State private var widths = PanelWidths()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("floatingChatEnabled") private var floatingChatEnabled = true

    private static let widthRange: ClosedRange<CGFloat> = 200...320
    private static let panelWidthRange: ClosedRange<CGFloat> = 260...640
    /// Height of the title-bar band; traffic lights sit inside it.
    static let titleBarHeight: CGFloat = 52
    /// Gap between the content panel and the window edge.
    static let panelInset: CGFloat = 4
    /// Header inside the content panel: the band less the panel's inset above and
    /// below, so its controls sit on the traffic lights' line.
    static let headerHeight: CGFloat = titleBarHeight - 2 * panelInset
    /// Leading space the traffic lights and the toolbar navigation toggles occupy
    /// when the sidebar is hidden.
    static let collapsedTitleInset: CGFloat = 172 - panelInset

    var body: some View {
        HStack(spacing: 0) {
            if store.sidebarVisible {
                ResizablePanel(widths: widths, width: \.sidebar, range: Self.widthRange, edge: .trailing, showsLine: false) {
                    if store.selection == .settings {
                        SettingsSidebarView(store: store)
                    } else {
                        SidebarView(store: store)
                    }
                }
                .transition(.move(edge: .leading))
            }
            contentPanel
                .padding(EdgeInsets(
                    top: Self.panelInset,
                    leading: store.sidebarVisible ? 0 : Self.panelInset,
                    bottom: Self.panelInset,
                    trailing: Self.panelInset
                ))
        }
        .background(Theme.chrome.ignoresSafeArea())
        .ignoresSafeArea()
        .background(WindowConfigurator())
        .overlay {
            if store.searchVisible {
                GeometryReader { geometry in
                    ZStack(alignment: .top) {
                        Color.black.opacity(0.55)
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
        .overlay {
            if store.launching {
                LaunchSplash(store: store)
                    .ignoresSafeArea()
                    .transition(.opacity)
            }
        }
        // An empty unified toolbar gives the 52pt title band (traffic lights
        // centered); its material is hidden so the content shows through.
        .toolbar {
            placeholderToolbarItem
            if !store.launching {
                ToolbarItem(placement: .navigation) {
                    HStack(spacing: 14) {
                        SidebarToggle(store: store)
                        if !store.sidebarVisible { SearchToggle(store: store) }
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
        .animation(.easeInOut(duration: 0.2), value: store.sidebarVisible)
        .animation(.easeInOut(duration: 0.2), value: store.decisionsVisible)
        .animation(.easeInOut(duration: 0.16), value: store.searchVisible)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.32), value: store.launching)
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

    /// Invisible item that keeps the unified toolbar (and its 52pt band) alive.
    private var placeholderToolbarItem: some ToolbarContent {
        ToolbarItem(placement: .principal) { Color.clear.frame(width: 1, height: 1) }
            .sharedBackgroundVisibility(.hidden)
    }

    /// The rounded panel that floats on the window frame: header, page and the right-hand panel.
    private var contentPanel: some View {
        HStack(spacing: 0) {
            detail
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
            if store.showsChat && store.decisionsVisible {
                ResizablePanel(widths: widths, width: \.decisions, range: Self.panelWidthRange, edge: .leading) {
                    DecisionsPanel(store: store)
                }
                .transition(.move(edge: .trailing))
            }
        }
        .overlay {
            if showsDock {
                FloatingChatDock(store: store)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
            }
        }
        .background(Theme.canvas)
        .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
    }

    @ViewBuilder private var detail: some View {
        switch store.selection {
        case .settings:
            page("slider.horizontal.3", "Settings", subtitle: store.settingsSection.title, isName: true, showsStatus: false) {
                SettingsView(store: store)
            }
        case .telegramChannel:
            page("paperplane", "Channels", subtitle: "Telegram", isName: true) { TelegramChannelView(store: store) }
        case .telegramConversation(let id):
            page("paperplane", "Telegram", subtitle: store.conversations.first { $0.id == id }?.displayTitle, isName: true) {
                TelegramConversationView(store: store, conversationID: id)
                    .id(id)
            }
        case .conversation:
            chat
        case .project(let id):
            page("folder", "Projects", subtitle: store.projects.first { $0.id == id }?.name, isName: true) {
                ProjectWorkspaceView(store: store, projectID: id)
            }
        case .workspace(.plans):
            page(Destination.plans.symbol, Destination.plans.title) { PlansView(store: store) }
        case .workspace(.agents):
            page(Destination.agents.symbol, Destination.agents.title) { AgentsView(store: store) }
        case .workspace(.learning):
            page(Destination.learning.symbol, Destination.learning.title) { SystemLearningView(store: store) }
        case .workspace(.experiments):
            page(Destination.experiments.symbol, Destination.experiments.title) { ExperimentsView(store: store) }
        case .workspace(.brain):
            page(Destination.brain.symbol, Destination.brain.title) { BrainView(store: store) }
        case .workspace(.automations):
            page(Destination.automations.symbol, Destination.automations.title) { AutomationsView(store: store) }
        case .workspace(.machine):
            page(Destination.machine.symbol, Destination.machine.title) { MachineView(store: store) }
        case .workspace(let destination) where destination.apiPath != nil:
            page(destination.symbol, destination.title) {
                ResourceListView(destination: destination, value: store.resources[destination])
            }
        default:
            chat
        }
    }

    private var showsDock: Bool {
        floatingChatEnabled && !store.launching && !store.showsChat && store.selection != .settings
    }

    private var chat: some View {
        let title = store.selectedConversation?.title.flatMap { $0.isEmpty ? nil : $0 }
        return page(Destination.chat.symbol, Destination.chat.title, subtitle: title) { ChatView(store: store) }
    }

    private func page<Content: View>(
        _ symbol: String, _ title: String, subtitle: String? = nil, isName: Bool = false, showsStatus: Bool = true,
        @ViewBuilder content: () -> Content
    ) -> some View {
        PageScaffold(store: store, symbol: symbol, title: title, subtitle: subtitle, subtitleIsName: isName, showsStatus: showsStatus, content: content)
    }
}

@Observable
private final class PanelWidths {
    var sidebar: CGFloat = 240
    var decisions: CGFloat = 300
}

/// Fixed-width side panel with a resize handle on `edge`.
private struct ResizablePanel<Content: View>: View {
    let widths: PanelWidths
    let width: ReferenceWritableKeyPath<PanelWidths, CGFloat>
    let range: ClosedRange<CGFloat>
    let edge: HorizontalEdge
    var showsLine = true
    @ViewBuilder let content: Content

    var body: some View {
        content
            .frame(width: widths[keyPath: width])
            .overlay(alignment: edge == .trailing ? .trailing : .leading) {
                ResizeHandle(
                    width: Binding(get: { widths[keyPath: width] }, set: { widths[keyPath: width] = $0 }),
                    range: range,
                    edge: edge,
                    showsLine: showsLine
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
    var showsLine = true

    var body: some View {
        Rectangle()
            .fill(showsLine ? Theme.border : .clear)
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
            Image(systemName: "sidebar.left")
                .font(.system(size: 14))
                .foregroundStyle(Theme.textMuted)
        }
        .buttonStyle(.icon)
        .help("Toggle Sidebar (⌃⌘S)")
    }
}

struct SearchToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.searchVisible.toggle()
        } label: {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 14))
                .foregroundStyle(Theme.textMuted)
        }
        .buttonStyle(.icon)
        .help("Search (⌘K)")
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
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.circle")
                .font(.system(size: 14))
                .foregroundStyle(Theme.danger)
            Text("Error").font(.system(size: Theme.secondary, weight: .medium))
            Text(message)
                .font(.system(size: Theme.secondary))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) { Image(systemName: "xmark").font(.system(size: 11)) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .hoverHint("Dismiss")
                .accessibilityLabel("Dismiss error")
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 6)
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.border))
        .padding(.horizontal, 24)
        .padding(.top, 2)
        .padding(.bottom, 10)
        .accessibilityElement(children: .contain)
    }
}
