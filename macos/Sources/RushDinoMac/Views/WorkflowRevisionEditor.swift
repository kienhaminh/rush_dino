import RushDinoCore
import SwiftUI

struct WorkflowRevisionEditor: View {
    @State private var graph: WorkflowGraph
    @State private var criteriaText: String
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
                Button("Save revision") {
                    graph.criteria = criteriaText.split(whereSeparator: \.isNewline)
                        .map { $0.trimmingCharacters(in: .whitespaces) }
                        .filter { !$0.isEmpty }
                    save(graph)
                }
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
                                    let removedID = node.id
                                    graph.nodes.removeAll { $0.id == removedID }
                                    for index in graph.nodes.indices {
                                        graph.nodes[index].dependsOn.removeAll { $0 == removedID }
                                    }
                                } label: {
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.icon)
                                .hoverHint("Remove node")
                            }
                            TextField("Instructions", text: $node.instructions, axis: .vertical)
                                .lineLimit(2...6)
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
                            Meta(text: "\(node.capability) · \(node.timeoutSeconds)s · up to \(node.maxAttempts) attempts")
                        }
                        .padding(.vertical, 5)
                    }
                    Button {
                        let ids = Set(graph.nodes.map(\.id))
                        var suffix = graph.nodes.count + 1
                        while ids.contains("step-\(suffix)") { suffix += 1 }
                        graph.nodes.append(WorkflowNode(
                            id: "step-\(suffix)",
                            instructions: "",
                            capability: "agent",
                            agentId: nil,
                            dependsOn: graph.nodes.last.map { [$0.id] } ?? [],
                            inputs: [],
                            outputs: [],
                            timeoutSeconds: 300,
                            maxAttempts: 1
                        ))
                    } label: {
                        Label("Add node", systemImage: "plus")
                    }
                }
            }
        }
        .padding(20)
        .background(Theme.canvas)
    }
}
