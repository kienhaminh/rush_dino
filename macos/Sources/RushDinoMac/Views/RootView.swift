import AppKit
import RushDinoCore
import SwiftUI

enum WorkspaceInput: Hashable {
    case composer, search
}

/// Top-level window content: the icon rail on the grey `chrome` frame, then the white work pane holding
/// the screen's side list (Home's bots, Settings' pages), the page and the right-hand panel.
///
/// The side list is resizable between 200 and 320pt and can be hidden; the right-hand panels resize too.
struct RootView: View {
    @Bindable var store: AppStore
    @State private var widths = PanelWidths()
    @FocusState private var inputFocus: WorkspaceInput?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("floatingChatEnabled") private var floatingChatEnabled = true

    private static let widthRange: ClosedRange<CGFloat> = 200...320
    private static let panelWidthRange: ClosedRange<CGFloat> = 260...640
    /// Height of the title-bar band; traffic lights sit inside it.
    static let titleBarHeight: CGFloat = 44
    static let windowCornerRadius: CGFloat = 16
    /// Gap between the work pane and the window edge.
    static let panelInset: CGFloat = 8
    static let panelCornerRadius: CGFloat = Theme.Radius.lg
    /// Header inside the work pane, so its controls sit on the traffic lights' line.
    static let headerHeight: CGFloat = 52

