import Foundation
import XCTest
@testable import RushDinoCore

final class StudioModelsTests: XCTestCase {
    private func revision(
        _ network: [String], status: StudioRevisionStatus = .awaitingApproval, author: String = "agent:main"
    ) -> StudioRevision {
        StudioRevision(
            studioId: "music", revision: 2, status: status, active: false,
            permissions: StudioPermissions(network: network), fileCount: 2, byteSize: 10,
            bundleHash: "abc", author: author, decidedBy: nil, decidedAt: nil,
            createdAt: "2026-10-18T00:00:00Z"
        )
    }

    func testListAndDetailDecodeServerShapes() throws {
        let list = try JSONDecoder().decode(StudioListResponse.self, from: Data(#"""
        {"studios": [{"id": "music", "name": "Music studio", "description": null, "activeRevision": 1,
          "entry": "index.html", "latestRevision": 2, "awaitingApproval": true, "updatedAt": "2026-10-18T00:00:00Z"}]}
        """#.utf8))
        XCTAssertEqual(list.studios.map(\.id), ["music"])
        XCTAssertEqual(list.studios[0].activeRevision, 1)
        XCTAssertTrue(list.studios[0].awaitingApproval)

        let detail = try JSONDecoder().decode(StudioDetail.self, from: Data(#"""
        {"id": "music", "name": "Music studio", "description": "Sketch songs", "activeRevision": null,
         "entry": null, "approvedPermissions": {"network": []},
         "revisions": [{"studioId": "music", "revision": 1, "status": "rejected", "active": false,
           "permissions": {"network": ["cdn.jsdelivr.net"]}, "fileCount": 2, "byteSize": 120,
           "bundleHash": "h", "author": "agent:main", "decidedBy": "operator", "decidedAt": "2026-10-18T00:01:00Z",
           "createdAt": "2026-10-18T00:00:00Z"}]}
        """#.utf8))
        XCTAssertNil(detail.activeRevision)
        XCTAssertEqual(detail.revisions[0].status, .rejected)
        XCTAssertEqual(detail.revisions[0].permissions.network, ["cdn.jsdelivr.net"])
        XCTAssertNil(detail.pendingRevision)
    }

    func testRequestedDomainsAreTheOnesNotYetApproved() {
        XCTAssertEqual(
            revision(["a.example.com", "cdn.jsdelivr.net"]).requestedDomains(beyond: StudioPermissions(network: ["cdn.jsdelivr.net"])),
            ["a.example.com"]
        )
        XCTAssertEqual(revision([]).requestedDomains(beyond: StudioPermissions(network: ["x.com"])), [])
    }

    func testOnlyAReadyInactiveRevisionCanBeActivated() {
        XCTAssertTrue(revision([], status: .ready).canActivate)
        XCTAssertFalse(revision([], status: .awaitingApproval).canActivate)
        XCTAssertFalse(revision([], status: .rejected).canActivate)
    }

    func testAgentAuthorsReadAsAgentNames() {
        XCTAssertEqual(revision([]).authorLabel, "Agent main")
        XCTAssertEqual(revision([], author: "kien").authorLabel, "kien")
    }

    func testAddressRoundTripsBetweenFrameURLAndFileRoute() throws {
        let address = try XCTUnwrap(StudioAddress(studioID: "music", revision: 3, path: "app/index.html"))
        XCTAssertEqual(address.url.absoluteString, "rushdino-studio://music/3/app/index.html")
        XCTAssertEqual(address.apiPath, "/api/studios/music/revisions/3/files/app/index.html")
        XCTAssertEqual(StudioAddress(url: address.url), address)

        let relative = try XCTUnwrap(URL(string: "style.css", relativeTo: address.url)?.absoluteURL)
        XCTAssertEqual(StudioAddress(url: relative)?.path, "app/style.css")

        let spaced = try XCTUnwrap(URL(string: "rushdino-studio://music/3/my%20song.js?v=1#top"))
        XCTAssertEqual(StudioAddress(url: spaced)?.path, "my song.js")
        XCTAssertEqual(StudioAddress(url: spaced)?.apiPath, "/api/studios/music/revisions/3/files/my%20song.js")
    }

    func testAddressRefusesURLsOutsideOneRevision() {
        let refused = [
            "https://music/3/index.html",
            "rushdino-studio://music/0/index.html",
            "rushdino-studio://music/x/index.html",
            "rushdino-studio://music/3/",
            "rushdino-studio://music/3",
            "rushdino-studio://music/3/a/../../4/index.html",
            "rushdino-studio://music/3/%2e%2e/secret",
            "rushdino-studio://music/3/a%2Fb.js",
            "rushdino-studio://music/3/a//b.js",
            "rushdino-studio://Music_1/3/index.html",
            "rushdino-studio://user@music/3/index.html",
            "rushdino-studio://music:8080/3/index.html",
        ]
        for value in refused {
            XCTAssertNil(URL(string: value).flatMap(StudioAddress.init(url:)), value)
        }
        XCTAssertNil(StudioAddress(studioID: "music", revision: 1, path: "../index.html"))
        XCTAssertNil(StudioAddress(studioID: "-music", revision: 1, path: "index.html"))
    }

    func testAddressScopeMatchesOnlyItsOwnRevision() throws {
        let address = try XCTUnwrap(StudioAddress(studioID: "music", revision: 3, path: "index.html"))
        XCTAssertTrue(address.isSameRevision(as: try XCTUnwrap(StudioAddress(studioID: "music", revision: 3, path: "b.js"))))
        XCTAssertFalse(address.isSameRevision(as: try XCTUnwrap(StudioAddress(studioID: "music", revision: 4, path: "index.html"))))
        XCTAssertFalse(address.isSameRevision(as: try XCTUnwrap(StudioAddress(studioID: "video", revision: 3, path: "index.html"))))
    }
}
