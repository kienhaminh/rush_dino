import RushDinoCore
import SwiftUI

struct WorkflowRevisionEditor: View {
    @State private var graph: WorkflowGraph
    @State private var criteriaText: String
    @State private var contractsJSON: String
    @State private var contractsError: String?
    let saving: Bool
    let save: (WorkflowGraph) -> Void
    let onCancel: () -> Void

    init(
        graph: WorkflowGraph,
        saving: Bool,
        save: @escaping (WorkflowGraph) -> Void,
        onCancel: @escaping () -> Void
    ) {
        _graph = State(initialValue: graph)
        _criteriaText = State(initialValue: graph.criteria.joined(separator: "\n"))
        _contractsJSON = State(initialValue: Self.contractsText(for: graph))
        self.saving = saving
        self.save = save
        self.onCancel = onCancel
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Revise workflow").font(.system(size: Theme.title, weight: .semibold))
                    Meta(text: "Creates a new graph revision")
                }
                Spacer()
                Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                Button("Save revision", action: saveRevision)
                    .buttonStyle(.primary)
                    .keyboardShortcut(.defaultAction)
                    .disabled(saving || graph.objective.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            Form {
                Section("Outcome") {
                    TextField("Objective", text: $graph.objective, axis: .vertical)
                    TextField("Acceptance criteria, one per line", text: $criteriaText, axis: .vertical)
                        .lineLimit(2...5)
                }
                Section("Nodes") {
                    ForEach($graph.nodes) { $node in
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(node.id).font(.system(size: Theme.secondary, weight: .semibold))
                                Spacer()
                                Button(role: .destructive) {
                                    removeNode(node.id)
                                } label: {
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.icon)
                                .hoverHint("Remove node")
                            }
                            Picker("Capability", selection: Binding(
                                get: { node.capability },
                                set: { value in
                                    node.capability = value
                                    if value == "function" { node.instructions = "" }
                                }
                            )) {
                                Text("Agent").tag("agent")
                                Text("Agent session").tag("agent_session")
                                Text("Function").tag("function")
                            }
                            if node.capability == "function" {
                                Meta(text: "Configure the registered function and JSON schemas in Advanced JSON contracts.")
                            } else {
                                TextField("Instructions", text: $node.instructions, axis: .vertical)
                                    .lineLimit(2...6)
                            }
                            if graph.schemaVersion >= 3 {
                                Meta(text: "Dependencies follow incoming edges in Advanced JSON contracts.")
                            } else {
                                TextField(
                                    "Dependencies (comma separated node IDs)",
                                    text: Binding(
                                        get: { node.dependsOn.joined(separator: ", ") },
                                        set: {
                                            node.dependsOn = $0.split(separator: ",")
                                                .map { $0.trimmingCharacters(in: .whitespaces) }
                                                .filter { !$0.isEmpty }
                                        }
                                    )
                                )
                            }
                            Meta(text: "\(node.capabilityLabel) · \(node.timeoutSeconds)s · up to \(node.maxAttempts) attempts")
                        }
                        .padding(.vertical, 5)
                    }
                    Button(action: addNode) {
                        Label("Add node", systemImage: "plus")
                    }
                }
                if graph.schemaVersion >= 3 {
                    Section("Advanced JSON contracts") {
                        Text("Edit graph input, JSON Schemas, explicit edge mappings, and per-node function arguments. The editor checks this JSON before saving.")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textSubtle)
                        TextEditor(text: Binding(
                            get: { contractsJSON },
                            set: {
                                contractsJSON = $0
                                contractsError = nil
                            }
                        ))
                        .font(.system(size: 11.5, design: .monospaced))
                        .lineSpacing(2)
                        .frame(minHeight: 190)
                        .scrollContentBackground(.hidden)
                        .padding(8)
                        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
                        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border) }
                        if let contractsError {
                            Label(contractsError, systemImage: "exclamationmark.triangle")
                                .font(.system(size: 12))
                                .foregroundStyle(Theme.danger)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            }
        }
        .padding(20)
        .background(Theme.canvas)
    }

    private func saveRevision() {
        var revised = graph
        revised.criteria = criteriaText.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        do {
            if revised.schemaVersion >= 3 {
                let contracts = try JSONDecoder().decode(
                    WorkflowGraphContracts.self,
                    from: Data(contractsJSON.utf8)
                )
                try contracts.apply(to: &revised)
            }
            contractsError = nil
            save(revised)
        } catch {
            contractsError = error.localizedDescription
        }
    }

    private func removeNode(_ id: String) {
        applyContractsBeforeNodeChange()
        graph.nodes.removeAll { $0.id == id }
        graph.edges.removeAll { $0.from == id || $0.to == id }
        for index in graph.nodes.indices {
            graph.nodes[index].dependsOn.removeAll { $0 == id }
        }
        if contractsError == nil { contractsJSON = Self.contractsText(for: graph) }
    }

    private func addNode() {
        applyContractsBeforeNodeChange()
        let ids = Set(graph.nodes.map(\.id))
        var suffix = graph.nodes.count + 1
        while ids.contains("step-\(suffix)") { suffix += 1 }
        let newNodeID = "step-\(suffix)"
        graph.nodes.append(WorkflowNode(
            id: newNodeID,
            instructions: "",
            capability: graph.schemaVersion >= 3 ? "agent_session" : "agent",
            agentId: nil,
            dependsOn: graph.nodes.last.map { [$0.id] } ?? [],
            inputs: [],
            outputs: [],
            timeoutSeconds: 300,
            maxAttempts: 1,
            inputSchema: graph.schemaVersion >= 3 ? .object(["type": .string("object")]) : nil,
            outputSchema: graph.schemaVersion >= 3 ? .object(["type": .string("object")]) : nil
        ))
        if graph.schemaVersion >= 3, let source = graph.nodes.dropLast().last?.id {
            graph.edges.append(WorkflowEdge(from: source, to: newNodeID))
            graph.nodes[graph.nodes.count - 1].dependsOn = [source]
        }
        if contractsError == nil { contractsJSON = Self.contractsText(for: graph) }
    }

    private func applyContractsBeforeNodeChange() {
        guard graph.schemaVersion >= 3 else { return }
        do {
            let contracts = try JSONDecoder().decode(WorkflowGraphContracts.self, from: Data(contractsJSON.utf8))
            try contracts.apply(to: &graph)
            contractsError = nil
        } catch {
            contractsError = error.localizedDescription
        }
    }

    private static func contractsText(for graph: WorkflowGraph) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(WorkflowGraphContracts(graph: graph)) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}

