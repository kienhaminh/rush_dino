import Foundation
import Observation

/// What the Studios screen needs from the server; `APIClient` is the real one.
public protocol StudioService: Sendable {
    func getStudios() async throws -> StudioListResponse
    func getStudio(_ id: String) async throws -> StudioDetail
    func decideStudioRevision(_ id: String, revision: Int, decision: StudioDecision) async throws
    func activateStudioRevision(_ id: String, revision: Int) async throws
    func deleteStudio(_ id: String) async throws
}

extension APIClient: StudioService {}

/// The Studios screen: the installed Studios, and the open one with its
/// revisions, pending approval, rollback and delete (ADR 0035).
@MainActor
@Observable
public final class Studios {
    public var list: [StudioSummary] = []
    public var loaded = false
    public private(set) var listError: String?
    /// The open Studio; `nil` shows the list.
    public private(set) var openID: String?
    public private(set) var detail: StudioDetail?
    public private(set) var detailError: String?
    /// The last operator action's failure; kept until the next action, so a
    /// refresh cannot hide it.
    public private(set) var actionError: String?
    /// An action on the open Studio is running; one left running on another
    /// Studio does not block this one.
    public var busy: Bool { openID.map(busyStudios.contains) ?? false }
    /// The frame stopped or could not load its entry; cleared when another
    /// revision becomes active.
    public var frameNotice: String?
    public var confirmingDelete = false

    /// Bumped by every open, action and finished action; a load started earlier is dropped.
    @ObservationIgnored private var detailGeneration = 0
    @ObservationIgnored private var listGeneration = 0
    /// Bumped whenever the open Studio changes; an action finishing after
    /// the operator moved on leaves the newly open Studio alone.
    private var session = 0
    private var busyStudios: Set<String> = []

    public init() {}

    public func loadList(api: any StudioService) async {
        listGeneration += 1
        let generation = listGeneration
        do {
            let studios = try await api.getStudios().studios
            guard generation == listGeneration else { return }
            list = studios
            listError = nil
        } catch {
            guard generation == listGeneration else { return }
            listError = Self.describe(error, fallback: "Studios could not be loaded.")
        }
        loaded = true
    }

    public func open(_ id: String, api: any StudioService) async {
        if openID != id {
            detail = nil
            detailError = nil
            actionError = nil
            frameNotice = nil
            confirmingDelete = false
            session += 1
        }
        openID = id
        detailGeneration += 1
        await loadDetail(api: api)
    }

    public func close() {
        openID = nil
        detail = nil
        detailError = nil
        actionError = nil
        frameNotice = nil
        confirmingDelete = false
        detailGeneration += 1
        session += 1
    }

    public func loadDetail(api: any StudioService) async {
        guard let id = openID else { return }
        let generation = detailGeneration
        do {
            let next = try await api.getStudio(id)
            guard generation == detailGeneration else { return }
            if next.activeRevision != detail?.activeRevision { frameNotice = nil }
            detail = next
            detailError = nil
        } catch {
            guard generation == detailGeneration else { return }
            detailError = Self.describe(error, fallback: "This studio could not be loaded.")
        }
    }

    public func decide(_ revision: StudioRevision, _ decision: StudioDecision, api: any StudioService) async {
        await act(api: api, fallback: "The decision was not saved.") { id in
            try await api.decideStudioRevision(id, revision: revision.revision, decision: decision)
        }
    }

    public func activate(_ revision: StudioRevision, api: any StudioService) async {
        await act(api: api, fallback: "The studio could not switch revisions.") { id in
            try await api.activateStudioRevision(id, revision: revision.revision)
        }
    }

    /// Deletes the open Studio and returns to the list; on failure the Studio stays open.
    public func delete(api: any StudioService) async {
        guard let id = openID, !busy else { return }
        let started = begin()
        defer { end(id) }
        do {
            try await api.deleteStudio(id)
            if session == started { close() }
            await loadList(api: api)
        } catch {
            guard session == started else { return }
            actionError = Self.describe(error, fallback: "The studio was not deleted.")
        }
    }

    /// The open Studio's frame address, when a revision can be served.
    public var entryAddress: StudioAddress? {
        guard let detail, let revision = detail.activeRevision, let entry = detail.entry else { return nil }
        return StudioAddress(studioID: detail.id, revision: revision, path: entry)
    }

    /// Starts an action on the open Studio and returns its session.
    private func begin() -> Int {
        if let openID { busyStudios.insert(openID) }
        actionError = nil
        detailGeneration += 1
        listGeneration += 1
        return session
    }

    private func end(_ id: String) {
        busyStudios.remove(id)
    }

    private func act(api: any StudioService, fallback: String, _ work: (String) async throws -> Void) async {
        guard let id = openID, !busy else { return }
        let started = begin()
        defer { end(id) }
        var failure: Error?
        do {
            try await work(id)
        } catch {
            failure = error
        }
        listGeneration += 1
        if session == started {
            detailGeneration += 1
            if let failure { actionError = Self.describe(failure, fallback: fallback) }
            await loadDetail(api: api)
        }
        await loadList(api: api)
    }

    static func describe(_ error: Error, fallback: String) -> String {
        guard let failure = error as? APIError else { return fallback }
        return switch failure.statusCode {
        case 404: "This studio or revision no longer exists."
        case 409: "The studio changed meanwhile. Check its revisions and try again."
        default: fallback
        }
    }
}
