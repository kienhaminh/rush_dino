import AppKit
import Foundation
import RushDinoCore
import SwiftUI

/// Drives the launch splash through a real `AppStore` in a throwaway home: a
/// server that exits at once keeps the splash up with the error, then Retry
/// with the real server walks the boot steps in order and lifts the splash;
/// a conversation switch then holds the history loader until the load lands.
/// The steps and their timings go to `RUSHDINO_LAUNCH_ARTIFACT` when set.
@MainActor
func launchRoundTrip() async throws {
    let fm = FileManager.default
    let home = fm.temporaryDirectory.appendingPathComponent("rushdino-launch-\(UUID().uuidString)", isDirectory: true)
    try fm.createDirectory(at: home, withIntermediateDirectories: true)
    let environment = ProcessInfo.processInfo.environment
    let restore = { (name: String) in
        _ = environment[name].map { setenv(name, $0, 1) } ?? unsetenv(name)
    }
    let store = AppStore()
    defer {
        store.shutdown()
        restore("RUSHDINO_HOME")
        restore("RUSHDINO_SERVER_BIN")
        try? fm.removeItem(at: home)
    }
    _ = setenv("RUSHDINO_HOME", home.path, 1)

    guard store.launching, store.bootStep == .server, store.bootFailure == nil else {
        throw APIError(message: "launch: a fresh store does not start behind the splash")
    }
    _ = setenv("RUSHDINO_SERVER_BIN", "/usr/bin/false", 1)
    await store.boot()
    guard let failure = store.bootFailure, store.launching, store.bootStep == .server, !store.booted else {
        throw APIError(message: "launch: a server that exits early did not keep the splash up with its error")
    }
    print("smoke: launch failure held on the splash (\(failure))")

    restore("RUSHDINO_SERVER_BIN")
    let started = Date()
    var steps: [(BootStep, TimeInterval)] = []
    store.retryBoot()
    while store.launching, store.bootFailure == nil, Date().timeIntervalSince(started) < 30 {
        if steps.last?.0 != store.bootStep {
            steps.append((store.bootStep, Date().timeIntervalSince(started)))
        }
        try await Task.sleep(for: .milliseconds(1))
    }
    let lifted = Date().timeIntervalSince(started)
    if let failure = store.bootFailure {
        throw APIError(message: "launch: retry failed: \(failure)")
    }
    let order = steps.map(\.0.rawValue)
    guard !store.launching, store.bootStep == .ready, store.booted,
          order == order.sorted(), steps.first?.0 == .server, steps.last?.0 == .ready else {
        throw APIError(message: "launch: retry did not walk the boot steps to a lifted splash: \(steps.map(\.0))")
    }
    print("smoke: launch retry reached ready and lifted the splash in \(Int(lifted * 1000)) ms")
    guard store.needsProviderConnection, !store.canSendChat, store.error == nil,
          !store.historyLoading, store.conversationFeed == nil else {
        throw APIError(message: "launch: a home without a connected provider did not say how to enable chats: \(store.error ?? "no error")")
    }
    print("smoke: providerless launch shows Settings guidance without a chat feed or error")
    if let directory = environment["RUSHDINO_PAGES_ARTIFACT_DIR"] {
        let output = URL(fileURLWithPath: directory, isDirectory: true)
        try fm.createDirectory(at: output, withIntermediateDirectories: true)
        for scheme in [ColorScheme.dark, .light] {
            let name = scheme == .dark ? "dark" : "light"
            try snapshot(RootView(store: store).environment(\.colorScheme, scheme),
                         appearance: scheme == .dark ? .darkAqua : .aqua,
                         size: NSSize(width: 1180, height: 720),
                         to: output.appendingPathComponent("launch-providerless-\(name).png"))
        }
    }

    // Quick switches through a stale load: the loader must clear whether the
    // server keeps history offline (no model profile yet) or the load lands.
    store.selectConversation(id: "launch-smoke-a", navigate: false)
    store.selectConversation(id: "launch-smoke-b", navigate: false)
    _ = try await historyLoaderSettles(store, on: "launch-smoke-b")
    guard store.needsProviderConnection, store.error == nil, store.messages.isEmpty,
          store.conversationFeed == nil else {
        throw APIError(message: "launch: offline history without a connected provider showed \(store.error ?? "no error")")
    }
    store.selectConversation(id: ConversationSelection.desktopDefaultID, navigate: false)
    _ = try await historyLoaderSettles(store, on: ConversationSelection.desktopDefaultID)
    guard let api = store.api else { throw APIError(message: "launch: booted store has no API client") }
    let profile = try await api.createProfile(ProfileDraft(
        name: "Launch smoke", providerKind: .openai, defaultModel: "gpt-6.1-terra",
        baseURL: "http://127.0.0.1:9/v1", apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "launch: profile has no id") }
    try await api.setChatModelChoice(profileID: profileID, model: "gpt-6.1-terra")
    let connectedHealth = try await api.getJSON("/healthz")
    guard connectedHealth["status"]?.stringValue == "ok", connectedHealth["chat_ready"]?.boolValue == true else {
        throw APIError(message: "launch: connecting a provider did not enable independent chat")
    }
    await store.loadProfiles()
    guard !store.needsProviderConnection, store.canSendChat, store.error == nil,
          store.conversationFeed?.state != nil else {
        throw APIError(message: "launch: a connected provider did not enable sending and resume history: \(store.error ?? "no error")")
    }
    print("smoke: connecting a provider resumes chat history without a conversation switch")
    store.selectConversation(id: "launch-smoke-c", navigate: false)
    store.selectConversation(id: ConversationSelection.desktopDefaultID, navigate: false)
    let historyLoaded = try await historyLoaderSettles(store, on: ConversationSelection.desktopDefaultID)
    guard store.error == nil else {
        throw APIError(message: "launch: desktop history failed after a switch: \(store.error ?? "")")
    }
    print("smoke: conversation switches held the history loader until the load failed or landed (\(Int(historyLoaded * 1000)) ms)")

    let providerOAuth = try await oauthProviderRoundTrip(store, api: api)
    let providerOAuthCallback = try await oauthCallbackRoundTrip(store, api: api)
    try await questionRoundTrip(store, api: api)
    try await dinoPanelRoundTrip(store)
    let handoffs = try await chatHandoffsRoundTrip(store, api: api)

    if let path = environment["RUSHDINO_LAUNCH_ARTIFACT"] {
        let artifact: [String: JSONValue] = [
            "failure": .string(failure),
            "steps": .array(steps.map { step, at in
                .object(["step": .string("\(step)"), "atMs": .number(Double(Int(at * 1000)))])
            }),
            "liftedMs": .number(Double(Int(lifted * 1000))),
            "historyLoadedMs": .number(Double(Int(historyLoaded * 1000))),
            "chatHandoffs": handoffs,
            "providerOAuth": providerOAuth,
            "providerOAuthCallback": providerOAuthCallback,
        ]
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(JSONValue.object(artifact)).write(to: URL(fileURLWithPath: path))
        print("smoke: artifact \(path)")
    }
}

/// The switch that just ran raised the history loader over an empty transcript,
/// and it clears on the conversation selected last.
@MainActor
private func historyLoaderSettles(_ store: AppStore, on conversationID: String) async throws -> TimeInterval {
    guard store.historyLoading, store.messages.isEmpty else {
        throw APIError(message: "launch: switching conversations did not raise the history loader")
    }
    let started = Date()
    while store.historyLoading, Date().timeIntervalSince(started) < 10 {
        try await Task.sleep(for: .milliseconds(1))
    }
    guard !store.historyLoading, store.selectedConversationID == conversationID else {
        throw APIError(message: "launch: history loader stuck after switching to \(conversationID)")
    }
    return Date().timeIntervalSince(started)
}