private struct WorkflowGraphContracts: Codable {
    var input: JSONValue
    var inputSchema: JSONValue?
    var edges: [WorkflowEdge]
    var nodes: [WorkflowNodeContract]

    init(graph: WorkflowGraph) {
        input = graph.input
        inputSchema = graph.inputSchema
        edges = graph.edges
        nodes = graph.nodes.map(WorkflowNodeContract.init)
    }

    enum CodingKeys: String, CodingKey { case input, inputSchema, edges, nodes }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        input = try container.decodeIfPresent(JSONValue.self, forKey: .input) ?? .object([:])
        inputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .inputSchema)
        edges = try container.decodeIfPresent([WorkflowEdge].self, forKey: .edges) ?? []
        nodes = try container.decodeIfPresent([WorkflowNodeContract].self, forKey: .nodes) ?? []
    }

    func apply(to graph: inout WorkflowGraph) throws {
        let graphIDs = Set(graph.nodes.map(\.id))
        let contractIDs = nodes.map(\.id)
        guard Set(contractIDs).count == contractIDs.count, Set(contractIDs) == graphIDs else {
            throw WorkflowContractsError.nodeSetMismatch
        }
        graph.input = input
        graph.inputSchema = inputSchema
        graph.edges = edges
        let byID = Dictionary(uniqueKeysWithValues: nodes.map { ($0.id, $0) })
        for index in graph.nodes.indices {
            guard let contract = byID[graph.nodes[index].id] else { continue }
            graph.nodes[index].function = contract.function
            graph.nodes[index].inputSchema = contract.inputSchema
            graph.nodes[index].outputSchema = contract.outputSchema
            graph.nodes[index].arguments = contract.arguments
            graph.nodes[index].dependsOn = edges
                .filter { $0.to == graph.nodes[index].id && $0.from != "__input" }
                .map(\.from)
        }
    }
}

private struct WorkflowNodeContract: Codable {
    var id: String
    var function: String?
    var inputSchema: JSONValue?
    var outputSchema: JSONValue?
    var arguments: JSONValue

    init(_ node: WorkflowNode) {
        id = node.id
        function = node.function
        inputSchema = node.inputSchema
        outputSchema = node.outputSchema
        arguments = node.arguments
    }

    enum CodingKeys: String, CodingKey { case id, function, inputSchema, outputSchema, arguments }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        function = try container.decodeIfPresent(String.self, forKey: .function)
        inputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .inputSchema)
        outputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .outputSchema)
        arguments = try container.decodeIfPresent(JSONValue.self, forKey: .arguments) ?? .object([:])
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encodeIfPresent(function, forKey: .function)
        try container.encodeIfPresent(inputSchema, forKey: .inputSchema)
        try container.encodeIfPresent(outputSchema, forKey: .outputSchema)
        if arguments != .object([:]) { try container.encode(arguments, forKey: .arguments) }
    }
}

private enum WorkflowContractsError: LocalizedError {
    case nodeSetMismatch

    var errorDescription: String? { "Advanced contracts must include exactly one entry for every node ID." }
}
