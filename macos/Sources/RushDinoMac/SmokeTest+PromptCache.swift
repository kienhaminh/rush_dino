import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func renderPromptCacheArtifact() throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PROMPT_CACHE_ARTIFACT"] else { return }
    let url = URL(fileURLWithPath: path)
    let report = try JSONDecoder().decode(PromptCacheReport.self, from: Data(contentsOf: url))
    guard report.summary.reportedCalls > 0, !report.points.isEmpty else {
        throw APIError(message: "Prompt cache artifact has no measured calls")
    }
    let root = VStack(alignment: .leading, spacing: 12) {
        SectionTitle(text: "Prompt cache effectiveness", size: .panel)
        PromptCacheReportView(report: report)
    }
        .padding(20)
        .frame(width: 900)
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .environment(\.colorScheme, .dark)
    let view = NSHostingView(rootView: root)
    let frame = NSRect(origin: .zero, size: NSSize(width: 900, height: 450))
    view.sizingOptions = []
    let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
    window.appearance = NSAppearance(named: .darkAqua)
    window.contentView = view
    view.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.1))
    guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
        throw APIError(message: "Could not capture prompt cache chart")
    }
    view.cacheDisplay(in: view.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
        throw APIError(message: "Could not encode prompt cache chart")
    }
    let output = url.deletingPathExtension().appendingPathExtension("png")
    try png.write(to: output)
    print("smoke: prompt cache chart \(output.path)")
}
