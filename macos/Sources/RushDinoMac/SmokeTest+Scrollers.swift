import AppKit
import Observation
import RushDinoCore
import SwiftUI

@MainActor
func scrollerRoundTrip() async throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_SCROLLER_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)

    let appearance = ScrollerAppearance()
    appearance.start()
    let state = ScrollerSmokeState()
    let window = scrollerWindow(size: NSSize(width: 1000, height: 700), content: ScrollerFixture(state: state))
    let independentWindow = scrollerWindow(size: NSSize(width: 520, height: 360), content: DynamicScrollerFixture(state: state))
    defer {
        state.showSheet = false
        state.showPopover = false
        independentWindow.close()
        window.close()
        appearance.stop()
    }
    window.makeKeyAndOrderFront(nil)
    independentWindow.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)

    try await waitForLayout(phase: "root and independent initial surfaces", state: state,
                            requiredWindows: ["root", "independent"],
                            requiredScrollViews: ["root-vertical", "root-horizontal", "root-no-overflow", "root-hidden", "independent-dynamic"]) {
        state.windows["root"] === window
            && state.windows["independent"] === independentWindow
            && ["root-vertical", "root-horizontal", "root-no-overflow", "root-hidden", "independent-dynamic"]
                .allSatisfy { state.scrollViews[$0] != nil }
    }

    guard let rootContent = window.contentView else { throw APIError(message: "scroller: missing window content") }
    var evidence: [[String: Any]] = []
    for appearanceName in [NSAppearance.Name.aqua, .darkAqua] {
        window.appearance = NSAppearance(named: appearanceName)
        window.setContentSize(NSSize(width: 1000, height: 700))
        try await settleWindows()
        rootContent.layoutSubtreeIfNeeded()
        let views = scrollViews(in: rootContent)
        guard let vertical = views.first(where: { ($0.documentView?.frame.height ?? 0) > 2000 }),
              let horizontal = views.first(where: { ($0.documentView?.frame.width ?? 0) > 2000 }) else {
            throw APIError(message: "scroller: SwiftUI overflow views missing")
        }
        guard let capturedVertical = state.scrollViews["root-vertical"], capturedVertical === vertical,
              let capturedHorizontal = state.scrollViews["root-horizontal"], capturedHorizontal === horizontal else {
            throw APIError(message: "scroller: captured vertical or horizontal surface did not overflow")
        }
        for scroll in views { try assertStyled(scroll, label: "root") }
        for (scroll, scroller, verticalAxis) in [(vertical, vertical.verticalScroller, true), (horizontal, horizontal.horizontalScroller, false)] {
            guard let scroller, let action = scroller.action else { throw APIError(message: "scroller: native action missing") }
            guard scroller.target != nil, !NSStringFromSelector(action).isEmpty else {
                throw APIError(message: "scroller: native target missing")
            }
            scroll.contentView.scroll(to: verticalAxis ? NSPoint(x: 0, y: 600) : NSPoint(x: 600, y: 0))
            scroll.reflectScrolledClipView(scroll.contentView)
            let origin = scroll.contentView.bounds.origin
            guard (verticalAxis ? origin.y : origin.x) > 0, scroller.doubleValue > 0 else {
                throw APIError(message: "scroller: position and indicator did not update together")
            }
            scroll.flashScrollers()
        }
        window.setContentSize(NSSize(width: 900, height: 620))
        try await settleWindows()
        guard vertical.contentView.bounds.origin.y > 0 else { throw APIError(message: "scroller: resize lost position") }
        try saveScreenshot(rootContent, to: output.appendingPathComponent("scrollers-\(appearanceName.rawValue).png"))
        evidence.append(["surface": "root", "appearance": appearanceName.rawValue, "scrollViews": views.count,
                         "overlay": true, "positionTracksContent": true, "resizePreservesPosition": true])
    }

    guard let noOverflow = state.scrollViews["root-no-overflow"] else {
        throw APIError(message: "scroller: no-overflow surface missing")
    }
    let noOverflowDocument = noOverflow.documentView?.frame.size ?? .zero
    let noOverflowViewport = noOverflow.contentView.bounds.size
    guard noOverflowDocument.width <= noOverflowViewport.width + 1,
          noOverflowDocument.height <= noOverflowViewport.height + 1 else {
        throw APIError(message: "scroller: no-overflow content unexpectedly exceeds its viewport")
    }
    try assertStyled(noOverflow, label: "root no-overflow")

    guard let hiddenIndicators = state.scrollViews["root-hidden"] else {
        throw APIError(message: "scroller: hidden-indicator surface missing")
    }
    try assertStyled(hiddenIndicators, label: "root hidden-indicator")
    let hiddenIndicatorState = !hiddenIndicators.hasVerticalScroller && !hiddenIndicators.hasHorizontalScroller
        || [hiddenIndicators.verticalScroller, hiddenIndicators.horizontalScroller]
            .compactMap { $0 }.allSatisfy(\.isHidden)
    guard hiddenIndicatorState else {
        throw APIError(message: "scroller: .scrollIndicators(.never) became visible")
    }
    evidence.append(["surface": "root", "noOverflowFitsViewport": true, "neverIndicatorsPreserved": true])

    state.showSheet = true
    try await waitForLayout(phase: "SwiftUI sheet", state: state,
                            requiredWindows: ["sheet"], requiredScrollViews: ["sheet-overflow"]) {
        state.windows["sheet"] != nil && state.scrollViews["sheet-overflow"] != nil
    }
    guard let sheet = state.windows["sheet"] else { throw APIError(message: "scroller: SwiftUI sheet window missing") }
    let sheetScrolls = scrollViews(in: sheet.contentView ?? NSView())
    for scroll in sheetScrolls { try assertStyled(scroll, label: "sheet") }
    let textViews = sheetScrolls.compactMap { $0.documentView as? NSTextView }
    guard textViews.count >= 2,
          textViews.contains(where: { $0.accessibilityLabel() == "Scroller smoke MemoryEditor" }) else {
        throw APIError(message: "scroller: native MemoryEditor and TextEditor surfaces missing")
    }
    try saveScreenshot(sheet, to: output.appendingPathComponent("scrollers-sheet.png"))
    evidence.append(["surface": "sheet", "scrollViews": sheetScrolls.count,
                     "nativeTextEditors": textViews.count, "styled": true])
    state.showSheet = false
    try await settleWindows()

    state.showPopover = true
    try await waitForLayout(phase: "SwiftUI popover", state: state,
                            requiredWindows: ["popover"], requiredScrollViews: ["popover-overflow"]) {
        state.windows["popover"] != nil && state.scrollViews["popover-overflow"] != nil
    }
    guard let popover = state.windows["popover"] else { throw APIError(message: "scroller: SwiftUI popover window missing") }
    let popoverScrolls = scrollViews(in: popover.contentView ?? NSView())
    guard !popoverScrolls.isEmpty else { throw APIError(message: "scroller: popover scroll view missing") }
    for scroll in popoverScrolls { try assertStyled(scroll, label: "popover") }
    try saveScreenshot(popover, to: output.appendingPathComponent("scrollers-popover.png"))
    evidence.append(["surface": "popover", "scrollViews": popoverScrolls.count, "styled": true])
    state.showPopover = false
    try await settleWindows()

    guard let original = state.scrollViews["independent-dynamic"] else {
        throw APIError(message: "scroller: independent window initial scroll view missing")
    }
    try assertStyled(original, label: "independent initial")
    independentWindow.contentView = NSHostingView(rootView: DynamicScrollerFixture(state: state, replacement: true))
    try await waitForLayout(phase: "independent content replacement", state: state,
                            requiredWindows: ["independent"], requiredScrollViews: ["independent-dynamic"],
                            diagnostic: {
        guard let current = state.scrollViews["independent-dynamic"] else { return "replacement capture missing" }
        let documentWidth = current.documentView?.frame.width ?? 0
        let viewportWidth = current.contentView.bounds.width
        return "isNew=\(current !== original), documentWidth=\(documentWidth), viewportWidth=\(viewportWidth)"
    }) {
        guard let current = state.scrollViews["independent-dynamic"] else { return false }
        return current !== original && (current.documentView?.frame.width ?? 0) > current.contentView.bounds.width
    }
    guard let replacement = state.scrollViews["independent-dynamic"] else {
        throw APIError(message: "scroller: replacement scroll view missing")
    }
    try assertStyled(replacement, label: "independent replacement")
    try saveScreenshot(independentWindow, to: output.appendingPathComponent("scrollers-independent.png"))
    evidence.append(["surface": "independent NSWindow/NSHostingView", "replacementWasNew": true,
                     "horizontalOverflow": true, "styled": true])

    try JSONSerialization.data(withJSONObject: ["checks": evidence,
        "replay": "RUSHDINO_SCROLLER_ARTIFACT_DIR=\"$PWD/dist/scrollers\" RUSHDINO_SKIP_RUST=1 ./scripts/build-and-run.sh smoke"],
        options: [.prettyPrinted, .sortedKeys]).write(to: output.appendingPathComponent("verification.json"))
    print("smoke: app-wide subtle scrollers passed; artifacts \(directory)")
}

