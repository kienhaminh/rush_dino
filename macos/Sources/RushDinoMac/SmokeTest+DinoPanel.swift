import AppKit
import RushDinoCore
import SwiftUI

/// The Dino settings panel and the Skills tab against the real server: the identity files load and
/// save, and the built-in skills are listed read-only.
@MainActor
func dinoPanelRoundTrip(_ store: AppStore) async throws {
    await store.loadDinoPanel()
    guard store.dinoFiles.map(\.kind) == DinoFile.Kind.allCases else {
        throw APIError(message: "dino panel: identity files loaded as \(store.dinoFiles.map(\.kind))")
    }
    guard let soul = store.dinoFiles.first(where: { $0.kind == .soul })?.file.content else {
        throw APIError(message: "dino panel: no SOUL.md")
    }
    let edited = soul + "\nI answer in the user's language.\n"
    guard await store.saveDinoFile(.soul, content: edited),
          store.dinoFiles.first(where: { $0.kind == .soul })?.file.content == edited else {
        throw APIError(message: "dino panel: saving SOUL.md did not show the new text (\(store.error ?? "no error"))")
    }
    guard await store.saveDinoFile(.soul, content: soul) else { throw APIError(message: "dino panel: could not restore SOUL.md") }

    guard store.skills.contains(where: \.isBuiltIn), store.skillsError == nil else {
        throw APIError(message: "dino panel: no built-in skills listed (\(store.skillsError ?? "no error"))")
    }
    try capturePanel(store)
    print("smoke: dino panel loaded \(store.dinoFiles.count) files and \(store.skills.count) skills; file edit ok")
}

@MainActor
private func capturePanel(_ store: AppStore) throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    store.selection = .workspace(.chat)
    try snapshot(RootView(store: store).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 1180, height: 720), to: directory.appendingPathComponent("dino-panel-e2e.png"))
    store.selection = .workspace(.skills)
    try snapshot(RootView(store: store).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 1180, height: 720), to: directory.appendingPathComponent("skills-e2e.png"))
    store.selection = .workspace(.chat)
}
