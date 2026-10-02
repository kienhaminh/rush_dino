import AppKit
import RushDinoCore
import SceneKit
import SwiftUI

/// Renders every workspace page, the seeded scenes and the control gallery, dark and light,
/// to `RUSHDINO_PAGES_ARTIFACT_DIR`.
@MainActor
func renderPages() throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    let telegramMetricsFixture = try channelMetricsScreenshotReport()
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    try renderPagePanelBoundaries(output)
    try renderIconCatalog(output)
    try renderReviewStates(output)
    let pages: [(String, Selection, Bool)] = Destination.sections.map { ($0.rawValue, .workspace($0), false) }
        + [("settings", .settings, false), ("telegram", .telegramChannel, false),
           ("master-switch-off", .workspace(.plans), true)]
    for scheme in PageScheme.all {
        for (name, selection, masterOff) in pages {
            let store = AppStore()
            store.launching = false
            store.selection = selection
            if selection == .settings || selection == .telegramChannel {
                store.workspaceSidebarVisible = true
                store.settings = SettingsData(
                    config: try JSONDecoder().decode(JSONValue.self, from: Data(#"{"telegram":{"enabled":false,"allowed_user_ids":[],"allowed_group_ids":[],"group_response_mode":"selective","group_cooldown_secs":60}}"#.utf8)),
                    credentials: .object([:])
                )
            }
            store.killSwitch = KillSwitchState(engaged: masterOff, changedBy: masterOff ? "operator:desktop" : nil, changedAt: nil)
            let root = RootView(store: store).environment(\.colorScheme, scheme.colorScheme)
            if selection == .telegramChannel {
                try snapshot(
                    root.environment(\.telegramMetricsFixture, telegramMetricsFixture),
                    appearance: scheme.appearance,
                    size: pageSize,
                    to: output.appendingPathComponent("page-\(name)-\(scheme.name).png")
                )
            } else {
                try snapshot(root, appearance: scheme.appearance, size: pageSize,
                             to: output.appendingPathComponent("page-\(name)-\(scheme.name).png"))
            }
        }
        try snapshot(ControlsGallery().environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: nil,
                     to: output.appendingPathComponent("controls-\(scheme.name).png"))
    }
    try renderSidebarRouting(output)
    try renderResponsiveSidebarMatrix(output)
    try renderSeededScenes(output)
    try renderLaunch(output)
    print("smoke: page screenshots \(directory)")
}

private let pageSize = NSSize(width: 1180, height: 780)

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
    let telegramMetricsFixture = try channelMetricsScreenshotReport()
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
    herd.workspaceSidebarVisible = true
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

    let telegram = try seededStore()
    telegram.selection = .telegramChannel
    telegram.settings = SettingsData(
        config: try JSONDecoder().decode(JSONValue.self, from: Data(#"{"telegram":{"enabled":false,"allowed_user_ids":[],"allowed_group_ids":[],"group_response_mode":"selective","group_cooldown_secs":60}}"#.utf8)),
        credentials: .object([:])
    )
    let telegramSaved = try seededStore()
    telegramSaved.selection = .telegramChannel
    telegramSaved.settings = SettingsData(
        config: telegram.settings?.config,
        credentials: .object([CredentialKey.telegramBotToken.rawValue: .string("***")])
    )
    let telegramFull = try seededStore()
    telegramFull.selection = .telegramChannel
    telegramFull.workspaceSidebarVisible = true
    telegramFull.settings = telegram.settings

    let graphFacts = try JSONDecoder().decode([BrainFact].self, from: Data(#"""
    [
      {"id":"graph-1","subject":"RushDino","predicate":"has_project","object":"Website","confidence":0.98,"support_count":3,"last_seen_at":"2026-10-02T09:00:00Z","evidence":["Website belongs to RushDino."]},
      {"id":"graph-2","subject":"Website","predicate":"uses","object":"SwiftUI","confidence":0.62,"support_count":1,"last_seen_at":"2026-10-02T09:00:00Z","evidence":["Unconfirmed technology choice."]},
      {"id":"graph-3","subject":"RushDino","predicate":"uses","object":"SwiftUI","confidence":0.99,"support_count":5,"last_seen_at":"2026-10-02T09:00:00Z","evidence":["The native app uses SwiftUI."]}
    ]
    """#.utf8))
    let graphView = KnowledgeGraphView(facts: graphFacts, selectedFactID: "graph-1", onSelectFact: { _ in })
    let scenes: [(String, PageScheme, AnyView, NSSize)] = [
        ("knowledge-graph", .light, AnyView(graphView), pageSize),
        ("knowledge-graph", .dark, AnyView(graphView), pageSize),
        ("brain-facts-panel", .light, AnyView(BrainView(store: idle, section: .constant(.graph))), pageSize),
        ("chat-approval", .light, AnyView(RootView(store: chat)), pageSize),
        ("plans-running", .light, AnyView(RootView(store: plans)), pageSize),
        ("herd-docked-chat", .dark, AnyView(RootView(store: herd).defaultAppStorage(defaults)), pageSize),
        ("agent-editor", .light, AnyView(editorView), NSSize(width: 940, height: 1080)),
        ("chat-master-switch-off", .dark, AnyView(RootView(store: masterOff)), pageSize),
        ("chat-idle", .dark, AnyView(RootView(store: idle)), pageSize),
        ("telegram-docked-chat", .light, AnyView(
            RootView(store: telegram).environment(\.telegramMetricsFixture, telegramMetricsFixture)
        ), pageSize),
        ("telegram-metrics-docked-dark", .dark, AnyView(
            RootView(store: telegram).environment(\.telegramMetricsFixture, telegramMetricsFixture)
        ), pageSize),
        ("telegram-metrics-full", .light, AnyView(
            RootView(store: telegramFull).environment(\.telegramMetricsFixture, telegramMetricsFixture)
        ), NSSize(width: 1180, height: 2600)),
        ("telegram-metrics-wide", .light, AnyView(
            RootView(store: telegramFull).environment(\.telegramMetricsFixture, telegramMetricsFixture)
        ), NSSize(width: 1440, height: 720)),
        ("telegram-metrics-narrow", .light, AnyView(
            RootView(store: telegramFull).environment(\.telegramMetricsFixture, telegramMetricsFixture)
        ), NSSize(width: 720, height: 1300)),
        ("telegram-saved-token", .light, AnyView(
            RootView(store: telegramSaved)
                .environment(\.telegramMetricsFixture, telegramMetricsFixture)
                .environment(\.telegramChannelPreviewSection, .connection)
        ), pageSize),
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

private func channelMetricsScreenshotReport() throws -> ChannelMetricsResponse {
    func totals(
        received: Int,
        replies: Int,
        conversations: Int,
        participants: Int,
        direct: Int,
        proactive: Int,
        silent: Int,
        failed: Int,
        pending: Int,
        awaitingApproval: Int,
        awaitingInput: Int,
        tokens: Int,
        calls: Int,
        cost: Any
    ) -> [String: Any] {
        [
            "receivedMessages": received,
            "replies": replies,
            "activeConversations": conversations,
            "activeParticipants": participants,
            "directReplies": direct,
            "proactiveReplies": proactive,
            "silentTurns": silent,
            "cooldownSkips": 7,
            "mentionsOnlySkips": 4,
            "failedRuns": failed,
            "pendingReplies": pending,
            "retryingReplies": 1,
            "cancelledReplies": 2,
            "runningRuns": 2,
            "awaitingApproval": awaitingApproval,
            "awaitingInput": awaitingInput,
            "promptTokens": tokens,
            "completionTokens": max(0, tokens / 4),
            "cacheReadTokens": max(0, tokens / 3),
            "llmCalls": calls,
            "unpricedCalls": 3,
            "subscriptionCalls": 5,
            "estimatedCostUsd": cost,
            "avgResponseMs": 2120.5,
            "p95ResponseMs": 4820.0,
            "avgQueueMs": 362.0,
            "avgProcessingMs": 1684.0,
            "avgDeliveryMs": 74.5,
        ]
    }

    let channelTotals = totals(
        received: 126, replies: 93, conversations: 12, participants: 47,
        direct: 61, proactive: 32, silent: 13, failed: 2, pending: 3,
        awaitingApproval: 1, awaitingInput: 1, tokens: 34_512, calls: 161, cost: 0.08472
    )
    let connection: [String: Any] = [
            "state": "connected",
            "botUsername": "rushdino_assistant",
            "lastReceivedAt": "2026-09-28T10:22:45.184Z",
            "lastSentAt": "2026-09-28T10:23:14.482Z",
            "disconnects": 2,
            "lastError": NSNull(),
    ]
    let timeline: [[String: Any]] = [
        ["bucket": "2026-09-28T01:00", "receivedMessages": 4, "replies": 2, "totalTokens": 1480, "estimatedCostUsd": 0.0034, "unpricedCalls": 0, "subscriptionCalls": 0],
        ["bucket": "2026-09-28T05:00", "receivedMessages": 12, "replies": 8, "totalTokens": 3310, "estimatedCostUsd": 0.0087, "unpricedCalls": 1, "subscriptionCalls": 0],
        ["bucket": "2026-09-28T09:00", "receivedMessages": 26, "replies": 19, "totalTokens": 8140, "estimatedCostUsd": NSNull(), "unpricedCalls": 1, "subscriptionCalls": 2],
        ["bucket": "2026-09-28T13:00", "receivedMessages": 18, "replies": 14, "totalTokens": 6500, "estimatedCostUsd": 0.0198, "unpricedCalls": 0, "subscriptionCalls": 1],
        ["bucket": "2026-09-28T17:00", "receivedMessages": 0, "replies": 0, "totalTokens": 0, "estimatedCostUsd": 0.0, "unpricedCalls": 0, "subscriptionCalls": 0],
        ["bucket": "2026-09-28T21:00", "receivedMessages": 0, "replies": 0, "totalTokens": 0, "estimatedCostUsd": 0.0, "unpricedCalls": 0, "subscriptionCalls": 0],
    ]
    let conversations: [[String: Any]] = [
            [
                "id": "telegram-private-linh", "title": "Linh", "kind": "private",
                "lastReceivedAt": "2026-09-28T10:22:45.184Z",
                "lastSentAt": "2026-09-28T10:23:14.482Z",
                "lastError": NSNull(),
                "totals": totals(received: 43, replies: 34, conversations: 1, participants: 1, direct: 27, proactive: 7, silent: 4, failed: 0, pending: 0, awaitingApproval: 0, awaitingInput: 0, tokens: 11_240, calls: 52, cost: 0.031),
            ],
            [
                "id": "telegram-group-launch", "title": "Launch room", "kind": "group",
                "lastReceivedAt": "2026-09-28T09:48:03.000Z",
                "lastSentAt": "2026-09-28T09:49:11.000Z",
                "lastError": NSNull(),
                "totals": totals(received: 58, replies: 38, conversations: 1, participants: 35, direct: 20, proactive: 18, silent: 7, failed: 2, pending: 2, awaitingApproval: 1, awaitingInput: 0, tokens: 16_880, calls: 79, cost: 0.0402),
            ],
            [
                "id": "telegram-topic-support", "title": "Support · day shift", "kind": "topic",
                "lastReceivedAt": "2026-09-28T08:20:00.000Z",
                "lastSentAt": "2026-09-28T08:22:04.000Z",
                "lastError": "Telegram delivery retried once",
                "totals": totals(received: 25, replies: 21, conversations: 1, participants: 11, direct: 14, proactive: 7, silent: 2, failed: 0, pending: 1, awaitingApproval: 0, awaitingInput: 1, tokens: 6_392, calls: 30, cost: 0.0135),
            ],
    ]
    let models: [[String: Any]] = [
        ["provider": "anthropic", "model": "claude-sonnet", "calls": 116, "promptTokens": 25_400, "completionTokens": 6_200, "cacheReadTokens": 9_800, "estimatedCostUsd": 0.06512, "unpricedCalls": 0, "subscriptionCalls": 2],
        ["provider": "openai", "model": "gpt-5-mini", "calls": 43, "promptTokens": 9_112, "completionTokens": 1_924, "cacheReadTokens": 2_200, "estimatedCostUsd": 0.0196, "unpricedCalls": 1, "subscriptionCalls": 3],
        ["provider": "local", "model": "experimental-router", "calls": 2, "promptTokens": 0, "completionTokens": 0, "cacheReadTokens": 0, "estimatedCostUsd": NSNull(), "unpricedCalls": 2, "subscriptionCalls": 0],
    ]
    let payload: [String: Any] = [
        "range": "24h",
        "bucketUnit": "hour",
        "since": "2026-09-27T01:00:00Z",
        "generatedAt": "2026-09-28T10:23:14.482Z",
        "connection": connection,
        "totals": channelTotals,
        "timeline": timeline,
        "conversations": conversations,
        "models": models,
    ]
    let data = try JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
    return try JSONDecoder().decode(ChannelMetricsResponse.self, from: data)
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
func snapshot(_ root: some View, appearance: NSAppearance.Name, size: NSSize?, scale: CGFloat = 1, to url: URL) throws {
    let view = NSHostingView(rootView: root)
    let frame = NSRect(origin: .zero, size: size ?? view.fittingSize)
    view.sizingOptions = []
    let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    defer { window.close() }
    window.appearance = NSAppearance(named: appearance)
    window.contentView = view
    view.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    window.displayIfNeeded()
    let sceneCaptures = captureSceneViews(in: view)
    defer { sceneCaptures.forEach { $0.removeFromSuperview() } }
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

@MainActor
private func captureSceneViews(in view: NSView) -> [NSImageView] {
    if let scene = view as? SCNView {
        let capture = NSImageView(frame: scene.bounds)
        capture.image = scene.snapshot()
        capture.imageScaling = .scaleAxesIndependently
        scene.addSubview(capture)
        return [capture]
    }
    return view.subviews.flatMap { captureSceneViews(in: $0) }
}

@MainActor
private func renderSidebarRouting(_ output: URL) throws {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.messages = try SeedFixtures.messages()
    store.composerText = "Keep this Main Agent draft"
    let history = store.messages
    let socket = store.socket
    let main = store.selectedConversationID
    let selections = Destination.sections.map { Selection.workspace($0) } + [.telegramChannel, .telegramConversation("source-history"), .project("sidebar-project")]
    var exercised: [String] = []
    for selection in selections {
        store.selection = selection
        guard store.hasWorkspaceSelection, store.workspaceSidebarVisible else {
            throw APIError(message: "sidebar routing: selecting a menu did not open the existing panel")
        }
        let root = RootView(store: store).environment(\.colorScheme, .dark)
        try snapshot(root, appearance: .darkAqua, size: pageSize,
                     to: output.appendingPathComponent("routing-\(exercised.count).png"))
        guard store.messages == history, store.composerText == "Keep this Main Agent draft",
              store.selectedConversationID == main, store.socket === socket else {
            throw APIError(message: "sidebar routing: menu navigation changed Main chat")
        }
        store.toggleRightSidebar()
        guard !store.workspaceSidebarVisible else { throw APIError(message: "sidebar routing: close failed") }
        store.selection = selection
        guard store.workspaceSidebarVisible else { throw APIError(message: "sidebar routing: same menu did not reopen") }
        store.floatingChatExpanded = true
        guard store.floatingChatExpanded, store.sidebarVisible else {
            throw APIError(message: "sidebar routing: expansion hid left navigation")
        }
        try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                     size: pageSize, to: output.appendingPathComponent("routing-expanded-\(exercised.count).png"))
        store.revealMainChat()
        guard store.floatingChatExpanded, store.selection == selection,
              store.messages == history, store.composerText == "Keep this Main Agent draft",
              store.selectedConversationID == main, store.socket === socket else {
            throw APIError(message: "sidebar routing: floating chat lost Main conversation")
        }
        store.openSettings()
        guard store.isShowingSettings, !store.hasWorkspaceSelection else {
            throw APIError(message: "settings screen: Settings did not leave the right panel")
        }
        store.toggleRightSidebar()
        guard store.isShowingSettings else { throw APIError(message: "settings screen: panel toggle left Settings") }
        store.closeSettings()
        guard store.selection == selection, store.floatingChatExpanded,
              store.messages == history, store.composerText == "Keep this Main Agent draft",
              store.selectedConversationID == main, store.socket === socket else {
            throw APIError(message: "settings screen: returning lost the workspace or Main chat")
        }
        store.floatingChatExpanded = false
        guard !store.floatingChatExpanded, store.workspaceSidebarVisible, store.selection == selection else {
            throw APIError(message: "sidebar routing: restore changed the selected menu")
        }
        exercised.append(String(describing: selection))
    }
    store.openSettings()
    store.settings = SettingsData(config: .object([:]), credentials: .object([:]))
    store.codingAgents = []
    try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: pageSize, to: output.appendingPathComponent("settings-dedicated-screen.png"))
    try snapshot(RootView(store: store).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 900, height: 620), to: output.appendingPathComponent("settings-dedicated-small.png"))
    store.closeSettings()
    store.openMainChat()
    store.openSettings()
    store.openSettings()
    store.closeSettings()
    guard !store.isShowingSettings, !store.hasWorkspaceSelection,
          store.messages == history, store.composerText == "Keep this Main Agent draft" else {
        throw APIError(message: "settings screen: repeated Settings navigation lost the Main view")
    }
    store.selection = .workspace(.brain)
    store.floatingChatExpanded.toggle()
    try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: NSSize(width: 900, height: 620), to: output.appendingPathComponent("routing-brain-small.png"))
    store.floatingChatExpanded.toggle()
    store.selection = .workspace(.plans)
    try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: NSSize(width: 900, height: 620), to: output.appendingPathComponent("routing-small-window.png"))
    store.floatingChatExpanded.toggle()
    store.floatingChatExpanded = true
    try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: NSSize(width: 900, height: 620), to: output.appendingPathComponent("routing-expanded-small.png"))
    store.sidebarVisible = false
    try snapshot(RootView(store: store).environment(\.colorScheme, .light), appearance: .aqua,
                 size: pageSize, to: output.appendingPathComponent("routing-expanded-hidden-nav.png"))
    store.toggleRightSidebar()
    store.sidebarVisible = true
    store.showDecisions()
    guard !store.hasWorkspaceSelection, store.decisionsVisible, store.messages == history,
          store.composerText == "Keep this Main Agent draft" else {
        throw APIError(message: "sidebar routing: Decisions changed Main chat")
    }
    try JSONSerialization.data(withJSONObject: ["menus": exercised, "sameMainConversation": true,
        "historyPreserved": true, "draftPreserved": true, "closeAndReopen": true, "decisionsAccessible": true, "expandAndRestore": true, "floatingMainChat": true, "leftNavigationPreserved": true, "dedicatedSettingsScreen": true, "settingsReturnPreservesWorkspace": true],
        options: [.prettyPrinted, .sortedKeys]).write(to: output.appendingPathComponent("sidebar-routing.json"))
}

@MainActor
private func renderResponsiveSidebarMatrix(_ output: URL) throws {
    let menus: [(name: String, title: String, selection: Selection)] = [
        ("plans", "Plans", .workspace(.plans)),
        ("automations", "Automations", .workspace(.automations)),
        ("project", "Project", .project("responsive-project")),
        ("metrics", "Metrics", .workspace(.metrics)),
        ("machine", "Machine", .workspace(.machine)),
        ("herd", "The Herd", .workspace(.agents)),
        ("brain", "Brain", .workspace(.brain)),
        ("experiments", "Experiments", .workspace(.experiments)),
    ]
    let windowWidths: [CGFloat] = [900, 1180, 1600]
    var screenshots: [[String: Any]] = []

    for menu in menus {
        for windowWidth in windowWidths {
            for expanded in [false, true] {
                let store = try responsiveStore(for: menu.name, selection: menu.selection)
                if expanded { store.floatingChatExpanded.toggle() }
                guard store.selection == menu.selection, store.hasWorkspaceSelection,
                      store.workspaceSidebarVisible, store.floatingChatExpanded == expanded,
                      store.sidebarVisible else {
                    throw APIError(message: "responsive sidebar: menu routing or expansion failed for \(menu.title)")
                }
                if menu.name == "metrics" {
                    guard store.metricsReport?.timeline.count == 7, store.metricsReport?.models.count == 2 else {
                        throw APIError(message: "responsive sidebar: Metrics report fixture is incomplete")
                    }
                } else if menu.name == "experiments" {
                    guard store.experiments.selectedID == "responsive-experiment",
                          store.experiments.view?.activeVariants.count == 2 else {
                        throw APIError(message: "responsive sidebar: selected Experiment fixture is incomplete")
                    }
                }
                let history = store.messages
                let draft = store.composerText
                let mainConversation = store.selectedConversationID
                let socket = store.socket
                for scheme in PageScheme.all {
                    let filename = "responsive-\(menu.name)-\(Int(windowWidth))-\(expanded ? "expanded" : "normal")-\(scheme.name).png"
                    let root = RootView(store: store)
                        .environment(\.colorScheme, scheme.colorScheme)
                        .transaction { transaction in
                            transaction.animation = nil
                            transaction.disablesAnimations = true
                        }
                    try snapshot(
                        root,
                        appearance: scheme.appearance,
                        size: NSSize(width: windowWidth, height: 720),
                        to: output.appendingPathComponent(filename)
                    )
                    guard store.selection == menu.selection, store.workspaceSidebarVisible,
                          store.floatingChatExpanded == expanded, store.sidebarVisible,
                          store.messages == history, store.composerText == draft,
                          store.selectedConversationID == mainConversation, store.socket === socket else {
                        throw APIError(message: "responsive sidebar: screenshot rendering changed Main chat or menu state for \(menu.title)")
                    }
                    screenshots.append([
                        "menu": menu.name,
                        "title": menu.title,
                        "windowWidth": Int(windowWidth),
                        "chatState": expanded ? "expanded" : "collapsed",
                        "appearance": scheme.name,
                        "screenshot": filename,
                        "sameMainConversation": true,
                        "historyPreserved": true,
                        "draftPreserved": true,
                        "leftNavigationVisible": true,
                    ])
                }
            }
        }
    }

    let activeResponseResize = try renderActiveResponseResize(output)
    let compactPanelScreenshots = try renderCompactPanelScreenshots(output)

    let artifact: [String: Any] = [
        "schemaVersion": 1,
        "windowWidths": windowWidths.map { Int($0) },
        "leftNavigationWidth": 236,
        "menus": menus.map { ["id": $0.name, "title": $0.title] },
        "screenshots": screenshots,
        "assertions": [
            "selectedMenuOpensWorkspace",
            "workspaceWithCollapsedAndExpandedChatAtThreeWindowWidths",
            "sameMainConversationHistoryAndDraftSurviveRendering",
            "leftNavigationRemainsVisibleWhenExpanded",
            "metricsReportExercisesChartsAndSummaryHeader",
            "selectedExperimentExercisesVariantDetailAndRunPanel",
            "activeResponseRemainsExpandedAcrossWindowResize",
            "selectedPagesAdaptToA420PointRightPanel",
        ],
        "seededContent": [
            "metrics": "Seven daily buckets across two models and three tools.",
            "experiments": "One selected Experiment with two active Variants and the Run an input panel.",
        ],
        "activeResponseResize": activeResponseResize,
        "compactPanelScreenshots": compactPanelScreenshots,
        "nativeReviewChecks": [
            "At 900 points, confirm Main Agent floats over the selected page and the right panel remains usable.",
            "At 1180 points, confirm the selected page fills the content panel and chat floats above it.",
            "At 1600 points, confirm the selected content remains readable across the full panel.",
            "Across normal and expanded captures, confirm the right panel never covers the left navigation.",
            "During the 1600-to-900 active-response capture, confirm Main Agent stays expanded over Automations.",
            "At 420 points of right-panel content, confirm Metrics, Machine, Project, Plans, Experiments, and Brain remain usable.",
            "Resize the live app through these widths and confirm controls remain reachable without horizontal scrolling.",
        ],
    ]
    try JSONSerialization.data(withJSONObject: artifact, options: [.prettyPrinted, .sortedKeys])
        .write(to: output.appendingPathComponent("responsive-sidebar-matrix.json"))
}

@MainActor
private func renderCompactPanelScreenshots(_ output: URL) throws -> [[String: Any]] {
    let menus: [(name: String, title: String, selection: Selection)] = [
        ("metrics", "Metrics", .workspace(.metrics)),
        ("machine", "Machine", .workspace(.machine)),
        ("project", "Project", .project("responsive-project")),
        ("plans", "Plans", .workspace(.plans)),
        ("experiments", "Experiments", .workspace(.experiments)),
        ("brain", "Brain", .workspace(.brain)),
    ]
    var captures: [[String: Any]] = []
    for menu in menus {
        let store = try responsiveStore(for: menu.name, selection: menu.selection)
        let history = store.messages
        let draft = store.composerText
        let conversation = store.selectedConversationID
        let brainSection = Binding.constant(BrainSection.memory)
        let panel = MainAgentChatPanel(
            store: store,
            brainSection: brainSection,
            floatingChat: false
        ) {
            responsivePanelContent(for: menu.name, store: store, brainSection: brainSection)
        }
        .environment(\.colorScheme, .dark)
        .transaction { transaction in
            transaction.animation = nil
            transaction.disablesAnimations = true
        }
        let filename = "responsive-compact-panel-\(menu.name)-420.png"
        try snapshot(panel, appearance: .darkAqua, size: NSSize(width: 420, height: 720),
                     to: output.appendingPathComponent(filename))
        guard store.selection == menu.selection, store.workspaceSidebarVisible,
              store.messages == history, store.composerText == draft,
              store.selectedConversationID == conversation else {
            throw APIError(message: "responsive sidebar: 420pt panel changed state for \(menu.title)")
        }
        captures.append([
            "menu": menu.name,
            "title": menu.title,
            "contentWidth": 420,
            "screenshot": filename,
            "selectionPreserved": true,
            "mainHistoryAndDraftPreserved": true,
        ])
    }
    return captures
}

@MainActor
@ViewBuilder
private func responsivePanelContent(
    for menu: String,
    store: AppStore,
    brainSection: Binding<BrainSection>
) -> some View {
    switch menu {
    case "metrics": MetricsView(store: store)
    case "machine": MachineView(store: store)
    case "project": ProjectWorkspaceView(store: store, projectID: "responsive-project")
    case "plans": PlansView(store: store)
    case "experiments": ExperimentsView(store: store)
    case "brain": BrainView(store: store, section: brainSection)
    default: EmptyView()
    }
}

@MainActor
private func renderActiveResponseResize(_ output: URL) throws -> [String: Any] {
    let store = try responsiveStore(for: "automations", selection: .workspace(.automations))
    let mainHistory = store.messages
    let mainDraft = store.composerText
    let mainConversation = store.selectedConversationID
    let socket = store.socket
    let wideWidth: CGFloat = 1600
    let narrowWidth: CGFloat = 900
    let windowHeight: CGFloat = 720
    guard !store.floatingChatExpanded else {
        throw APIError(message: "responsive resize: chat did not start collapsed")
    }

    let observation = ResponsiveResizeObservation()
    let root = RootView(store: store)
        .environment(\.colorScheme, .dark)
        .background {
            GeometryReader { geometry in
                Color.clear
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { observation.size = $0 }
            }
        }
        .overlay {
            ResponsiveSendingProbe(store: store, observation: observation)
                .frame(width: 0, height: 0)
        }
        .transaction { transaction in
            transaction.animation = nil
            transaction.disablesAnimations = true
        }
    let hosted = NSHostingView(rootView: root)
    hosted.sizingOptions = []
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: wideWidth, height: windowHeight),
        styleMask: .borderless,
        backing: .buffered,
        defer: false
    )
    window.isReleasedWhenClosed = false
    defer { window.close() }
    window.appearance = NSAppearance(named: .darkAqua)
    window.contentView = hosted
    try waitForResponsiveLayout(window, hosted: hosted, context: "wide layout") {
        observation.size.map { abs($0.width - wideWidth) < 1 && abs($0.height - windowHeight) < 1 } == true
    }
    guard !store.floatingChatExpanded else {
        throw APIError(message: "responsive resize: idle chat expanded unexpectedly")
    }

    store.isSending = true
    try waitForResponsiveLayout(window, hosted: hosted, context: "active response while wide") {
        observation.sending == true && store.floatingChatExpanded
    }

    window.setContentSize(NSSize(width: narrowWidth, height: windowHeight))
    try waitForResponsiveLayout(window, hosted: hosted, context: "active response after resize") {
        observation.size.map { abs($0.width - narrowWidth) < 1 && abs($0.height - windowHeight) < 1 } == true
            && store.floatingChatExpanded
    }
    guard store.selection == .workspace(.automations), store.isSending,
          store.workspaceSidebarVisible, store.sidebarVisible,
          store.messages == mainHistory, store.composerText == mainDraft,
          store.selectedConversationID == mainConversation, store.socket === socket else {
        throw APIError(message: "responsive resize: floating Main chat lost the selected menu or active conversation")
    }

    let screenshot = "responsive-active-response-1600-to-900.png"
    try captureHostedView(hosted, to: output.appendingPathComponent(screenshot))
    return [
        "transition": "1600pt-to-900pt-floating",
        "menu": "automations",
        "sameWindowAndHostedView": true,
        "sendingExpandsChat": true,
        "chatExpandedAfterResize": true,
        "sameMainConversation": true,
        "historyPreserved": true,
        "draftPreserved": true,
        "screenshot": screenshot,
    ]
}

@MainActor
private func waitForResponsiveLayout<Content: View>(
    _ window: NSWindow,
    hosted: NSHostingView<Content>,
    context: String,
    until condition: () -> Bool
) throws {
    let deadline = Date().addingTimeInterval(1.5)
    while Date() < deadline {
        hosted.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        if condition() { return }
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
    }
    throw APIError(message: "responsive resize: timed out waiting for \(context)")
}

@MainActor
private func captureHostedView<Content: View>(_ hosted: NSHostingView<Content>, to url: URL) throws {
    hosted.layoutSubtreeIfNeeded()
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: Int(hosted.bounds.width),
        pixelsHigh: Int(hosted.bounds.height),
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        throw APIError(message: "responsive resize: could not capture \(url.lastPathComponent)")
    }
    bitmap.size = hosted.bounds.size
    hosted.cacheDisplay(in: hosted.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
        throw APIError(message: "responsive resize: could not encode \(url.lastPathComponent)")
    }
    try png.write(to: url)
}

@MainActor
private final class ResponsiveResizeObservation {
    var size: CGSize?
    var sending: Bool?
}

@MainActor
private struct ResponsiveSendingProbe: View {
    @Bindable var store: AppStore
    let observation: ResponsiveResizeObservation

    var body: some View {
        Color.clear.onChange(of: store.isSending, initial: true) { _, sending in
            observation.sending = sending
        }
    }
}

@MainActor
private func responsiveStore(for menu: String, selection: Selection) throws -> AppStore {
    let store = try seededStore()
    store.selection = selection
    store.workspaceSidebarVisible = true
    store.messages = try SeedFixtures.messages()
    store.composerText = "Keep this Main Agent draft"

    switch menu {
    case "plans":
        store.plans = try SeedFixtures.plans()
        store.selectedPlanID = SeedFixtures.runningPlanID
        store.planDetail = try SeedFixtures.planDetail()
    case "project":
        let project = try decodeResponsiveFixture(ProjectSummary.self, """
        {"id":"responsive-project","name":"Responsive Project","description":"A seeded project page for window sizing.","path":"/tmp/responsive-project","planCount":1,"folders":[],"createdAt":"2026-09-28T08:00:00Z","updatedAt":"2026-09-28T09:00:00Z"}
        """)
        store.projects = [project]
        store.projectDetail = ProjectDetail(project: project, plans: try SeedFixtures.plans())
    case "automations":
        store.cronJobs = [try decodeResponsiveFixture(CronJob.self, """
        {"id":"responsive-cron","name":"Weekday release checks","schedule":{"kind":"cron","expr":"0 9 * * 1-5"},"target":{},"enabled":false,"state":"paused","lastError":"The last check needs operator review."}
        """)]
    case "metrics":
        store.metricsReport = try responsiveMetricsReport()
    case "machine":
        store.machineStatus = try decodeResponsiveFixture(MachineStatus.self, """
        {"collectedAt":"2026-09-28T09:00:00Z","host":{"os":"macOS","cores":8,"loadAverage":[2.4,1.8,1.2],"uptimeSecs":86400},"memory":{"totalBytes":17179869184,"usedBytes":9663676416},"disk":{"path":"/","totalBytes":1000000000000,"availableBytes":420000000000},"processes":{"topCpu":[{"pid":101,"name":"rushdino-server","cpuPercent":8.4,"memoryBytes":536870912}],"topMemory":[{"pid":102,"name":"Safari","cpuPercent":1.2,"memoryBytes":1073741824}]},"cleanupTargets":[]}
        """)
    case "herd":
        store.agents = try SeedFixtures.agents()
        store.selectedAgentID = SeedFixtures.editedAgentID
    case "experiments":
        try seedResponsiveExperiment(store.experiments)
    default:
        break
    }
    return store
}

private func decodeResponsiveFixture<T: Decodable>(_ type: T.Type, _ source: String) throws -> T {
    try JSONDecoder().decode(type, from: Data(source.utf8))
}

private func responsiveMetricsReport() throws -> MetricsResponse {
    let points: [(bucket: String, calls: Int, prompt: Int, completion: Int, cached: Int, cost: Double)] = [
        ("2026-09-24", 18, 24_400, 4_600, 8_900, 0.041),
        ("2026-09-25", 24, 31_200, 5_100, 12_400, 0.052),
        ("2026-09-26", 15, 19_600, 3_400, 6_800, 0.033),
        ("2026-09-27", 31, 42_800, 7_900, 20_100, 0.071),
        ("2026-09-28", 22, 29_100, 4_700, 13_500, 0.049),
        ("2026-09-29", 27, 36_500, 6_200, 17_300, 0.061),
        ("2026-09-30", 19, 25_300, 4_100, 11_200, 0.044),
    ]
    let timeline = points.map { point in
        [
            "bucket": point.bucket,
            "llmCalls": point.calls,
            "promptTokens": point.prompt,
            "completionTokens": point.completion,
            "cacheReadTokens": point.cached,
            "costUsd": point.cost,
            "avgTtftMs": 410.0,
            "avgLatencyMs": 1_820.0,
            "runs": max(1, point.calls / 2),
            "failedRuns": 1,
            "toolCalls": point.calls / 2,
            "toolErrors": 1,
        ] as [String: Any]
    }
    let models: [[String: Any]] = [
        ["provider": "anthropic", "model": "claude-sonnet", "calls": 112, "promptTokens": 148_400,
         "completionTokens": 25_600, "totalTokens": 174_000, "costUsd": 0.27],
        ["provider": "openai", "model": "gpt-5-mini", "calls": 44, "promptTokens": 60_500,
         "completionTokens": 10_400, "totalTokens": 70_900, "costUsd": 0.081],
    ]
    let tools: [[String: Any]] = [
        ["name": "read", "calls": 34, "errors": 0, "avgDurationMs": 18.0],
        ["name": "grep", "calls": 27, "errors": 2, "avgDurationMs": 42.0],
        ["name": "write", "calls": 17, "errors": 0, "avgDurationMs": 29.0],
    ]
    let payload: [String: Any] = [
        "range": "7d",
        "bucketUnit": "day",
        "since": "2026-09-24T00:00:00Z",
        "totals": [
            "conversations": 28,
            "messages": 164,
            "llmCalls": 156,
            "promptTokens": 208_900,
            "completionTokens": 36_000,
            "cacheReadTokens": 90_200,
            "totalTokens": 244_900,
            "estimatedCostUsd": 0.351,
            "serviceCostUsd": 0.018,
            "unpricedServiceRequests": 1,
            "avgTtftMs": 410.0,
            "avgLatencyMs": 1_820.0,
            "runs": 82,
            "failedRuns": 3,
            "toolCalls": 78,
            "toolErrors": 2,
            "plans": 7,
            "cronRuns": 12,
            "logErrors": 2,
        ],
        "timeline": timeline,
        "models": models,
        "tools": tools,
        "services": [["service": "web_search", "operation": "search", "requests": 9,
                       "unpricedRequests": 1, "costUsd": 0.018]] as [[String: Any]],
        "subscriptions": [],
        "runStates": [["label": "completed", "count": 79], ["label": "failed", "count": 3]] as [[String: Any]],
        "runKinds": [["label": "chat", "count": 70], ["label": "plan", "count": 12]] as [[String: Any]],
        "planStates": [["label": "completed", "count": 5], ["label": "running", "count": 2]] as [[String: Any]],
        "cronStatuses": [["label": "completed", "count": 10], ["label": "failed", "count": 2]] as [[String: Any]],
        "logLevels": [["label": "info", "count": 31], ["label": "error", "count": 2]] as [[String: Any]],
    ]
    let data = try JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
    return try JSONDecoder().decode(MetricsResponse.self, from: data)
}

@MainActor
private func seedResponsiveExperiment(_ model: Experiments) throws {
    let data = Data(#"""
    {
      "id":"responsive-experiment",
      "name":"Release note prompts",
      "description":"Compare two prompt variants for a concise release summary.",
      "createdAt":"2026-09-28T08:00:00Z",
      "archivedAt":null,
      "variants":[
        {
          "id":"responsive-variant-astra","name":"Astra","digest":"digest-astra","epochId":"epoch-astra",
          "spec":{"model":{"profileId":"profile-astra","model":"gpt-6-astra"},"prompt":{"agentPrompt":null,"userPreferences":null},"skills":["release-checklist"],"tools":["read","grep","write"],"agents":["software-engineer"],"compaction":{"maxContextTokens":200000,"threshold":0.75,"keepRecent":0.4}},
          "tokens":{"l1Static":3582,"l2Slow":173,"l3Fast":194,"skillIndex":78,"agentIndex":41,"toolDefinitions":3541,"total":7609},
          "usedAt":null,"archivedAt":null,"createdAt":"2026-09-28T08:01:00Z"
        },
        {
          "id":"responsive-variant-sol","name":"Sol, concise","digest":"digest-sol","epochId":"epoch-sol",
          "spec":{"model":{"profileId":"profile-sol","model":"gpt-6-sol"},"prompt":{"agentPrompt":null,"userPreferences":null},"skills":[],"tools":["read","write"],"agents":["software-engineer"],"compaction":{"maxContextTokens":200000,"threshold":0.75,"keepRecent":0.4}},
          "tokens":{"l1Static":3582,"l2Slow":94,"l3Fast":194,"skillIndex":0,"agentIndex":41,"toolDefinitions":260,"total":4171},
          "usedAt":null,"archivedAt":null,"createdAt":"2026-09-28T08:02:00Z"
        }
      ]
    }
    """#.utf8)
    let view = try JSONDecoder().decode(ExperimentView.self, from: data)
    let listItem = try JSONDecoder().decode(Experiment.self, from: data)
    guard view.activeVariants.count == 2, listItem.id == view.id else {
        throw APIError(message: "responsive sidebar: selected Experiment fixture is incomplete")
    }
    model.list = [listItem]
    model.selectedID = view.id
    model.view = view
}