@MainActor
private func scrollerWindow(size: NSSize, content: some View) -> NSWindow {
    let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                          styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: content)
    window.setContentSize(size)
    return window
}

@MainActor
private func settleWindows() async throws {
    let windows = NSApp.windows
    for window in windows { window.update() }
    try await Task.sleep(for: .milliseconds(120))
    for window in windows { window.contentView?.layoutSubtreeIfNeeded() }
    for window in NSApp.windows { window.update() }
}

@MainActor
private func waitForLayout(phase: String, state: ScrollerSmokeState,
                           requiredWindows: [String] = [], requiredScrollViews: [String] = [],
                           diagnostic: () -> String = { "" }, condition: () -> Bool) async throws {
    for _ in 0..<30 {
        try await settleWindows()
        if condition() { return }
    }
    let missingWindows = requiredWindows.filter { state.windows[$0] == nil }
    let missingScrollViews = requiredScrollViews.filter { state.scrollViews[$0] == nil }
    let details = diagnostic()
    throw APIError(message: "scroller: \(phase) did not finish layout; missing windows=\(missingWindows), missing scroll views=\(missingScrollViews)\(details.isEmpty ? "" : "; \(details)")")
}

@MainActor
private func scrollViews(in view: NSView) -> [NSScrollView] {
    (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(scrollViews)
}

@MainActor
private func assertStyled(_ scroll: NSScrollView, label: String) throws {
    guard scroll.scrollerStyle == .overlay, scroll.autohidesScrollers else {
        throw APIError(message: "scroller: \(label) overlay or auto-hide missing")
    }
    for scroller in [scroll.verticalScroller, scroll.horizontalScroller].compactMap({ $0 }) {
        guard scroller is SubtleScroller, scroller.controlSize == .small else {
            throw APIError(message: "scroller: \(label) native indicator was not styled")
        }
    }
}

@MainActor
private func saveScreenshot(_ window: NSWindow, to url: URL) throws {
    guard let content = window.contentView else { throw APIError(message: "scroller: screenshot window has no content") }
    try saveScreenshot(content, to: url)
}

@MainActor
private func saveScreenshot(_ content: NSView, to url: URL) throws {
    content.layoutSubtreeIfNeeded()
    guard let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) else {
        throw APIError(message: "scroller: screenshot unavailable")
    }
    content.cacheDisplay(in: content.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
        throw APIError(message: "scroller: PNG encoding failed")
    }
    try png.write(to: url)
}

