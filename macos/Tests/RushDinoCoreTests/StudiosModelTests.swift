import Foundation
import XCTest
@testable import RushDinoCore

/// Failure modes:
/// - an action's failure is hidden by the refresh that follows it, or by a poll;
/// - a poll that started before an action overwrites the state the action produced;
/// - 404 and 409 read as a generic failure;
/// - a failed delete leaves the Studio, a successful one keeps it open;
/// - a frame failure outlives the revision it belonged to.
@MainActor
final class StudiosModelTests: XCTestCase {
    func testActionFailureSurvivesRefreshAndPollUntilNextAction() async {
        let service = FakeStudioService()
        let model = Studios()
        await model.open("music", api: service)
        let pending = try! XCTUnwrap(model.detail?.pendingRevision)

        service.failure = APIError(message: "busy", statusCode: 500)
        await model.decide(pending, approve: true, api: service)
        XCTAssertEqual(model.actionError, "The decision was not saved.")
        XCTAssertEqual(service.decisions.count, 0)

        service.failure = nil
        await model.loadDetail(api: service)
        await model.loadList(api: service)
        XCTAssertEqual(model.actionError, "The decision was not saved.", "a refresh must not hide the failure")

        await model.decide(pending, approve: false, api: service)
        XCTAssertNil(model.actionError)
        XCTAssertEqual(service.decisions.last?.decision, .reject)
    }

    func testConflictAndMissingHaveTheirOwnMessages() async {
        let service = FakeStudioService()
        let model = Studios()
        await model.open("music", api: service)
        let ready = service.detail.revisions[1]

        service.failure = APIError(message: "", statusCode: 409)
        await model.activate(ready, api: service)
        XCTAssertEqual(model.actionError, "The studio changed meanwhile. Check its revisions and try again.")

        service.failure = APIError(message: "", statusCode: 404)
        await model.activate(ready, api: service)
        XCTAssertEqual(model.actionError, "This studio or revision no longer exists.")

        service.failure = APIError(message: "", statusCode: 400)
        await model.activate(ready, api: service)
        XCTAssertEqual(model.actionError, "The studio could not switch revisions.")
    }

    func testActivateSwitchesRevisionAndClearsTheFrameNotice() async {
        let service = FakeStudioService()
        let model = Studios()
        await model.open("music", api: service)
        model.frameNotice = "The studio stopped. Reopen it to start again."
        await model.loadDetail(api: service)
        XCTAssertNotNil(model.frameNotice, "the same revision keeps its notice")

        await model.activate(service.detail.revisions[1], api: service)
        XCTAssertEqual(service.activations, [1])
        XCTAssertEqual(model.detail?.activeRevision, 1)
        XCTAssertNil(model.frameNotice)
        XCTAssertEqual(model.entryAddress?.url.absoluteString, "rushdino-studio://music/1/index.html")
    }

    func testPollStartedBeforeAnActionIsDropped() async {
        let service = FakeStudioService()
        let model = Studios()
        await model.open("music", api: service)
        let stale = service.detail
        service.holdNextDetail = true
        let poll = Task { await model.loadDetail(api: service) }
        await service.waitUntilHeld()

        await model.activate(service.detail.revisions[1], api: service)
        XCTAssertEqual(model.detail?.activeRevision, 1)
        service.release(with: stale)
        await poll.value
        XCTAssertEqual(model.detail?.activeRevision, 1, "the older poll must not overwrite the action's result")
    }

    func testDeleteFailureStaysOpenAndSuccessReturnsToList() async {
        let service = FakeStudioService()
        let model = Studios()
        await model.open("music", api: service)

        service.failure = APIError(message: "", statusCode: 500)
        await model.delete(api: service)
        XCTAssertEqual(model.openID, "music")
        XCTAssertEqual(model.actionError, "The studio was not deleted.")

        service.failure = nil
        await model.delete(api: service)
        XCTAssertNil(model.openID)
        XCTAssertNil(model.detail)
        XCTAssertNil(model.actionError)
        XCTAssertEqual(service.deleted, ["music"])
        XCTAssertTrue(model.list.isEmpty)
        XCTAssertTrue(model.loaded)
    }

