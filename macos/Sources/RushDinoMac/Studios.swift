import Foundation
import Observation
import RushDinoCore

/// The Studios screen: the installed Studios, and the open one with its
/// revisions, pending approval, rollback and delete (ADR 0035).
@MainActor
@Observable
final class Studios {
    var list: [StudioSummary] = []
    var loaded = false
    /// The open Studio; `nil` shows the list.
    var openID: String?
    var detail: StudioDetail?
    var busy = false
    var error: String?
    /// The frame stopped or could not load its entry.
    var frameNotice: String?
    var confirmingDelete = false

    func loadList(api: APIClient) async {
        await attempt("Studios could not be loaded.") {
            list = try await api.getStudios().studios
        }
        loaded = true
    }

    func open(_ id: String, api: APIClient) async {
        if openID != id {
            detail = nil
            frameNotice = nil
        }
        openID = id
        await loadDetail(api: api)
    }

    func close() {
        openID = nil
        detail = nil
        frameNotice = nil
        error = nil
    }

    func loadDetail(api: APIClient) async {
        guard let id = openID else { return }
        do {
            let next = try await api.getStudio(id)
            guard openID == id else { return }
            if next.activeRevision != detail?.activeRevision { frameNotice = nil }
            detail = next
            error = nil
        } catch {
            guard openID == id else { return }
            self.error = Self.describe(error, fallback: "This studio could not be loaded.")
        }
    }

    func decide(_ revision: StudioRevision, approve: Bool, api: APIClient) async {
        await mutate(api: api, fallback: "The decision was not saved.") { id in
            try await api.decideStudioRevision(id, revision: revision.revision, decision: approve ? "approve" : "reject")
        }
    }

    func activate(_ revision: StudioRevision, api: APIClient) async {
        await mutate(api: api, fallback: "The studio could not switch revisions.") { id in
            try await api.activateStudioRevision(id, revision: revision.revision)
        }
    }

    /// Deletes the open Studio and returns to the list.
    func delete(api: APIClient) async {
        guard let id = openID, !busy else { return }
        busy = true
        defer { busy = false }
        do {
            try await api.deleteStudio(id)
            close()
            await loadList(api: api)
        } catch {
            self.error = Self.describe(error, fallback: "The studio was not deleted.")
        }
    }

    /// The open Studio's frame address, when a revision can be served.
    var entryAddress: StudioAddress? {
        guard let detail, let revision = detail.activeRevision, let entry = detail.entry else { return nil }
        return StudioAddress(studioID: detail.id, revision: revision, path: entry)
    }

    private func mutate(api: APIClient, fallback: String, _ work: (String) async throws -> Void) async {
        guard let id = openID, !busy else { return }
        busy = true
        defer { busy = false }
        do {
            try await work(id)
            error = nil
        } catch {
            self.error = Self.describe(error, fallback: fallback)
        }
        await loadDetail(api: api)
        await loadList(api: api)
    }

    private func attempt(_ fallback: String, _ work: () async throws -> Void) async {
        do {
            try await work()
            error = nil
        } catch {
            self.error = Self.describe(error, fallback: fallback)
        }
    }

    private static func describe(_ error: Error, fallback: String) -> String {
        guard let failure = error as? APIError else { return fallback }
        return switch failure.statusCode {
        case 404: "This studio or revision no longer exists."
        case 409: "The studio changed meanwhile. Check its revisions and try again."
        default: fallback
        }
    }
}
