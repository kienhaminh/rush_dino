import Foundation
import XCTest
@testable import RushDinoCore

final class WorkflowModelsTests: XCTestCase {
    func testWorkflowListAndGraphDetailDecodeTypedFields() throws {
        let listJSON = #"""
        {"items":[{"workId":"work_1","objective":"Ship feature","state":"running",
          "reason":null,"workVersion":4,"revisionId":"rev_2","conversationId":"desktop",
          "createdAt":"2026-09-25T09:00:00Z","updatedAt":"2026-09-25T09:01:00Z"}]}
        """#
        let list = try JSONDecoder().decode(WorkflowListResponse.self, from: Data(listJSON.utf8))
        XCTAssertEqual(list.items.map(\.workId), ["work_1"])
        XCTAssertEqual(list.items.first?.conversationId, "desktop")

        let detailJSON = #"""
        {"workId":"work_1","objective":"Ship feature","state":"running","reason":"Node executing",
         "workVersion":4,"revisionId":"rev_2","conversationId":"desktop",
         "createdAt":"2026-09-25T09:00:00Z","updatedAt":"2026-09-25T09:01:00Z",
         "verificationMethod":"model_assessed_with_source_quotes",
         "graph":{"schemaVersion":2,"objective":"Ship feature","criteria":["Tests pass"],
           "maxConcurrency":2,"nodes":[{"id":"build","instructions":"Build it","capability":"agent",
             "agentId":"coder","dependsOn":[],"inputs":["source"],"outputs":["patch"],
             "timeoutSeconds":300,"maxAttempts":2}]},
        "attempts":[{"attemptId":"old","revisionId":"rev_1","ordinal":1,"nodeId":"build",
           "status":"succeeded","output":"old result","error":null,"startedAt":"then","completedAt":"then"},
          {"attemptId":"a1","revisionId":"rev_2","ordinal":1,"nodeId":"build","status":"succeeded","output":"done",
           "error":null,"startedAt":"2026-09-25T09:00:01Z","completedAt":"2026-09-25T09:00:02Z"}],
        "deliveries":[{"messageId":"msg-1","channel":"telegram","status":"delivered",
          "error":null,"createdAt":"2026-09-25T09:02:00Z"},
          {"messageId":"msg-2","channel":null,"status":"unknown",
           "error":"No acknowledgement received","createdAt":"2026-09-25T09:03:00Z"}],
         "availableActions":["retry"]}
        """#
        let detail = try JSONDecoder().decode(WorkflowDetail.self, from: Data(detailJSON.utf8))
        XCTAssertEqual(detail.graph.schemaVersion, 2)
        XCTAssertEqual(detail.graph.nodes.first?.dependsOn, [])
        XCTAssertEqual(detail.graph.nodes.first?.capability, "agent")
        XCTAssertEqual(detail.attempts.first?.output, "old result")
        XCTAssertEqual(detail.attempts.first?.revisionId, "rev_1")
        XCTAssertEqual(detail.currentRevisionAttempts.map(\.attemptId), ["a1"])
        XCTAssertEqual(detail.currentRevisionAttempts.first?.output, "done")
        XCTAssertEqual(detail.verificationMethod, "model_assessed_with_source_quotes")
        XCTAssertEqual(detail.deliveries?.map(\.status), ["delivered", "unknown"])
        XCTAssertNil(detail.deliveries?.last?.channel)
        XCTAssertEqual(detail.deliveries?.last?.error, "No acknowledgement received")
        XCTAssertEqual(detail.availableActions, ["retry"])
        XCTAssertEqual(detail.summary.workVersion, 4)
    }

    func testWorkflowDetailDecodesWhenDeliveriesAreNotReported() throws {
        let json = #"""
        {"workId":"work_2","objective":"Ship feature","state":"queued","workVersion":1,
         "graph":{"schemaVersion":2,"objective":"Ship feature","criteria":["Tests pass"],
          "nodes":[{"id":"build","instructions":"Build it","capability":"agent","dependsOn":[],
           "inputs":[],"outputs":[],"timeoutSeconds":30,"maxAttempts":1}],"maxConcurrency":1},
         "attempts":[],"availableActions":["start"]}
        """#
        let detail = try JSONDecoder().decode(WorkflowDetail.self, from: Data(json.utf8))
        XCTAssertNil(detail.deliveries)
    }

    func testWorkflowCommandEncodesExpectedVersionAndGraph() throws {
        let graph = WorkflowGraph(
            schemaVersion: 2,
            objective: "Ship feature",
            criteria: ["Tests pass"],
            nodes: [WorkflowNode(
                id: "build",
                instructions: "Build it",
                capability: "agent",
                agentId: "coder",
                dependsOn: [],
                inputs: ["source"],
                outputs: ["patch"],
                timeoutSeconds: 300,
                maxAttempts: 2
            )],
            maxConcurrency: 1
        )
        let command = WorkflowCommandRequest(
            action: "revise",
            commandId: "cmd-1",
            expectedVersion: 7,
            graph: graph
        )
        let json = try XCTUnwrap(JSONValue.parse(JSONEncoder().encode(command)).objectValue)
        XCTAssertEqual(json["action"], .string("revise"))
        XCTAssertEqual(json["commandId"], .string("cmd-1"))
        XCTAssertEqual(json["expectedVersion"], .number(7))
        XCTAssertEqual(json["graph"]?["schemaVersion"], .number(2))

        let roundTrip = try JSONDecoder().decode(WorkflowGraph.self, from: JSONEncoder().encode(graph))
        let node = try XCTUnwrap(roundTrip.nodes.first)
        XCTAssertEqual(node.capability, "agent")
        XCTAssertEqual(node.agentId, "coder")
        XCTAssertEqual(node.inputs, ["source"])
        XCTAssertEqual(node.outputs, ["patch"])
        XCTAssertEqual(node.timeoutSeconds, 300)
        XCTAssertEqual(node.maxAttempts, 2)
    }

    func testWorkflowLinkParsesOnlyRushDinoWorkflowURLs() throws {
        let target = try XCTUnwrap(URL(string: "rushdino://workflows/work_42"))
        let link = try XCTUnwrap(WorkflowLink(url: target))
        XCTAssertEqual(link.workId, "work_42")
        XCTAssertEqual(link.url?.absoluteString, target.absoluteString)
        XCTAssertNil(WorkflowLink(url: try XCTUnwrap(URL(string: "https://example.com/workflows/work_42"))))
        XCTAssertNil(WorkflowLink(url: try XCTUnwrap(URL(string: "rushdino://settings"))))
        XCTAssertNil(WorkflowLink(url: try XCTUnwrap(URL(string: "rushdino://workflows/work_42/extra"))))
    }

    func testConversationListDecodesOwnedSources() throws {
        let json = #"""
        {"items":[{"id":"desktop","title":"Desktop","createdAt":"now","updatedAt":"now",
          "ownerId":"local","source":"desktop","kind":"user"}]}
        """#
        let conversations = try JSONDecoder().decode(ConversationListResponse.self, from: Data(json.utf8))
        XCTAssertEqual(conversations.items.first?.id, "desktop")
        XCTAssertEqual(conversations.items.first?.source, "desktop")
        XCTAssertEqual(conversations.items.first?.kind, "user")
        XCTAssertEqual(conversations.items.first?.ownerID, "local")
        XCTAssertEqual(conversations.items.first?.createdAt, "now")
        XCTAssertEqual(conversations.items.first?.updatedAt, "now")
    }

    func testConversationListAcceptsInitialSnakeCaseFields() throws {
        let json = #"""
        {"items":[{"id":"legacy","created_at":"then","updated_at":"now",
          "owner_id":"local","source":"legacy","kind":"user"}]}
        """#
        let conversation = try XCTUnwrap(
            JSONDecoder().decode(ConversationListResponse.self, from: Data(json.utf8)).items.first
        )
        XCTAssertEqual(conversation.ownerID, "local")
        XCTAssertEqual(conversation.createdAt, "then")
        XCTAssertEqual(conversation.updatedAt, "now")
    }

    func testConversationSelectionPreservesOwnedChoiceAndFallsBackToDesktop() throws {
        let json = #"""
        {"items":[{"id":"desktop","source":"desktop","kind":"user"},
          {"id":"telegram-1","source":"telegram","kind":"user"}]}
        """#
        let conversations = try JSONDecoder().decode(ConversationListResponse.self, from: Data(json.utf8)).items
        XCTAssertEqual(
            ConversationSelection.resolve(persistedID: "telegram-1", available: conversations),
            "telegram-1"
        )
        XCTAssertEqual(
            ConversationSelection.resolve(persistedID: "deleted-id", available: conversations),
            ConversationSelection.desktopDefaultID
        )
        XCTAssertEqual(
            ConversationSelection.resolve(persistedID: nil, available: []),
            ConversationSelection.desktopDefaultID
        )
    }
}
