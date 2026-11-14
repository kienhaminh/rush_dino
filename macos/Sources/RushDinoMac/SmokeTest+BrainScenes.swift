import AppKit
import RushDinoCore
import SwiftUI

private let brainSize = NSSize(width: 940, height: 720)

/// Brain with pinned memory files, dark and light, to `output`.
@MainActor
func renderBrainScenes(_ output: URL) throws {
    let memory = try BrainFixtures.brainMemory()
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    store.selection = .workspace(.brain)
    if let note = memory.dailyFiles.first {
        store.brainDrafts[note.path] = note.content + "\n- Ask to confirm the rollback scope."
    }
    let scenes: [(String, BrainPreview)] = [
        ("brain-memory", BrainPreview(memory: memory, selectedPath: memory.memory.path)),
        ("brain-memory-draft", BrainPreview(memory: memory, selectedPath: memory.dailyFiles.first?.path)),
    ]
    let schemes: [(name: String, scheme: ColorScheme, appearance: NSAppearance.Name)] = [
        ("dark", .dark, .darkAqua), ("light", .light, .aqua),
    ]
    for (name, scheme, appearance) in schemes {
        for (scene, preview) in scenes {
            let page = BrainView(store: store, preview: preview)
                .frame(width: brainSize.width, height: brainSize.height)
                .background(Theme.canvas)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent)
                .controlKit()
            try snapshot(
                page.environment(\.colorScheme, scheme), appearance: appearance, size: brainSize,
                to: output.appendingPathComponent("lab-\(scene)-\(name).png")
            )
        }
    }
}

/// Pinned memory files for the seeded renders.
private enum BrainFixtures {
    static func brainMemory() throws -> BrainMemoryState {
        func file(_ name: String, _ updated: String, _ content: String) -> String {
            let escaped = content.replacingOccurrences(of: "\n", with: "\\n")
            return """
            {"name": "\(name)", "path": "/home/\(name)", "exists": true, "updatedAt": "\(updated)",
             "sizeBytes": \(content.utf8.count), "lineCount": \(content.split(separator: "\n", omittingEmptySubsequences: false).count),
             "content": "\(escaped)"}
            """
        }
        let core = file("MEMORY.md", "2026-10-01T09:04:00Z", """
        # What I know about you

        ## Working style
        Prefers concise updates with clear evidence and explicit open questions.
        Writes in Vietnamese; product chrome stays in English.

        ## Defaults
        - Keep every command confined and recorded in the trace.
        - Review light and dark appearances before a release.

        ## Product
        RushDino is the main product.
        """)
        let today = file("memory/daily/2026-10-01.md", "2026-10-01T08:52:00Z", """
        # 2026-10-01

        ## What happened
        - Asked for chat messages in bubbles, with agent work shown as one status bubble.
        - Approved the release checklist; the appearance review stays the last gate.

        ## Open questions
        - Which environments may the rollback touch?
        """)
        let yesterday = file("memory/daily/2026-09-30.md", "2026-09-30T12:10:00Z", """
        # 2026-09-30

        ## What happened
        - Reviewed the light and dark mockups together; nothing unreadable.
        - Prefers release notes in short bullet points.
        """)
        return try decode("""
        {"memory": \(core), "dailyFiles": [\(today), \(yesterday)], "injectedContext": [], "truncationWarnings": []}
        """)
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
