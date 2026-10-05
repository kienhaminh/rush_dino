import AppKit
import Lottie
import RushDinoCore
import SwiftUI

/// The teammates a new workspace starts with, in the order the server lists them; Rex manages Projects.
private let starterTeam = ["ankylo", "bronto", "parasaur", "stego", "triceratops"]

func herdRoundTrip(_ api: APIClient) async throws {
    let profile = try await api.createProfile(ProfileDraft(
        name: "Smoke herd", providerKind: .ollama, defaultModel: "smoke", baseURL: "http://127.0.0.1:9"
    ))
    guard let profileID = profile["id"]?.stringValue else {
        throw APIError(message: "herd: profile has no id")
    }
    try await smokeSetBackgroundModel(api, id: profileID)
    let initial = try await api.getAgents()
    guard initial.items.map(\.id).sorted() == starterTeam else {
        throw APIError(message: "herd: a fresh runtime lists \(initial.items.map(\.id)), not the five starter teammates")
    }
    guard (try? LottieAnimation.from(data: Data(MascotLottie.json.utf8))) != nil else {
        throw APIError(message: "herd: the bundled Pocket Rex mascot is not playable Lottie")
    }
    var avatars: [String: Data] = [:]
    for id in starterTeam {
        guard let data = try await api.getAgentAvatar(id),
              (try? LottieAnimation.from(data: data)) != nil else {
            throw APIError(message: "herd: \(id) has no playable Lottie avatar")
        }
        avatars[id] = data
    }
    guard try await api.getAgentAvatar("no-such-agent") == nil else {
        throw APIError(message: "herd: an unknown agent has an avatar")
    }
    let skills = try await api.getSkills()
    guard skills.items.contains(where: { $0.name == "agent-generator" }) else {
        throw APIError(message: "herd: generator skill missing from fresh runtime")
    }
    let name = "Pocket Rex \(UUID().uuidString.prefix(4))"
    let member = try await api.persistAgent(PersistAgentRequest(
        name: name,
        description: "A member of the dinosaur herd",
        systemPrompt: "Help the herd with its work.",
        icon: "🦖",
        tools: "agent_inbox",
        inboxEnabled: true,
        create: true
    ))
    let runtime = try await api.getAgentRuntime(member.id)
    guard runtime.files.contains(where: { $0.content.contains("Help the herd") }) else {
        throw APIError(message: "herd: saved instructions missing")
    }
    var memberIDs = [member.id]
    for (name, description) in [("Milo", "Helps the herd explore new ideas"), ("Pip", "Keeps the herd's work organized")] {
        let companion = try await api.persistAgent(PersistAgentRequest(
            name: "\(name) \(UUID().uuidString.prefix(4))",
            description: description,
            icon: "🦖",
            tools: "agent_inbox",
            inboxEnabled: true,
            create: true
        ))
        memberIDs.append(companion.id)
    }
    let response = try await api.getAgents()
    guard response.items.contains(where: { $0.id == member.id }) else {
        throw APIError(message: "herd: created member missing from list")
    }
    if let path = ProcessInfo.processInfo.environment["RUSHDINO_HERD_ARTIFACT_DIR"] {
        try await renderHerd(response.items, avatars: avatars, directory: path)
    }
    for id in memberIDs { try await api.deleteAgent(id) }
    let remaining = try await api.getAgents()
    guard remaining.items.map(\.id).sorted() == starterTeam else {
        throw APIError(message: "herd: deleting the new members changed the starter team to \(remaining.items.map(\.id))")
    }
    try await api.deleteProfile(id: profileID)
    print("smoke: herd create, detail, list, delete ok")
}

@MainActor
private func renderHerd(_ agents: [AgentSummary], avatars: [String: Data], directory: String) throws {
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let store = AppStore()
    store.agents = agents
    store.agentAvatars = avatars
    let suite = "herd-smoke-\(UUID().uuidString)"
    guard let defaults = UserDefaults(suiteName: suite) else {
        throw APIError(message: "herd: could not isolate view preferences")
    }
    defer { defaults.removePersistentDomain(forName: suite) }
    for (mode, width) in [(HerdViewMode.list, CGFloat(940)), (.grid, CGFloat(940)), (.grid, CGFloat(360))] {
        defaults.set(mode.rawValue, forKey: HerdViewMode.storageKey)
        for (name, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
            let view = NSHostingView(rootView: AgentsView(store: store)
                .defaultAppStorage(defaults)
                .background(Theme.canvas)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent)
                .controlKit()
                .environment(\.agentAvatars, avatars)
                .environment(\.colorScheme, scheme))
            view.frame = NSRect(x: 0, y: 0, width: width, height: 680)
            view.layoutSubtreeIfNeeded()
            guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
                throw APIError(message: "herd: could not capture UI")
            }
            view.cacheDisplay(in: view.bounds, to: bitmap)
            guard let png = bitmap.representation(using: .png, properties: [:]) else {
                throw APIError(message: "herd: could not encode screenshot")
            }
            let suffix = width < 940 ? "-compact" : ""
            try png.write(to: output.appendingPathComponent("herd-\(mode.rawValue)-\(name)\(suffix).png"))
        }
    }
    print("smoke: herd list/grid screenshots \(directory)")
}
