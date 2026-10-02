import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func chatFidelityStore() throws -> AppStore {
    func decode<T: Decodable>(_ text: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(text.utf8))
    }
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.bootStep = .ready
    store.selection = .workspace(.chat)
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    let conversationID = store.selectedConversationID
    store.conversations = try decode("""
    [{"id":"\(conversationID)","title":"Release checklist review","source":"desktop","kind":"user"}]
    """)
    let today = ISO8601DateFormatter().string(from: Date())
    store.messages = try decode("""
    [
      {"id":"review-u1","role":"user","created_at":"\(today)","content":"Can you review the release checklist and make sure the release notes match the release candidate?"},
      {"id":"review-a1","role":"assistant","traceId":"review-trace-1","created_at":"\(today)","content":"I compared the release checklist with the release candidate. The version, migration note, and recovery steps agree; the remaining release gate is the macOS appearance review."},
      {"id":"review-u2","role":"user","created_at":"\(today)","content":"Keep the chat and Decisions panel clear in both appearances, and leave the release approval visible."},
      {"id":"review-a2","role":"assistant","traceId":"review-trace-2","created_at":"\(today)","content":"I’ll keep the conversation readable and leave the release approval details visible before an operator decides."}
    ]
    """)
    store.composerText = "Summarize the remaining release checks and flag anything that needs my decision."
    store.approvalQueue = try decode("""
    [{"requestId":"review-tool","sessionId":"review-session","conversationId":"\(conversationID)","tool":"exec.process","args":{"command":"cargo test -p rushdino-server --test it system_smoke::"}}]
    """)
    store.pendingInputRequests = try decode("""
    [{"requestId":"review-input","conversationId":"\(conversationID)","payload":{"spec":{
      "title":"Confirm the project goal","description":"A short answer helps the agent keep the change in scope.",
      "submitLabel":"Submit","cancelLabel":"Skip","fields":[{"name":"goal","label":"Goal","type":"text","placeholder":"What should the agent focus on?"}]
    }}}]
    """)
    store.projects = try decode("""
    [{"id":"review-project","name":"RushDino","description":"Release review","path":"","planCount":4,"createdAt":"\(today)","updatedAt":"\(today)"}]
    """)
    store.profiles = try decode("""
    [{"id":"review-profile","name":"Anthropic","provider_kind":"anthropic","default_model":"claude-sonnet-5"}]
    """)
    store.defaultProfileID = "review-profile"
    store.settings = SettingsData(config: .object(["telegram": .object(["enabled": .bool(false)])]))
    store.latestMetrics = try decode("""
    {"model":"claude-sonnet-5","promptTokens":19000,"completionTokens":0,"cacheReadTokens":12350,"contextTokens":19000,"limitTokens":200000}
    """)
    return store
}

@MainActor
func renderChatFidelity(_ directory: String) throws {
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    for (name, scheme, appearance) in [("light", ColorScheme.light, NSAppearance.Name.aqua),
                                      ("dark", ColorScheme.dark, NSAppearance.Name.darkAqua)] {
        let store = try chatFidelityStore()
        func capture(_ state: String, width: CGFloat = 1180) throws {
            try snapshot(RootView(store: store).environment(\.colorScheme, scheme), appearance: appearance,
                         size: NSSize(width: width, height: 780),
                         to: output.appendingPathComponent("chat-\(state)-\(name).png"))
        }
        try capture("waiting")
        store.approvalQueue = []
        store.pendingInputRequests = []
        store.composerText = ""
        let reply = ChatMessage(role: .assistant, content: "Draft response still streaming")
        store.messages.append(ChatMessage(role: .user, content: "Review the files", createdAt: Date().ISO8601Format()))
        store.messages.append(reply)
        store.streamingMessageId = reply.id
        store.streamingStartedAt = Date().addingTimeInterval(-3)
        store.localRunId = "review-live-run"
        store.isSending = true
        try capture("working")
        store.handle(.tool(ToolStep(id: "review-read", name: "file_read", state: .running), runId: "review-live-run"))
        try capture("tool")
        store.handle(.tool(ToolStep(id: "review-read", name: "file_read", result: "Read three files", state: .done), runId: "review-live-run"))
        store.handle(.completed(content: "The three files agree. The release checklist is ready for review.", runId: "review-live-run"))
        guard !store.isSending, store.streamingMessageId == nil,
              store.messages.contains(where: { $0.content == "The three files agree. The release checklist is ready for review." }) else {
            throw APIError(message: "Chat completion did not settle the live turn")
        }
        try capture("complete")
        store.messages.append(ChatMessage(role: .user, content: "Check the workspace", createdAt: Date().ISO8601Format()))
        store.messages.append(ChatMessage(role: .tool, content: "", liveStep: ToolStep(id: "review-check", name: "file_read", result: "Read workspace", state: .done)))
        try capture("done-without-reply")
        let stopped = ChatMessage(role: .assistant, content: "I checked the workspace and am comparing the files…")
        store.messages.append(stopped)
        store.stoppedMessageIDs.insert(stopped.id)
        try capture("stopped")
        store.messages.append(ChatMessage(role: .user, content: "Continue the review", createdAt: Date().ISO8601Format()))
        let failed = ChatMessage(role: .assistant, content: "")
        store.messages.append(failed)
        store.streamingMessageId = failed.id
        store.isSending = true
        store.handle(.failure("The provider’s rate limit was reached."))
        guard store.chatFailure != nil, !store.isSending else {
            throw APIError(message: "Chat failure lost its recovery state")
        }
        try capture("failed")
        store.chatFailure = nil
        store.error = nil
        try capture("narrow", width: 900)
        store.composerText = Array(repeating: "Review the release notes and verify the rollback steps.", count: 18).joined(separator: "\n")
        try capture("long-draft")
    }
    print("smoke: chat fidelity screenshots \(directory)")
}

#if DEBUG
@MainActor
func runChatFidelityPreview() -> Never {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    do {
        let store = try chatFidelityStore()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1180, height: 780),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        window.title = "RushDino — Chat review"
        window.titleVisibility = .hidden
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = NSHostingView(rootView: RootView(store: store).environment(\.colorScheme, .light))
        window.center()
        window.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        app.run()
        withExtendedLifetime(window) {}
    } catch {
        print("chat preview: \(error)")
        exit(1)
    }
    exit(0)
}
#endif
