import Foundation

public struct ConversationRun: Decodable, Sendable {
    public let id: String
    public let state: String
    public let error: String?
}

public struct ConversationState: Decodable, Sendable {
    public let activeRun: ConversationRun?
    public let pendingInputRequests: [InputRequest]
    public let latestMetrics: ConversationMetrics?
    public let epochId: String?
}

public struct DisplayMessage: Decodable, Sendable {
    public let message: ChatMessage
    public let order: Order

    public struct Order: Decodable, Sendable {
        public let createdAtText: String
        public let stream: Int
        public let position: String
        fileprivate let rowID: Int64

        enum CodingKeys: String, CodingKey { case createdAtText, stream, position }

        public init(from decoder: Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            createdAtText = try values.decode(String.self, forKey: .createdAtText)
            stream = try values.decode(Int.self, forKey: .stream)
            position = try values.decode(String.self, forKey: .position)
            guard let rowID = Int64(position) else {
                throw DecodingError.dataCorruptedError(forKey: .position, in: values, debugDescription: "Expected a decimal SQLite rowid")
            }
            self.rowID = rowID
        }
    }
}

public struct ConversationUpdates: Decodable, Sendable {
    public enum Kind: String, Decodable, Sendable { case snapshot, delta }
    public let kind: Kind
    public let cursor: String
    public let messages: [DisplayMessage]?
    public let olderCursor: String?
    public let upserts: [DisplayMessage]?
    public let removedMessageIds: [String]?
    public let runUpserts: [ConversationRun]?
    public let removedRunIds: [String]?
    public let state: ConversationState?
}

public struct ConversationHistory: Decodable, Sendable {
    public let messages: [DisplayMessage]
    public let olderCursor: String?
}

public struct ChatSteering: Sendable {
    public let runID: String
    public let requestID: String
    public init(runID: String, requestID: String = UUID().uuidString) {
        self.runID = runID
        self.requestID = requestID
    }
}

/// One serialized durable reader per selection. Notifications never own a cursor.
@MainActor
public final class ConversationFeed {
    public private(set) var messages: [ChatMessage] = []
    public private(set) var state: ConversationState?
    public private(set) var cursor: String?
    public private(set) var connected = false
    public private(set) var error: String?
    public var onChange: (() -> Void)?
    public var onRunFailure: ((ConversationRun) -> Void)?

    private let api: APIClient
    private let conversationID: String
    private var entries: [String: DisplayMessage] = [:]
    private var observedRunIDs: Set<String> = []
    private var reportedRunIDs: Set<String> = []
    private var readTask: Task<Void, Never>?
    private var eventsTask: Task<Void, Never>?
    private var pollingTask: Task<Void, Never>?
    private var retryTask: Task<Void, Never>?
    private var dirty = false
    private var generation = UUID()
    private var stopped = false

    public init(api: APIClient, conversationID: String) {
        self.api = api
        self.conversationID = conversationID
    }

    /// Admission may finish before notifications ever expose an active run.
    public func observeAdmission(_ run: ConversationRun) {
        guard !stopped else { return }
        observedRunIDs.insert(run.id)
        observeTerminal(run)
    }