@MainActor
@Observable
private final class ScrollerSmokeState {
    var showSheet = false
    var showPopover = false
    var windows: [String: NSWindow] = [:]
    var scrollViews: [String: NSScrollView] = [:]
}

private struct ScrollerFixture: View {
    @Bindable var state: ScrollerSmokeState

    var body: some View {
        VStack(spacing: 14) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    ScrollerCapture(state: state, scrollKey: "root-vertical")
                    ForEach(0..<100) { index in
                        Text("Workspace item \(index)").frame(maxWidth: .infinity, alignment: .leading)
                    }
                }.padding(24)
            }.frame(height: 180)

            HStack(spacing: 10) {
                ScrollView(.horizontal) {
                    HStack {
                        ScrollerCapture(state: state, scrollKey: "root-horizontal")
                        ForEach(0..<100) { index in Text("Column \(index)").frame(width: 120) }
                    }.padding(12)
                }.frame(width: 460, height: 75)

                ScrollView {
                    VStack {
                        ScrollerCapture(state: state, scrollKey: "root-no-overflow")
                        Text("No overflow").padding(12)
                    }
                }.frame(width: 180, height: 75)

                ScrollView {
                    VStack {
                        ScrollerCapture(state: state, scrollKey: "root-hidden")
                        Text("Hidden indicator").frame(height: 3000)
                    }
                }.frame(width: 180, height: 75).scrollIndicators(.never)
            }

            HStack {
                Button("Show sheet") { state.showSheet = true }
                Button("Show popover") { state.showPopover = true }
            }
            ScrollerCapture(state: state, windowKey: "root")
        }
        .padding(18)
        .foregroundStyle(Theme.text)
        .background(Theme.canvas)
        .sheet(isPresented: $state.showSheet) { ScrollerSheetFixture(state: state) }
        .popover(isPresented: $state.showPopover, arrowEdge: .bottom) { ScrollerPopoverFixture(state: state) }
    }
}

