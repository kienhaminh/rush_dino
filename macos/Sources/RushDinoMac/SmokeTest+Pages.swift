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
    let pages: [(String, Selection, SettingsSection)] = Destination.sections.map { ($0.rawValue, .workspace($0), .general) }
        + SettingsSection.allCases.map { ("settings-\($0.rawValue)", .settings, $0) }
    for scheme in PageScheme.all {
        for (name, selection, section) in pages {
            let store = AppStore()
            store.launching = false
            store.selection = selection
            store.settingsSection = section
            if selection == .settings {
                store.agentChatVisible = false
                store.settings = SettingsData(config: .object([:]), credentials: .object([:]))
            }
            let root = RootView(store: store).environment(\.colorScheme, scheme.colorScheme)
            try snapshot(root, appearance: scheme.appearance, size: pageSize,
                         to: output.appendingPathComponent("page-\(name)-\(scheme.name).png"))
        }
        try snapshot(ControlsGallery().environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: nil,
                     to: output.appendingPathComponent("controls-\(scheme.name).png"))
        let menuStore = try seededStore()
        for autoPaused in [false, true] {
            menuStore.agents = autoPaused ? try WorkspaceFixtures.team() : []
            let menu = VStack(alignment: .leading) { MenuBarContent(store: menuStore) }
                .padding(12)
                .background(Theme.canvas)
                .foregroundStyle(Theme.text)
                .environment(\.colorScheme, scheme.colorScheme)
            try snapshot(menu, appearance: scheme.appearance, size: NSSize(width: 260, height: 100),
                         to: output.appendingPathComponent("menu-\(autoPaused ? "paused" : "idle")-\(scheme.name).png"))
        }
    }
    try renderSeededScenes(output)
    try renderBrainScenes(output)
    try renderWorkspaceScenes(output)
    try renderOpsScenes(output)
    try renderDinoScenes(output)
    try renderLaunch(output)
    print("smoke: page screenshots \(directory)")
}

/// The trace popup on the smoke's own trace, to `RUSHDINO_PAGES_ARTIFACT_DIR`.
@MainActor
func renderTracePanel(_ browser: TraceBrowser) throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    for scheme in PageScheme.all {
        try snapshot(
            TracePanel(browser: browser, close: {}).controlKit().environment(\.colorScheme, scheme.colorScheme),
            appearance: scheme.appearance, size: NSSize(width: 1240, height: 760),
            to: output.appendingPathComponent("trace-panel-\(scheme.name).png")
        )
    }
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

    let idle = try seededChat()

    let working = try seededChat()
    let liveSteps = [
        ChatMessage(role: .tool, content: "", id: "live-1", liveStep: ToolStep(id: "live-1", name: "read", arguments: .object(["path": .string("release-candidate/notes.md")]), state: .done)),
        ChatMessage(role: .tool, content: "", id: "live-2", liveStep: ToolStep(id: "live-2", name: "exec.process", arguments: .object(["command": .string("cargo test --workspace")]), state: .running)),
    ]
    working.messages.removeLast()
    working.messages.append(ChatMessage(role: .assistant, content: "", id: "a3"))
    working.messages.append(contentsOf: liveSteps)
    working.isSending = true
    working.streamingMessageId = "live-2"
    working.streamingStartedAt = Date().addingTimeInterval(-14)

    let stopped = try seededChat()
    stopped.stoppedMessageIDs = ["a3"]
    stopped.messages.removeLast()
    stopped.messages.append(ChatMessage(role: .assistant, content: "Running `cargo test --workspace` next.", id: "a3"))
    stopped.messages.append(ChatMessage(role: .tool, content: "", id: "stop-1", liveStep: ToolStep(id: "stop-1", name: "grep", state: .done)))

    let errored = try seededStore()
    errored.selection = .workspace(.chat)
    errored.error = AppStore.executionOfflineMessage

    let failed = try seededChat()
    failed.messages.removeLast(2)
    failed.messages.append(try SeedFixtures.unansweredUserMessage())

    let dock = try seededStore()
    dock.selection = .workspace(.learning)
    dock.messages = try SeedFixtures.messages()
    dock.agentChatVisible = true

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
        ("herd-docked-chat", .dark, AnyView(RootView(store: herd).defaultAppStorage(defaults)), pageSize),
        ("agent-editor", .light, AnyView(editorView), NSSize(width: 940, height: 1080)),
        ("chat-idle", .dark, AnyView(RootView(store: idle)), pageSize),
        ("chat-working", .light, AnyView(RootView(store: working)), pageSize),
        ("chat-stopped", .dark, AnyView(RootView(store: stopped)), pageSize),
        ("chat-failed", .light, AnyView(RootView(store: failed)), pageSize),
        ("chat-error", .light, AnyView(RootView(store: errored)), pageSize),
        ("dock-open", .light, AnyView(RootView(store: dock)), pageSize),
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

    // Automatic Epoch refresh never adds an action to the composer.
    let epochChat = try seededChat()
    for pending in [true, false] {
        epochChat.pendingPromptChanges = pending
        epochChat.conversationEpochId = pending ? "epoch-before-refresh" : "epoch-after-refresh"
        let state = pending ? "pending" : "settled"
        for scheme in PageScheme.all {
            try snapshot(RootView(store: epochChat).environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance,
                         size: pageSize, to: output.appendingPathComponent("scene-chat-epoch-\(state)-\(scheme.name).png"))
        }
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
func seededStore() throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.conversations = try SeedFixtures.conversations()
    return store
}

@MainActor
func seededChat() throws -> AppStore {
    let store = try seededStore()
    store.selection = .workspace(.chat)
    store.messages = try SeedFixtures.messages()
    store.composerText = SeedFixtures.composerText
    return store
}

/// Draws `view` offscreen at `scale` pixels per point; a nil size fits the view's own height.
@MainActor
func snapshot(_ root: some View, appearance: NSAppearance.Name, size: NSSize?, scale: CGFloat = 1, to url: URL) throws {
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
