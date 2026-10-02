#if DEBUG
import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func runAnimationBenchmark(output: String) -> Never {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    do {
        let store = try chatFidelityStore()
        store.approvalQueue = []
        store.pendingInputRequests = []
        store.composerText = ""
        store.messages = (0..<200).map { index in
            ChatMessage(role: index.isMultiple(of: 2) ? .user : .assistant,
                        content: index.isMultiple(of: 2) ? "Review item \(index) and explain the remaining checks." :
                            "Review \(index) is complete. **Validation** passed.\n\n- Check the workspace\n- Compare the release notes\n- Keep the approval visible",
                        id: "perf-\(index)", createdAt: "2026-10-02T09:00:00Z")
        }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1180, height: 780),
                              styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "RushDino animation benchmark"
        window.contentView = NSHostingView(rootView: RootView(store: store))
        window.center()
        window.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        Task { @MainActor in
            do {
                try await Task.sleep(for: .seconds(2))
                var results: [[String: Any]] = []
                for phase in ["panels", "streaming"] {
                    if phase == "streaming" {
                        let reply = ChatMessage(role: .assistant, content: "")
                        store.messages.append(ChatMessage(role: .user, content: "Continue the review"))
                        store.messages.append(reply)
                        store.streamingMessageId = reply.id
                        store.streamingStartedAt = Date()
                        store.isSending = true
                    }
                    var gaps: [Double] = []
                    var previous = ProcessInfo.processInfo.systemUptime
                    for tick in 0..<240 {
                        if tick.isMultiple(of: 20) { store.sidebarVisible.toggle() }
                        if tick % 20 == 10 { store.decisionsVisible.toggle() }
                        if phase == "streaming", let index = store.streamingIndex {
                            store.messages[index].content += " more text"
                        }
                        try await Task.sleep(for: .milliseconds(16))
                        let now = ProcessInfo.processInfo.systemUptime
                        gaps.append((now - previous) * 1000)
                        previous = now
                    }
                    let sorted = gaps.sorted()
                    results.append(["phase": phase, "samples": gaps.count,
                                    "mainActorGapP50Ms": sorted[sorted.count / 2],
                                    "mainActorGapP95Ms": sorted[Int(Double(sorted.count) * 0.95)],
                                    "mainActorGapMaxMs": sorted.last!,
                                    "gapsOver33Ms": gaps.filter { $0 > 33 }.count])
                }
                let artifact: [String: Any] = ["messageCount": 200, "configuration": "debug",
                    "measurement": "16 ms main-actor heartbeat during panel toggles; includes scheduling and UI work, not display FPS",
                    "results": results]
                let url = URL(fileURLWithPath: output)
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try JSONSerialization.data(withJSONObject: artifact, options: [.prettyPrinted, .sortedKeys]).write(to: url)
                print("animation benchmark: \(output)")
                exit(0)
            } catch {
                print("animation benchmark failed: \(error)")
                exit(1)
            }
        }
        app.run()
        withExtendedLifetime(window) {}
    } catch {
        print("animation benchmark failed: \(error)")
        exit(1)
    }
    exit(0)
}
#endif