private struct ScrollerSheetFixture: View {
    let state: ScrollerSmokeState
    private let text = (0..<90).map { "Editor line \($0) with enough content to make the native text view scroll." }.joined(separator: "\n")

    var body: some View {
        VStack(spacing: 12) {
            MemoryEditor(text: .constant(text), label: "Scroller smoke MemoryEditor")
                .frame(height: 170)
            TextEditor(text: .constant(text))
                .accessibilityLabel("Scroller smoke TextEditor")
                .frame(height: 170)
            ScrollView {
                VStack {
                    ScrollerCapture(state: state, scrollKey: "sheet-overflow")
                    ForEach(0..<60) { Text("Sheet row \($0)") }
                }
            }.frame(height: 120)
            ScrollerCapture(state: state, windowKey: "sheet")
        }
        .padding(16)
        .frame(width: 620, height: 520)
    }
}

private struct ScrollerPopoverFixture: View {
    let state: ScrollerSmokeState

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                ScrollerCapture(state: state, scrollKey: "popover-overflow")
                ForEach(0..<45) { Text("Popover row \($0)") }
            }.padding(12)
        }
        .frame(width: 330, height: 220)
        .background(ScrollerCapture(state: state, windowKey: "popover"))
    }
}

private struct DynamicScrollerFixture: View {
    let state: ScrollerSmokeState
    var replacement = false

    var body: some View {
        VStack {
            Text("Independent AppKit window")
            if replacement {
                ScrollView(.horizontal) {
                    HStack {
                        ScrollerCapture(state: state, scrollKey: "independent-dynamic")
                        ForEach(0..<80) { Text("Replacement column \($0)").frame(width: 120) }
                    }.padding(12)
                }
                .frame(height: 220)
                .id("replacement")
            } else {
                ScrollView {
                    VStack(alignment: .leading) {
                        ScrollerCapture(state: state, scrollKey: "independent-dynamic")
                        ForEach(0..<90) { Text("Initial row \($0)") }
                    }.padding(12)
                }
                .frame(height: 220)
                .id("initial")
            }
            ScrollerCapture(state: state, windowKey: "independent")
        }
        .padding(16)
        .foregroundStyle(Theme.text)
        .background(Theme.canvas)
    }
}

private struct ScrollerCapture: NSViewRepresentable {
    var state: ScrollerSmokeState
    var windowKey: String?
    var scrollKey: String?

    func makeNSView(context: Context) -> ScrollerCaptureView {
        ScrollerCaptureView { window, scroll in
            if let window, let windowKey { state.windows[windowKey] = window }
            if let scroll, let scrollKey { state.scrollViews[scrollKey] = scroll }
        }
    }

    func updateNSView(_ view: ScrollerCaptureView, context: Context) { view.capture() }
}

@MainActor
private final class ScrollerCaptureView: NSView {
    private let record: (NSWindow?, NSScrollView?) -> Void
    override var intrinsicContentSize: NSSize { NSSize(width: 2, height: 2) }

    init(record: @escaping (NSWindow?, NSScrollView?) -> Void) {
        self.record = record
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        capture()
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        capture()
    }

    func capture() { record(window, enclosingScrollView) }
}
