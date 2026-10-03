import AppKit
import RushDinoCore
import SwiftUI

/// Chat with the main agent from any page but Chat and Settings, floating over the page's
/// bottom-right corner. It is a pill with the input; focusing the input grows it upward into a
/// conversation, the minus button shrinks it to a round button, and Esc returns it to the pill.
struct FloatingChatDock: View {
    @Bindable var store: AppStore
    @FocusState private var inputFocused: Bool

    private static let widthRange: ClosedRange<CGFloat> = 340...760
    private static let heightRange: ClosedRange<CGFloat> = 240...760
    private static let barHeight: CGFloat = 52

    private var open: Bool { store.agentChatVisible }

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            if open {
                Color.clear
                    .contentShape(Rectangle())
                    .onTapGesture { collapseToPill() }
                    .accessibilityHidden(true)
            }
            if store.dockCollapsed {
                fab
            } else {
                panel
            }
        }
        .padding(16)
        .animation(.easeInOut(duration: 0.2), value: open)
        .animation(.easeInOut(duration: 0.2), value: store.dockCollapsed)
    }

    private var panel: some View {
        VStack(spacing: 0) {
            if open {
                header
                ChatTranscriptView(store: store, compact: true) { inputFocused = true }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            bar
                .overlay(alignment: .top) {
                    if open { Rectangle().fill(Theme.border).frame(height: 1) }
                }
        }
        .frame(width: store.dockWidth, height: open ? store.dockHeight : Self.barHeight, alignment: .bottom)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 26))
        .clipShape(RoundedRectangle(cornerRadius: 26))
        .overlay(RoundedRectangle(cornerRadius: 26).strokeBorder(Theme.border))
        .shadow(color: .black.opacity(open ? 0.13 : 0.09), radius: open ? 24 : 16, y: open ? 18 : 12)
        .overlay { if open { grips } }
        .onKeyPress(.escape) {
            guard open else { return .ignored }
            collapseToPill()
            return .handled
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Chat with RushDino")
    }

    private var header: some View {
        HStack(spacing: 8) {
            Button { store.dockCollapsed = true } label: {
                Image(systemName: "minus").font(.system(size: 13))
            }
            .buttonStyle(.circleGhost(diameter: 28))
            .hoverHint("Minimize to button")
            .accessibilityLabel("Minimize to button")
            Text("RushDino").font(.system(size: 13, weight: .semibold))
            if let title = store.selectedConversation?.title, !title.isEmpty {
                Text(title)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Button { store.openMainChat() } label: {
                Image(systemName: "arrow.up.left.and.arrow.down.right").font(.system(size: 12))
            }
            .buttonStyle(.circleGhost(diameter: 28))
            .hoverHint("Open in Chat")
            .accessibilityLabel("Open in Chat")
        }
        .padding(.horizontal, 12)
        .frame(height: 44)
    }

    private var bar: some View {
        HStack(spacing: 4) {
            Menu {
                Button("Choose skill…", systemImage: "sparkles") { insertToken("/") }
            } label: {
                Image(systemName: "plus").font(.system(size: 16))
            }
            .menuStyle(.button)
            .buttonStyle(.circleGhost(diameter: 32))
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel("Attach")
            TextField("Message RushDino…", text: $store.composerText)
                .textFieldStyle(.plain)
                .font(.system(size: 14))
                .focused($inputFocused)
                .onSubmit(send)
                .frame(maxHeight: .infinity)
                .onChange(of: inputFocused) { _, focused in
                    if focused { store.agentChatVisible = true }
                }
            if store.decisionCount > 0 {
                Text("\(store.decisionCount)")
                    .font(.system(size: 11.5, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(Theme.attention)
                    .padding(.horizontal, 8)
                    .frame(height: 20)
                    .background(Theme.attentionSurface, in: Capsule())
                    .padding(.trailing, 2)
                    .accessibilityLabel("\(store.decisionCount) pending decisions")
            }
            ModelPickerMenu(store: store, style: .icon, diameter: 32)
            Group {
                if store.isSending {
                    Button(action: store.stopRun) {
                        Image(systemName: "stop.fill").font(.system(size: 12))
                    }
                    .disabled(!store.canStopRun)
                    .accessibilityLabel("Stop")
                } else {
                    Button(action: send) {
                        Image(systemName: "arrow.up").font(.system(size: 14, weight: .semibold))
                    }
                    .disabled(!canSend)
                    .accessibilityLabel("Send")
                }
            }
            .buttonStyle(.send(diameter: 34))
        }
        .padding(.leading, 8)
        .padding(.trailing, 9)
        .frame(height: Self.barHeight)
    }

    private var fab: some View {
        Button {
            store.dockCollapsed = false
        } label: {
            Image(systemName: "bubble.left").font(.system(size: 18))
                .frame(width: 48, height: 48)
                .background(Theme.surface, in: Circle())
                .overlay(Circle().strokeBorder(Theme.border))
                .shadow(color: .black.opacity(0.12), radius: 14, y: 10)
                .overlay(alignment: .topTrailing) {
                    if store.decisionCount > 0 {
                        Text("\(store.decisionCount)")
                            .font(.system(size: 10.5, weight: .bold))
                            .foregroundStyle(Theme.attention)
                            .frame(minWidth: 18, minHeight: 18)
                            .background(Theme.attentionSurface, in: Circle())
                            .overlay(Circle().strokeBorder(Theme.surface, lineWidth: 2))
                            .offset(x: 4, y: -4)
                    }
                }
        }
        .buttonStyle(.plain)
        .foregroundStyle(Theme.text)
        .accessibilityLabel("Open chat")
        .accessibilityValue(store.decisionCount > 0 ? "\(store.decisionCount) decisions waiting" : "")
    }

    private var grips: some View {
        ZStack {
            DockGrip(cursor: .resizeUpDown) { start, delta in
                store.dockHeight = clampHeight(start.height + delta.height)
            } start: { CGSize(width: store.dockWidth, height: store.dockHeight) }
                .frame(height: 8)
                .frame(maxHeight: .infinity, alignment: .top)
                .padding(.horizontal, 12)
            DockGrip(cursor: .resizeLeftRight) { start, delta in
                store.dockWidth = clampWidth(start.width - delta.width)
            } start: { CGSize(width: store.dockWidth, height: store.dockHeight) }
                .frame(width: 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 12)
            DockGrip(cursor: .crosshair) { start, delta in
                store.dockWidth = clampWidth(start.width - delta.width)
                store.dockHeight = clampHeight(start.height + delta.height)
            } start: { CGSize(width: store.dockWidth, height: store.dockHeight) }
                .frame(width: 16, height: 16)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }

    private func clampWidth(_ value: CGFloat) -> CGFloat { min(max(value, Self.widthRange.lowerBound), Self.widthRange.upperBound) }

    private func clampHeight(_ value: CGFloat) -> CGFloat { min(max(value, Self.heightRange.lowerBound), Self.heightRange.upperBound) }

    private var canSend: Bool {
        !store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !store.isSending && store.booted
    }

    private func send() {
        guard canSend else { return }
        store.agentChatVisible = true
        store.sendMessage()
        inputFocused = true
    }

    private func collapseToPill() {
        guard store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        inputFocused = false
        store.agentChatVisible = false
    }

    private func insertToken(_ token: String) {
        store.composerText = store.composerText.isEmpty ? token : store.composerText + " " + token
        inputFocused = true
    }
}

/// AppKit grab area: the window is movable by its background, so a SwiftUI drag here would move
/// the window instead of resizing the dock. `delta` is the drag in points, x to the right and y upward.
private struct DockGrip: NSViewRepresentable {
    let cursor: NSCursor
    let drag: (CGSize, CGSize) -> Void
    let start: () -> CGSize

    init(cursor: NSCursor, onDrag drag: @escaping (CGSize, CGSize) -> Void, start: @escaping () -> CGSize) {
        self.cursor = cursor
        self.drag = drag
        self.start = start
    }

    func makeNSView(context: Context) -> GripView { GripView() }

    func updateNSView(_ view: GripView, context: Context) {
        view.cursor = cursor
        view.onDrag = drag
        view.startSize = start
    }

    final class GripView: NSView {
        var cursor = NSCursor.arrow
        var onDrag: (CGSize, CGSize) -> Void = { _, _ in }
        var startSize: () -> CGSize = { .zero }
        private var origin = CGPoint.zero
        private var initial = CGSize.zero

        override var mouseDownCanMoveWindow: Bool { false }

        override func resetCursorRects() {
            addCursorRect(bounds, cursor: cursor)
        }

        override func mouseDown(with event: NSEvent) {
            origin = event.locationInWindow
            initial = startSize()
        }

        override func mouseDragged(with event: NSEvent) {
            let point = event.locationInWindow
            onDrag(initial, CGSize(width: point.x - origin.x, height: point.y - origin.y))
        }
    }
}