    func testLoadFailuresAreSeparateFromActionFailures() async {
        let service = FakeStudioService()
        let model = Studios()
        service.failure = APIError(message: "", statusCode: 500)
        await model.loadList(api: service)
        XCTAssertEqual(model.listError, "Studios could not be loaded.")
        await model.open("music", api: service)
        XCTAssertEqual(model.detailError, "This studio could not be loaded.")
        XCTAssertNil(model.actionError)

        service.failure = nil
        await model.loadDetail(api: service)
        XCTAssertNil(model.detailError)
        XCTAssertNotNil(model.detail)
    }
}

@MainActor
private final class FakeStudioService: StudioService, @unchecked Sendable {
    var failure: Error?
    var detail = FakeStudioService.studio(active: 2)
    var decisions: [(revision: Int, decision: StudioDecision)] = []
    var activations: [Int] = []
    var deleted: [String] = []
    var holdNextDetail = false
    private var held: CheckedContinuation<StudioDetail, Never>?
    private var heldWaiter: CheckedContinuation<Void, Never>?

    nonisolated func getStudios() async throws -> StudioListResponse {
        try await MainActor.run {
            if let failure { throw failure }
            let summaries = deleted.contains(detail.id) ? [] : [StudioSummary(
                id: detail.id, name: detail.name, description: nil, activeRevision: detail.activeRevision,
                entry: detail.entry, latestRevision: 3, awaitingApproval: detail.pendingRevision != nil,
                updatedAt: "2026-10-18T00:00:00Z"
            )]
            return StudioListResponse(studios: summaries)
        }
    }

    nonisolated func getStudio(_ id: String) async throws -> StudioDetail {
        let hold = try await MainActor.run { () throws -> Bool in
            if let failure { throw failure }
            let hold = holdNextDetail
            holdNextDetail = false
            return hold
        }
        if hold {
            return await withCheckedContinuation { continuation in
                Task { @MainActor in
                    self.held = continuation
                    self.heldWaiter?.resume()
                    self.heldWaiter = nil
                }
            }
        }
        return await MainActor.run { detail }
    }

    nonisolated func decideStudioRevision(_ id: String, revision: Int, decision: StudioDecision) async throws {
        try await MainActor.run {
            if let failure { throw failure }
            decisions.append((revision, decision))
        }
    }

    nonisolated func activateStudioRevision(_ id: String, revision: Int) async throws {
        try await MainActor.run {
            if let failure { throw failure }
            activations.append(revision)
            detail = Self.studio(active: revision)
        }
    }

    nonisolated func deleteStudio(_ id: String) async throws {
        try await MainActor.run {
            if let failure { throw failure }
            deleted.append(id)
        }
    }

    func waitUntilHeld() async {
        if held != nil { return }
        await withCheckedContinuation { heldWaiter = $0 }
    }

    func release(with value: StudioDetail) {
        held?.resume(returning: value)
        held = nil
    }

    static func studio(active: Int) -> StudioDetail {
        func revision(_ number: Int, _ status: StudioRevisionStatus, network: [String] = []) -> StudioRevision {
            StudioRevision(
                studioId: "music", revision: number, status: status, active: number == active,
                permissions: StudioPermissions(network: network), fileCount: 2, byteSize: 10, bundleHash: "h",
                author: "agent:main", decidedBy: nil, decidedAt: nil, createdAt: "2026-10-18T00:00:00Z"
            )
        }
        return StudioDetail(
            id: "music", name: "Music studio", description: nil, activeRevision: active, entry: "index.html",
            approvedPermissions: StudioPermissions(network: []),
            revisions: [revision(3, .awaitingApproval, network: ["cdn.jsdelivr.net"]), revision(1, .ready), revision(2, .ready)]
        )
    }
}