    var body: some View {
        HStack(spacing: 0) {
            RailView(store: store)
                .frame(width: RailView.width)
            workPane
                .padding(EdgeInsets(top: Self.panelInset, leading: 0, bottom: Self.panelInset, trailing: Self.panelInset))
        }
        .background(Theme.chrome.ignoresSafeArea())
        .ignoresSafeArea()
        .background(WindowConfigurator())
        .overlay {
            if store.searchVisible {
                GeometryReader { geometry in
                    ZStack(alignment: .top) {
                        Theme.chrome.opacity(0.6)
                            .ignoresSafeArea()
                            .onTapGesture { store.searchVisible = false }
                        SearchView(store: store, focused: $inputFocus)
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
        .overlay(alignment: .topLeading) {
            WindowControls()
                .frame(width: 52, height: 12)
                .padding(.leading, 14)
                .padding(.top, 16)
        }
        .confirmationDialog("Start a new chat?", isPresented: $store.confirmingNewChat) {
            Button("Start New Chat", role: .destructive) { store.startNewChat() }
        } message: {
            Text("This clears the current conversation and its run history. It cannot be undone.")
        }
        .tint(Theme.accent)
        .foregroundStyle(Theme.text)
        .font(.ui(Theme.secondary))
        .animation(controlMotion(reduceMotion, 0.2), value: store.sidebarVisible)
        .animation(controlMotion(reduceMotion, 0.2), value: store.dinoPanelVisible)
        .animation(controlMotion(reduceMotion, 0.2), value: store.searchVisible)
        .onChange(of: store.searchVisible, initial: true) { _, _ in
            DispatchQueue.main.async { inputFocus = store.searchVisible ? .search : .composer }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.32), value: store.launching)
        .sheet(item: $store.traceTarget) { target in
            if let api = store.api {
                TracePanel(api: api, target: target) { store.traceTarget = nil }
                    .hintHost()
                    .frame(minWidth: 1080, idealWidth: 1240, minHeight: 620, idealHeight: 760)
            }
        }
        .sheet(item: $store.sourceConversation) { target in
            if let api = store.api {
                SourceConversationView(
                    api: api, conversationID: target.id,
                    title: target.title ?? store.conversations.first(where: { $0.id == target.id })?.displayTitle ?? "Source conversation"
                ) { store.sourceConversation = nil }
                .id(target.id)
                .hintHost()
                .frame(minWidth: 760, idealWidth: 920, minHeight: 560, idealHeight: 720)
            }
        }
        .sheet(isPresented: $store.showingBackgroundWork) {
            BackgroundWorkSheet(store: store)
                .hintHost()
        }
        .sheet(item: $store.dinoFileTarget) { kind in
            DinoFileSheet(store: store, kind: kind)
                .hintHost()
        }
        .hintHost()
        .controlKit()
        .clipShape(RoundedRectangle(cornerRadius: Self.windowCornerRadius))
        .overlay(RoundedRectangle(cornerRadius: Self.windowCornerRadius).strokeBorder(Theme.hair))
        .enableHotReload()
    }

    /// The white pane on the frame: side list, page and the right-hand panel.
    private var workPane: some View {
        HStack(spacing: 0) {
            if store.sidebarVisible, let sideList = store.sideList {
                ResizablePanel(widths: widths, width: \.sidebar, range: Self.widthRange, edge: .trailing) {
                    switch sideList {
                    case .home: SidebarView(store: store)
                    case .settings: SettingsSidebarView(store: store)
                    }
                }
                .transition(.move(edge: .leading))
            }
            detail
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
            if store.showsChat && store.dinoPanelVisible {
                ResizablePanel(widths: widths, width: \.dinoPanel, range: Self.panelWidthRange, edge: .leading) {
                    DinoSettingsPanel(store: store)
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
        .clipShape(RoundedRectangle(cornerRadius: Self.panelCornerRadius))
    }

    @ViewBuilder private var detail: some View {
        switch store.selection {
        case .settings:
            page("Settings", subtitle: store.settingsSection.title, isName: true, showsStatus: false) {
                SettingsView(store: store)
            }
        case .conversation:
            chat
        case .workspace(.agents):
            AgentsView(store: store)
        case .workspace(.brain), .workspace(.learning), .workspace(.skills):
            BrainView(store: store)
        case .workspace(.machine):
            MachineView(store: store)
        case .workspace(let destination) where destination.apiPath != nil:
            page(destination.title) {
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
        page(Mascot.name, showsDivider: false, centersTitle: true) { ChatView(store: store, focused: $inputFocus) }
    }

    private func page<Content: View>(
        _ title: String, subtitle: String? = nil, isName: Bool = false, showsStatus: Bool = true,
        showsDivider: Bool = true, centersTitle: Bool = false, @ViewBuilder content: () -> Content
    ) -> some View {
        PageScaffold(
            store: store, title: title, subtitle: subtitle, subtitleIsName: isName, showsStatus: showsStatus,
            showsDivider: showsDivider, centersTitle: centersTitle, content: content
        )
    }
}

@Observable
private final class PanelWidths {
    var sidebar: CGFloat = 240
    var dinoPanel: CGFloat = 300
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
            .fill(showsLine ? Theme.hair : .clear)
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
                .font(.ui(14))
                .offset(y: -0.5)
        }
        .buttonStyle(WindowNavigationButtonStyle())
        .help("Toggle Sidebar (⌃⌘S)")
        .accessibilityLabel(store.sidebarVisible ? "Hide sidebar" : "Show sidebar")
    }
}

struct SearchToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.searchVisible.toggle()
        } label: {
            Image(systemName: "magnifyingglass")
                .font(.ui(14))
        }
        .buttonStyle(WindowNavigationButtonStyle())
        .help("Search (⌘K)")
        .accessibilityLabel("Search workspace")
    }
}

struct ErrorBanner: View {
    let message: String
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.circle")
                .font(.ui(14))
                .foregroundStyle(Theme.danger)
            Text("Error").font(.ui(Theme.secondary, .medium))
            Text(message)
                .font(.ui(Theme.secondary))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) { Image(systemName: "xmark").font(.ui(11)) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .hoverHint("Dismiss")
                .accessibilityLabel("Dismiss error")
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
        .padding(.leading, 12)
        .padding(.trailing, 8)
        .background(Theme.dangerSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .padding(.horizontal, 24)
        .padding(.top, 2)
        .padding(.bottom, 10)
        .accessibilityElement(children: .contain)
    }
}
