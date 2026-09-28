import AppKit
import RushDinoCore
import SwiftUI

/// Renders every workspace page, the seeded scenes and the control gallery, dark and light,
/// to `RUSHDINO_PAGES_ARTIFACT_DIR`.
@MainActor
func renderPages() throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let pages: [(String, Selection, Bool)] = Destination.sections.map { ($0.rawValue, .workspace($0), false) }
        + [("settings", .settings, false), ("master-switch-off", .workspace(.plans), true)]
    for scheme in PageScheme.all {
        for (name, selection, masterOff) in pages {
            let store = AppStore()
            store.launching = false
            store.selection = selection
            store.killSwitch = KillSwitchState(engaged: masterOff, changedBy: masterOff ? "operator:desktop" : nil, changedAt: nil)
            try snapshot(RootView(store: store).environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance,
                         size: pageSize, to: output.appendingPathComponent("page-\(name)-\(scheme.name).png"))
        }
        try snapshot(ControlsGallery().environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: nil,
                     to: output.appendingPathComponent("controls-\(scheme.name).png"))
    }
    try renderSeededScenes(output)
    try renderLaunch(output)
    print("smoke: page screenshots \(directory)")
}

private let pageSize = NSSize(width: 1180, height: 720)

private struct PageScheme {
    let name: String
    let colorScheme: ColorScheme
    let appearance: NSAppearance.Name

    static let light = PageScheme(name: "light", colorScheme: .light, appearance: .aqua)
    static let dark = PageScheme(name: "dark", colorScheme: .dark, appearance: .darkAqua)
    static let all = [dark, light]
}

/// Pages filled with pinned records, each at 1x and 2x.
@MainActor
private func renderSeededScenes(_ output: URL) throws {
    let suite = "pages-smoke-\(UUID().uuidString)"
    guard let defaults = UserDefaults(suiteName: suite) else {
        throw APIError(message: "pages: could not isolate view preferences")
    }
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set(HerdViewMode.grid.rawValue, forKey: HerdViewMode.storageKey)

    let chat = try seededChat()
    chat.commandApprovals = [try SeedFixtures.commandApproval()]
    let idle = try seededChat()
    let masterOff = try seededChat()
    masterOff.commandApprovals = [try SeedFixtures.commandApproval()]
    masterOff.approvalQueue = [try SeedFixtures.toolApproval()]
    masterOff.killSwitch = KillSwitchState(engaged: true, changedBy: "operator:desktop", changedAt: "2026-09-28T09:15:00Z")

    let plans = try seededStore()
    plans.selection = .workspace(.plans)
    plans.plans = try SeedFixtures.plans()
    plans.selectedPlanID = SeedFixtures.runningPlanID
    plans.planDetail = try SeedFixtures.planDetail()

    let herd = try seededStore()
    herd.selection = .workspace(.agents)
    herd.agents = try SeedFixtures.agents()
    herd.agentChatVisible = true
    herd.messages = try SeedFixtures.messages()
    herd.composerText = SeedFixtures.composerText

    let editor = try seededStore()
    editor.selection = .workspace(.agents)
    editor.agents = try SeedFixtures.agents()
    editor.selectedAgentID = SeedFixtures.editedAgentID
    editor.agentRuntime = try SeedFixtures.agentRuntime()
    editor.availableSkills = SeedFixtures.availableSkills
    let member = editor.agents.first { $0.id == SeedFixtures.editedAgentID }
    let editorView = AgentDetailView(store: editor, agent: member, editing: true, onEdit: {}, onDone: {}, onDelete: {})
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .tint(Theme.accent)
        .controlKit()

    let scenes: [(String, PageScheme, AnyView, NSSize)] = [
        ("chat-approval", .light, AnyView(RootView(store: chat)), pageSize),
        ("plans-running", .light, AnyView(RootView(store: plans)), pageSize),
        ("herd-docked-chat", .dark, AnyView(RootView(store: herd).defaultAppStorage(defaults)), pageSize),
        ("agent-editor", .light, AnyView(editorView), NSSize(width: 940, height: 1080)),
        ("chat-master-switch-off", .dark, AnyView(RootView(store: masterOff)), pageSize),
        ("chat-idle", .dark, AnyView(RootView(store: idle)), pageSize),
    ]
    for (name, scheme, view, size) in scenes {
        for scale in [1, 2] {
            try snapshot(view.environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: size,
                         scale: CGFloat(scale), to: output.appendingPathComponent("scene-\(name)-\(scheme.name)@\(scale)x.png"))
        }
    }

    // An empty transcript still loading holds the chat blank instead of greeting.
    let loading = try seededStore()
    loading.selection = .workspace(.chat)
    loading.historyLoading = true
    for scheme in PageScheme.all {
        try snapshot(RootView(store: loading).environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance,
                     size: pageSize, to: output.appendingPathComponent("scene-chat-history-loading-\(scheme.name).png"))
    }
}

/// The launch splash at each fill stage and after a failed start, and the dino meter across its range.
@MainActor
private func renderLaunch(_ output: URL) throws {
    for scheme in PageScheme.all {
        for step in [BootStep.server, .conversations, .history, .ready] {
            let store = AppStore()
            store.bootStep = step
            try snapshot(RootView(store: store).environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance,
                         size: pageSize, to: output.appendingPathComponent("launch-\(step)-\(scheme.name).png"))
        }
        let failed = AppStore()
        failed.bootFailure = "rushdino-server exited early with status 1"
        try snapshot(RootView(store: failed).environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance,
                     size: pageSize, to: output.appendingPathComponent("launch-failed-\(scheme.name).png"))
        let meter = HStack(spacing: 24) {
            ForEach([0, 0.25, 0.5, 0.75, 1], id: \.self) { DinoProgress(value: $0, size: 64) }
        }
        .padding(24)
        .background(Theme.canvas)
        try snapshot(meter.environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: nil, scale: 2,
                     to: output.appendingPathComponent("dino-progress-\(scheme.name)@2x.png"))
    }
}

@MainActor
private func seededStore() throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    store.conversations = try SeedFixtures.conversations()
    return store
}

@MainActor
private func seededChat() throws -> AppStore {
    let store = try seededStore()
    store.selection = .workspace(.chat)
    store.messages = try SeedFixtures.messages()
    store.composerText = SeedFixtures.composerText
    return store
}

/// Draws `view` offscreen at `scale` pixels per point; a nil size fits the view's own height.
@MainActor
private func snapshot(_ root: some View, appearance: NSAppearance.Name, size: NSSize?, scale: CGFloat = 1, to url: URL) throws {
    let view = NSHostingView(rootView: root)
    let frame = NSRect(origin: .zero, size: size ?? view.fittingSize)
    view.sizingOptions = []
    let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
    window.appearance = NSAppearance(named: appearance)
    window.contentView = view
    view.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    window.displayIfNeeded()
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: Int(view.bounds.width * scale),
        pixelsHigh: Int(view.bounds.height * scale),
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        throw APIError(message: "pages: could not capture \(url.lastPathComponent)")
    }
    bitmap.size = view.bounds.size
    view.cacheDisplay(in: view.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
        throw APIError(message: "pages: could not encode \(url.lastPathComponent)")
    }
    try png.write(to: url)
}