    public func start() {
        guard eventsTask == nil, !stopped else { return }
        eventsTask = Task { [weak self] in
            var delay = 1
            while !Task.isCancelled {
                guard let self else { return }
                let started = Date()
                do {
                    try await self.api.watchConversationChanges(self.conversationID, connected: { [weak self] in
                        await self?.setConnected(true)
                    }, changed: { [weak self] in
                        await self?.refresh()
                    })
                } catch { /* Disconnected polling covers transport outages. */ }
                self.setConnected(false)
                guard !Task.isCancelled else { return }
                if Date().timeIntervalSince(started) >= 15 { delay = 1 }
                do { try await Task.sleep(for: .seconds(delay)) } catch { return }
                delay = min(delay * 2, 30)
            }
        }
        pollingTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if !self.connected { await self.refresh() }
                do { try await Task.sleep(for: .seconds(3)) } catch { return }
            }
        }
    }

    public func stop() {
        stopped = true
        generation = UUID()
        eventsTask?.cancel()
        pollingTask?.cancel()
        retryTask?.cancel()
        readTask?.cancel()
        eventsTask = nil
        pollingTask = nil
        retryTask = nil
        readTask = nil
        connected = false
    }

    /// Coalesces hints arriving during HTTP reads without dropping the final wakeup.
    public func refresh() async {
        guard !stopped else { return }
        dirty = true
        if let readTask { await readTask.value; return }
        let generation = generation
        let task = Task { [weak self] in
            guard let self else { return }
            while self.dirty, !Task.isCancelled, self.generation == generation {
                self.dirty = false
                do {
                    try await self.read(generation: generation)
                } catch {
                    guard !Task.isCancelled, self.generation == generation else { return }
                    if let apiError = error as? APIError,
                       apiError.statusCode == 409, apiError.code == "conversation_resync_required" {
                        self.cursor = nil
                    }
                    self.error = error.localizedDescription
                    // A failed read needs its own retry even if SSE stays connected.
                    self.retryTask?.cancel()
                    self.retryTask = Task { [weak self] in
                        do { try await Task.sleep(for: .seconds(1)) } catch { return }
                        await self?.refresh()
                    }
                    self.onChange?()
                    break
                }
            }
            if self.generation == generation { self.readTask = nil }
        }
        readTask = task
        await task.value
    }

    private func read(generation: UUID) async throws {
        let update: ConversationUpdates
        do {
            update = try await api.conversationUpdates(conversationID, cursor: cursor)
        } catch let error as APIError where error.statusCode == 409 && error.code == "conversation_resync_required" {
            update = try await api.conversationUpdates(conversationID)
        }
        try check(generation)
        var next = update.kind == .snapshot ? [:] : entries
        for id in update.removedMessageIds ?? [] { next[id] = nil }
        for entry in update.messages ?? update.upserts ?? [] { next[entry.message.id] = entry }

        // The native transcript previously exposed all history. Drain older pages
        // serially before deltas so an old page cannot resurrect a live removal.
        if update.kind == .snapshot {
            var older = update.olderCursor
            while let token = older {
                let page = try await api.conversationHistory(conversationID, before: token)
                try check(generation)
                for entry in page.messages where next[entry.message.id] == nil { next[entry.message.id] = entry }
                older = page.olderCursor
            }
            dirty = true // Catch writes made while paging, using only the live cursor.
        }
        var runs = update.runUpserts ?? []
        var removedRuns = Set(update.removedRunIds ?? [])
        let activeID = (update.state ?? state)?.activeRun?.id
        let terminalIDs = Set(runs.filter { ["completed", "failed", "aborted"].contains($0.state) }.map(\.id))
        // Resync and a fast terminal delta can both precede a POST response.
        // Reconcile only runs this selection observed, never historical failures.
        for id in observedRunIDs where id != activeID && !terminalIDs.contains(id) && !removedRuns.contains(id) {
            do {
                let detail = try await api.getJSON("/api/runs/\(APIClient.pathSegment(id))")
                let run = try JSONDecoder().decode(ConversationRun.self, from: JSONEncoder().encode(detail["snapshot"]))
                runs.append(run)
            } catch let error as APIError where error.statusCode == 404 {
                removedRuns.insert(id)
            }
            try check(generation)
        }
        entries = next
        messages = next.values.sorted { lhs, rhs in
            let x = lhs.order, y = rhs.order
            // SQLite's stored TEXT order is not chronological Date order.
            if x.createdAtText != y.createdAtText { return x.createdAtText.utf8.lexicographicallyPrecedes(y.createdAtText.utf8) }
            if x.stream != y.stream { return x.stream < y.stream }
            return x.rowID < y.rowID
        }.map(\.message)
        if let active = update.state?.activeRun { observedRunIDs.insert(active.id) }
        if let state = update.state { self.state = state }
        cursor = update.cursor
        error = nil
        onChange?()
        for run in runs { observeTerminal(run) }
        for id in removedRuns { observedRunIDs.remove(id) }
    }

    private func observeTerminal(_ run: ConversationRun) {
        guard !stopped, ["completed", "failed", "aborted"].contains(run.state),
              observedRunIDs.remove(run.id) != nil else { return }
        // Updating an old failed run's summary must not announce a fresh failure.
        guard run.state == "failed", reportedRunIDs.insert(run.id).inserted else { return }
        onRunFailure?(run)
    }

    private func check(_ generation: UUID) throws {
        try Task.checkCancellation()
        if self.generation != generation { throw CancellationError() }
    }

    private func setConnected(_ connected: Bool) {
        guard !stopped else { return }
        self.connected = connected
        onChange?()
    }
}
