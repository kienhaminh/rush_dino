import AppKit
import RushDinoCore
import SwiftUI

/// The Dino settings panel and the Skills page against the real server: the identity files load and
/// save, skills are created, refused when built in, and deleted.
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
    guard store.skills.contains(where: { $0.isBuiltIn && ($0.evals?.inputs ?? 0) > 0 }) else {
        throw APIError(message: "skills: no built-in skill reported its eval suite")
    }
    let mine = SkillRecord(
        name: "smoke-skill", description: "A skill the smoke wrote.", instructions: "# Smoke\n\nSay hello.", path: "", tools: ["read"]
    )
    guard await store.saveSkill(mine),
          let saved = store.skills.first(where: { $0.name == mine.name }),
          !saved.isBuiltIn, saved.tools == ["read"], saved.instructions.contains("Say hello") else {
        throw APIError(message: "skills: a new skill did not come back as the operator's own (\(store.error ?? "no error"))")
    }
    guard let builtIn = store.skills.first(where: \.isBuiltIn) else { throw APIError(message: "skills: no built-in skill") }
    let refused = await store.saveSkill(SkillRecord(
        name: builtIn.name, description: "changed", instructions: "changed", path: "", tools: []
    ))
    guard !refused, store.error != nil, store.skills.first(where: { $0.name == builtIn.name })?.instructions == builtIn.instructions else {
        throw APIError(message: "skills: a built-in skill was changed")
    }
    store.dismissError()
    try capturePanel(store)
    guard await store.deleteSkill(mine.name), !store.skills.contains(where: { $0.name == mine.name }) else {
        throw APIError(message: "skills: the skill was not deleted (\(store.error ?? "no error"))")
    }
    print("smoke: dino panel loaded \(store.dinoFiles.count) files and \(store.skills.count) skills; file edit, skill create, built-in refusal and delete ok")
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
