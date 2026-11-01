import Foundation
import XCTest
@testable import RushDinoCore

final class WorkflowModelsTests: XCTestCase {
    func testWorkflowListAndGraphDetailDecodeTypedFields() throws {
        let listJSON = #"""
        {"items":[{"workflowId":"work_1","objective":"Ship feature","state":"running",
          "reason":null,"workflowVersion":4,"revisionId":"rev_2","conversationId":"desktop",
          "createdAt":"2026-09-25T09:00:00Z","updatedAt":"2026-09-25T09:01:00Z"}]}
        """#
        let list = try JSONDecoder().decode(WorkflowListResponse.self, from: Data(listJSON.utf8))
        XCTAssertEqual(list.items.map(\.workflowId), ["work_1"])
        XCTAssertEqual(list.items.first?.conversationId, "desktop")
        XCTAssertThrowsError(try JSONDecoder().decode(WorkflowSummary.self, from: Data(#"{"planId":"work_1"}"#.utf8)))

        let detailJSON = #"""
        {"workflowId":"work_1","objective":"Ship feature","state":"running","reason":"Node executing",
         "workflowVersion":4,"revisionId":"rev_2","projectId":"proj_123","conversationId":"desktop",
         "createdAt":"2026-09-25T09:00:00Z","updatedAt":"2026-09-25T09:01:00Z",
         "verificationMethod":"model_assessed_with_source_quotes",
         "graph":{"schemaVersion":2,"objective":"Ship feature","criteria":["Tests pass"],
           "maxConcurrency":2,"nodes":[{"id":"build","instructions":"Build it","capability":"agent",
             "agentId":"coder","dependsOn":[],"inputs":["source"],"outputs":["patch"],
             "timeoutSeconds":300,"maxAttempts":2}]},
        "attempts":[{"attemptId":"old","revisionId":"rev_1","ordinal":1,"nodeId":"build",
           "status":"succeeded","output":"old result","error":null,"startedAt":"then","completedAt":"then"},
          {"attemptId":"a1","revisionId":"rev_2","ordinal":1,"nodeId":"build","status":"succeeded",
           "input":{"source":"release-notes.md"},"output":"done",
           "error":null,"startedAt":"2026-09-25T09:00:01Z","completedAt":"2026-09-25T09:00:02Z"}],
         "availableActions":["retry"]}
        """#
        let detail = try JSONDecoder().decode(WorkflowDetail.self, from: Data(detailJSON.utf8))
        XCTAssertEqual(detail.graph.schemaVersion, 2)
        XCTAssertEqual(detail.graph.input, .object([:]))
        XCTAssertNil(detail.graph.inputSchema)
        XCTAssertTrue(detail.graph.edges.isEmpty)
        let legacyNode = try XCTUnwrap(detail.graph.nodes.first)
        XCTAssertNil(legacyNode.function)
        XCTAssertNil(legacyNode.inputSchema)
        XCTAssertNil(legacyNode.outputSchema)
        XCTAssertEqual(legacyNode.arguments, .object([:]))
        XCTAssertEqual(detail.graph.nodes.first?.dependsOn, [])
        XCTAssertEqual(detail.graph.nodes.first?.capability, "agent")
        XCTAssertEqual(detail.attempts.first?.output, "old result")
        XCTAssertEqual(detail.attempts.first?.revisionId, "rev_1")
        XCTAssertEqual(detail.currentRevisionAttempts.map(\.attemptId), ["a1"])
        XCTAssertEqual(detail.currentRevisionAttempts.first?.input?["source"], .string("release-notes.md"))
        XCTAssertEqual(detail.currentRevisionAttempts.first?.output, "done")
        XCTAssertEqual(detail.verificationMethod, "model_assessed_with_source_quotes")
        XCTAssertEqual(detail.availableActions, ["retry"])
        XCTAssertEqual(detail.projectId, "proj_123")
        XCTAssertEqual(detail.summary.workflowVersion, 4)
    }

    func testWorkflowTemplateResponsesDecodeVersionedProjectScopedGraphs() throws {
        let listJSON = #"""
        {"items":[{"templateId":"wftpl_1","name":"Release review","version":3,
          "createdAt":"2026-10-01T09:00:00Z","updatedAt":"2026-10-06T09:00:00Z"}]}
        """#
        let list = try JSONDecoder().decode(WorkflowTemplateListResponse.self, from: Data(listJSON.utf8))
        let summary = try XCTUnwrap(list.items.first)
        XCTAssertEqual(summary.id, "wftpl_1")
        XCTAssertEqual(summary.name, "Release review")
        XCTAssertEqual(summary.version, 3)

        let detailJSON = #"""
        {"templateId":"wftpl_1","name":"Release review","version":2,"currentVersion":3,
         "graph":{"schemaVersion":3,"objective":"Review a release","criteria":["Report findings"],
           "maxConcurrency":1,"input":{"release":"1.2.3"},
           "inputSchema":{"type":"object","required":["release"]},"nodes":[
             {"id":"review","instructions":"Review the release","capability":"agent_session","agentId":"reviewer",
              "dependsOn":[],"inputs":[],"outputs":[],"inputSchema":{"type":"object"},
              "outputSchema":{"type":"object"},"timeoutSeconds":300,"maxAttempts":1}],
           "edges":[{"from":"__input","to":"review","mappings":[
             {"fromPointer":"/release","toPointer":"/release"}]}]},
         "inputSchema":{"type":"object","required":["release"]},"graphDigest":"digest"}
        """#
        let detail = try JSONDecoder().decode(WorkflowTemplateDetail.self, from: Data(detailJSON.utf8))
        XCTAssertEqual(detail.id, "wftpl_1")
        XCTAssertEqual(detail.version, 2)
        XCTAssertEqual(detail.currentVersion, 3)
        XCTAssertEqual(detail.graph.schemaVersion, 3)
        XCTAssertEqual(detail.graph.input["release"], .string("1.2.3"))
        XCTAssertEqual(detail.graph.edges.first?.mappings.first?.fromPointer, "/release")
        XCTAssertEqual(detail.inputSchema["required"]?.arrayValue, [.string("release")])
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

    func testVersionThreeGraphContractsSurviveDecodeAndRevisionEncoding() throws {
        let json = #"""
        {
          "schemaVersion":3,
          "objective":"Publish the report",
          "criteria":["The report is available"],
          "maxConcurrency":2,
          "input":{"release":"1.2.3","includeDrafts":false},
          "inputSchema":{"type":"object","required":["release"],"properties":{"release":{"type":"string"},"includeDrafts":{"type":"boolean"}}},
          "nodes":[
            {"id":"collect","instructions":"","capability":"function",
             "function":"release.collect","arguments":{"limit":10},
             "inputSchema":{"type":"object"},"outputSchema":{"type":"object","required":["notes"]},
             "dependsOn":[],"inputs":[],"outputs":["notes"],"timeoutSeconds":60,"maxAttempts":1},
            {"id":"review","instructions":"Review the release notes","capability":"agent_session","agentId":"reviewer",
             "arguments":{"mode":"strict"},
             "inputSchema":{"type":"object","required":["notes"]},"outputSchema":{"type":"object"},
             "dependsOn":["collect"],"inputs":["notes"],"outputs":["verdict"],"timeoutSeconds":300,"maxAttempts":2}
          ],
          "edges":[
            {"from":"__input","to":"collect","mappings":[{"fromPointer":"/release","toPointer":"/version"}]},
            {"from":"collect","to":"review","mappings":[{"fromPointer":"/notes","toPointer":"/notes"}]}
          ]
        }
        """#

        let graph = try JSONDecoder().decode(WorkflowGraph.self, from: Data(json.utf8))
        let command = WorkflowCommandRequest(
            action: "revise", commandId: "revise-v3", expectedVersion: 2, graph: graph
        )
        let encoded = try JSONValue.parse(JSONEncoder().encode(command))
        let original = try JSONValue.parse(Data(json.utf8))
        XCTAssertEqual(encoded["graph"], original, "Editing a revision must preserve the server's contracts and mappings")
    }

    func testWorkflowLinkParsesOnlyRushDinoWorkflowURLs() throws {
        let target = try XCTUnwrap(URL(string: "rushdino://workflows/work_42"))
        let link = try XCTUnwrap(WorkflowLink(url: target))
        XCTAssertEqual(link.workflowId, "work_42")
        XCTAssertEqual(link.url?.absoluteString, target.absoluteString)
        XCTAssertNil(WorkflowLink(url: try XCTUnwrap(URL(string: "https://example.com/workflows/work_42"))))
        XCTAssertNil(WorkflowLink(url: try XCTUnwrap(URL(string: "rushdino://plans/work_42"))))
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
