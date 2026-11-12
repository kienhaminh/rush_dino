import AppKit
import RushDinoCore
import SwiftUI

/// Renders every workspace page, the seeded scenes and the control gallery, dark and light,
/// to `RUSHDINO_PAGES_ARTIFACT_DIR`.
@MainActor
func renderPages() throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    let telegramMetricsFixture = try channelMetricsScreenshotReport()
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let pages: [(String, Selection, Bool, SettingsSection)] = Destination.sections.map { ($0.rawValue, .workspace($0), false, .general) }
        + SettingsSection.allCases.map { ("settings-\($0.rawValue)", .settings, false, $0) }
        + [("telegram", .telegramChannel, false, .general), ("master-switch-off", .workspace(.workflows), true, .general)]
    for scheme in PageScheme.all {
        for (name, selection, masterOff, section) in pages {
            let store = AppStore()
            store.launching = false
            store.selection = selection
            store.settingsSection = section
            if selection == .settings || selection == .telegramChannel {
                store.agentChatVisible = false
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
        let projectStore = try ProjectFixtures.store()
        try snapshot(
            NewProjectSheet(store: projectStore, isPresented: .constant(true))
                .controlKit().environment(\.colorScheme, scheme.colorScheme),
            appearance: scheme.appearance, size: nil,
            to: output.appendingPathComponent("sheet-new-project-\(scheme.name).png")
        )
        if let project = projectStore.projects.first {
            try snapshot(
                EditProjectSheet(store: projectStore, project: project, isPresented: .constant(true))
                    .controlKit().environment(\.colorScheme, scheme.colorScheme),
                appearance: scheme.appearance, size: nil,
                to: output.appendingPathComponent("sheet-edit-project-\(scheme.name).png")
            )
        }
    }
    try renderSeededScenes(output)
    try renderLabScenes(output)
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
    let telegramMetricsFixture = try channelMetricsScreenshotReport()
    let suite = "pages-smoke-\(UUID().uuidString)"
    guard let defaults = UserDefaults(suiteName: suite) else {
        throw APIError(message: "pages: could not isolate view preferences")
    }
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set(HerdViewMode.grid.rawValue, forKey: HerdViewMode.storageKey)

    let idle = try seededChat()
    let masterOff = try seededChat()
    masterOff.killSwitch = KillSwitchState(engaged: true, changedBy: "operator:desktop", changedAt: "2026-09-28T09:15:00Z")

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
    dock.selection = .workspace(.automations)
    dock.messages = try SeedFixtures.messages()
    dock.agentChatVisible = true

    let workflows = try seededStore()
    workflows.selection = .workspace(.workflows)
    workflows.workflows = try SeedFixtures.workflows()
    workflows.selectedWorkflowID = SeedFixtures.runningWorkflowID
    workflows.workflowDetail = try SeedFixtures.workflowDetail()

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
    telegramFull.agentChatVisible = false
    telegramFull.settings = telegram.settings

    let projectScenes: [(String, PageScheme, AnyView, NSSize)] = try ProjectTab.allCases.flatMap { tab in
        try [PageScheme.light, .dark].map { scheme in
            (
                "project-\(tab.rawValue.lowercased())", scheme,
                AnyView(RootView(store: try ProjectFixtures.store()).environment(\.projectPreviewTab, tab)),
                pageSize
            )
        }
    }

    let scenes: [(String, PageScheme, AnyView, NSSize)] = projectScenes + [
        ("workflows-running", .light, AnyView(RootView(store: workflows)), pageSize),
        ("herd-docked-chat", .dark, AnyView(RootView(store: herd).defaultAppStorage(defaults)), pageSize),
        ("agent-editor", .light, AnyView(editorView), NSSize(width: 940, height: 1080)),
        ("chat-master-switch-off", .dark, AnyView(RootView(store: masterOff)), pageSize),
        ("chat-idle", .dark, AnyView(RootView(store: idle)), pageSize),
        ("chat-working", .light, AnyView(RootView(store: working)), pageSize),
        ("chat-stopped", .dark, AnyView(RootView(store: stopped)), pageSize),
        ("chat-failed", .light, AnyView(RootView(store: failed)), pageSize),
        ("chat-error", .light, AnyView(RootView(store: errored)), pageSize),
        ("dock-open", .light, AnyView(RootView(store: dock)), pageSize),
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

func channelMetricsScreenshotReport() throws -> ChannelMetricsResponse {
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
func seededStore() throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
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
