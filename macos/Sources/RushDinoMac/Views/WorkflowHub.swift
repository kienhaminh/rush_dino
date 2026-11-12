import RushDinoCore
import SwiftUI

enum WorkflowHubTab: String, CaseIterable {
    case workflows = "Workflows"
    case node = "Node"
    case criteria = "Criteria"
}

/// Opens the popup on a given tab; used by the pages smoke to render each one.
struct WorkflowHubPreview {
    let tab: WorkflowHubTab
    let open: Bool
}

extension EnvironmentValues {
    @Entry var workflowHubPreview: WorkflowHubPreview?
}

/// The popup at the bottom left of the workflow canvas: every workflow, the selected node, and its criteria.
struct WorkflowHub: View {
    @Bindable var store: AppStore
    let workflow: WorkflowDetail
    let model: WorkflowGraphModel
    let selected: WorkflowNodeItem?
    let agentName: (WorkflowNode) -> String
    let sourceLabel: String
    @Binding var tab: WorkflowHubTab
    @Binding var open: Bool
    let select: (String) -> Void
    let openSource: (String) -> Void
    let openTrace: (WorkflowAttempt) -> Void
    let resume: (WorkflowSummary) -> Void

    private var criteria: [WorkflowCriterion] { WorkflowCriterion.all(workflow: workflow, model: model) }

    private var metBadge: String {
        let specs = criteria.filter(\.isSpec)
        if specs.isEmpty { return "\(criteria.count)" }
        return "\(specs.filter { $0.state == .met }.count)/\(specs.count)"
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 2) {
                ForEach(WorkflowHubTab.allCases, id: \.self) { item in
                    HubTab(title: item.rawValue, count: count(item), selected: open && tab == item) {
                        tab = item
                        open = true
                    }
                }
                Spacer(minLength: 0)
                Button { open.toggle() } label: {
                    Image(systemName: open ? "chevron.down" : "chevron.up").font(.system(size: 11, weight: .semibold))
                }
                .buttonStyle(.icon)
                .accessibilityLabel(open ? "Collapse" : "Expand")
            }
            .padding(.horizontal, 8)
            .frame(height: 46)
            if open {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        switch tab {
                        case .workflows: workflowsTab
                        case .node: nodeTab
                        case .criteria: criteriaTab
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 4)
                    .padding(.bottom, 16)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .scrollIndicators(.never)
                .frame(height: 340)
            }
        }
        .frame(width: 448)
        .popupSurface(radius: Theme.Radius.lg)
    }

    private func count(_ item: WorkflowHubTab) -> String? {
        switch item {
        case .workflows: "\(store.workflows.count)"
        case .node: nil
        case .criteria: metBadge
        }
    }

    // MARK: Workflows

    private var workflowsTab: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(store.workflows) { item in
                WorkflowRow(
                    workflow: item,
                    selected: item.workflowId == workflow.workflowId,
                    progress: item.workflowId == workflow.workflowId ? "\(model.count(.done)) of \(model.items.count) done" : nil,
                    killSwitchEngaged: store.killSwitchEngaged,
                    commandPending: store.workflowCommandPending,
                    open: { store.openWorkflow(item.workflowId) },
                    resume: { resume(item) }
                )
            }
            if let id = workflow.conversationId {
                Button { openSource(id) } label: {
                    Label(sourceLabel, systemImage: "bubble.left")
                        .font(.system(size: 11.5))
                        .lineLimit(1)
                }
                .buttonStyle(.ghost)
                .controlSize(.small)
                .padding(.top, 10)
            }
        }
    }

    // MARK: Node

    @ViewBuilder private var nodeTab: some View {
        if let item = selected {
            HStack(spacing: 8) {
                WorkflowStateIcon(state: item.state)
                Text(item.title).font(.system(size: 13.5, weight: .bold)).help(item.node.id)
                WorkflowStatePill(state: item.state)
                Spacer(minLength: 6)
                Text("Attempt \(max(item.attemptCount, 1)) of \(item.node.maxAttempts)")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .help("Time limit: \(timeLimitName(item.node.timeoutSeconds))")
            }
            .padding(.bottom, 12)
            assignment(item)
            if item.state == .waiting {
                HStack(spacing: 10) {
                    Image(systemName: "hand.raised").font(.system(size: 12)).foregroundStyle(Theme.attentionFill)
                    Text("This step asked you a question in Chat.").font(.system(size: 12.5))
                    Spacer(minLength: 6)
                    Button("Open Chat") { store.openMainChat() }
                        .controlSize(.small)
                }
                .padding(.vertical, 9)
                .padding(.leading, 12)
                .padding(.trailing, 10)
                .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
                .padding(.bottom, 12)
            } else {
                Text(item.node.instructions)
                    .font(.system(size: 12.5))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, 10)
            }
            if !item.node.covers.isEmpty {
                FlowRow {
                    Text("Covers").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
                    ForEach(item.node.covers, id: \.self) { reference in
                        WorkflowChip(title: coverTitle(reference), state: nil)
                            .help(specCriterionName(reference))
                    }
                }
            }
            if workflow.graph.schemaVersion >= 3 {
                workflowInput
                nodeContracts(item)
            }
            exchange(item)
            attempts(item)
        } else {
            Text("This revision has no nodes.")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textSubtle)
                .padding(.top, 8)
        }
    }

    private func coverTitle(_ reference: String) -> String {
        criteria.first { $0.reference == reference }?.title ?? specCriterionName(reference)
    }

    private func assignment(_ item: WorkflowNodeItem) -> some View {
        let agent = store.agents.first { $0.id == item.node.agentId }
        return HStack(spacing: 11) {
            if item.node.capability == "function" {
                Text("ƒ")
                    .font(.system(size: 22, weight: .medium))
                    .foregroundStyle(Theme.accent)
                    .frame(width: 34, height: 34)
                    .background(Theme.accentSurface, in: RoundedRectangle(cornerRadius: 10))
            } else {
                AgentAvatar(id: item.node.agentId ?? "", name: agent?.name, size: 34)
            }
            VStack(alignment: .leading, spacing: 0) {
                Text(assignmentTitle(item.node)).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                Text(assignmentDetail(item.node, agent: agent))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Text(assignmentStatus(item))
                .font(.system(size: 11.5))
                .foregroundStyle(item.state == .running ? Theme.text : Theme.textSubtle)
                .lineLimit(1)
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 12)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 12))
        .padding(.bottom, 10)
    }

    private func assignmentTitle(_ node: WorkflowNode) -> String {
        switch node.capability {
        case "function": "Function"
        case "agent_session": "Agent session · \(agentName(node))"
        default: agentName(node)
        }
    }

    private func assignmentDetail(_ node: WorkflowNode, agent: AgentSummary?) -> String {
        if node.capability == "function" { return node.function ?? "Function is not configured" }
        return agent?.description.isEmpty == false ? agent!.description : "Assigned to this step"
    }

    private func assignmentStatus(_ item: WorkflowNodeItem) -> String {
        let line = model.statusLine(item)
        switch item.state {
        case .running: return line.replacingOccurrences(of: "Running", with: "Working")
        case .done: return line.replacingOccurrences(of: "Done", with: "Completed")
        default: return line
        }
    }

    @ViewBuilder private func exchange(_ item: WorkflowNodeItem) -> some View {
        if workflow.graph.schemaVersion >= 3 {
            explicitMappings(item)
        } else {
            VStack(alignment: .leading, spacing: 0) {
                HubLabel("Takes in")
                if item.node.dependsOn.isEmpty {
                    Text("Nothing · this step starts the workflow")
                        .font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
                } else {
                    ForEach(item.node.inputs, id: \.self) { input in
                        FlowRow {
                            Text("←").foregroundStyle(Theme.textSubtle).frame(width: 12)
                            Text(plainName(input)).font(.system(size: 12.5, weight: .medium)).foregroundStyle(Theme.text)
                            if let producer = model.producer(of: input, for: item) {
                                Text("from").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
                                nodeChip(producer)
                            }
                        }
                        .padding(.bottom, 3)
                    }
                }
                HubLabel("Produces").padding(.top, 8)
                ForEach(item.node.outputs, id: \.self) { output in
                    let consumers = model.consumers(of: output, from: item)
                    FlowRow {
                        Text("→").foregroundStyle(Theme.textSubtle).frame(width: 12)
                        Text(plainName(output)).font(.system(size: 12.5, weight: .medium)).foregroundStyle(Theme.text)
                        if consumers.isEmpty {
                            Text("· final result").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
                        } else {
                            Text("for").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
                            ForEach(consumers) { nodeChip($0) }
                        }
                    }
                    .padding(.bottom, 3)
                }
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.textMuted)
            .padding(.top, 12)
        }
    }

    private func explicitMappings(_ item: WorkflowNodeItem) -> some View {
        let incoming = workflow.graph.edges.enumerated().filter { $0.element.to == item.id }
        let outgoing = workflow.graph.edges.enumerated().filter { $0.element.from == item.id }
        return VStack(alignment: .leading, spacing: 0) {
            HubLabel("Input mappings")
            if incoming.isEmpty {
                Text("Nothing is mapped into this node.")
                    .font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
            } else {
                ForEach(incoming, id: \.offset) { _, edge in
                    if edge.mappings.isEmpty {
                        mappingRow(source: edge.from, fromPointer: "(none)", toPointer: "(none)")
                    } else {
                        ForEach(Array(edge.mappings.enumerated()), id: \.offset) { _, mapping in
                            mappingRow(source: edge.from, fromPointer: mapping.fromPointer, toPointer: mapping.toPointer)
                        }
                    }
                }
            }
            HubLabel("Output mappings").padding(.top, 9)
            if outgoing.isEmpty {
                Text("Final result · no downstream nodes")
                    .font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
            } else {
                ForEach(outgoing, id: \.offset) { _, edge in
                    if edge.mappings.isEmpty {
                        mappingRow(target: edge.to, fromPointer: "(none)", toPointer: "(none)")
                    } else {
                        ForEach(Array(edge.mappings.enumerated()), id: \.offset) { _, mapping in
                            mappingRow(target: edge.to, fromPointer: mapping.fromPointer, toPointer: mapping.toPointer)
                        }
                    }
                }
            }
        }
        .font(.system(size: 12))
        .foregroundStyle(Theme.textMuted)
        .padding(.top, 12)
    }

    private func mappingRow(
        source: String? = nil,
        target: String? = nil,
        fromPointer: String,
        toPointer: String
    ) -> some View {
        FlowRow {
            if let source {
                Text(source == "__input" ? "Workflow input" : model.item(source)?.title ?? plainName(source))
                    .foregroundStyle(Theme.textSubtle)
            }
            if let target {
                Text(model.item(target)?.title ?? plainName(target))
                    .foregroundStyle(Theme.textSubtle)
            }
            Text(fromPointer)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(Theme.text)
                .textSelection(.enabled)
            Image(systemName: "arrow.right").font(.system(size: 9)).foregroundStyle(Theme.textSubtle)
            Text(toPointer)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(Theme.text)
                .textSelection(.enabled)
        }
        .padding(.bottom, 4)
    }

    @ViewBuilder private var workflowInput: some View {
        if workflow.graph.inputSchema != nil || workflow.graph.input != .object([:]) {
            HubLabel("Workflow input").padding(.top, 12)
            DisclosureGroup("Input value and schema") {
                if workflow.graph.input != .object([:]) {
                    jsonEvidence("Input", value: workflow.graph.input)
                }
                if let schema = workflow.graph.inputSchema {
                    jsonEvidence("JSON Schema", value: schema)
                }
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.textMuted)
        }
    }

    @ViewBuilder private func nodeContracts(_ item: WorkflowNodeItem) -> some View {
        HubLabel("Node contract").padding(.top, 12)
        VStack(alignment: .leading, spacing: 5) {
            Text("\(item.node.capabilityLabel)\(item.node.function.map { " · \($0)" } ?? "")")
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(Theme.text)
            if item.node.arguments != .object([:]) {
                DisclosureGroup("Static arguments") {
                    jsonEvidence("", value: item.node.arguments)
                }
                .font(.system(size: 11.5))
            }
            if let schema = item.node.inputSchema {
                DisclosureGroup("Input JSON Schema") {
                    jsonEvidence("", value: schema)
                }
                .font(.system(size: 11.5))
            }
            if let schema = item.node.outputSchema {
                DisclosureGroup("Output JSON Schema") {
                    jsonEvidence("", value: schema)
                }
                .font(.system(size: 11.5))
            }
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder private func jsonEvidence(_ title: String, value: JSONValue) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if !title.isEmpty {
                Text(title).font(.system(size: 10.5, weight: .medium)).foregroundStyle(Theme.textSubtle)
            }
            Text(value.pretty)
                .font(.system(size: 10.5, design: .monospaced))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(7)
        .background(Theme.canvas, in: RoundedRectangle(cornerRadius: 7))
        .padding(.top, 5)
    }

    private func nodeChip(_ item: WorkflowNodeItem) -> some View {
        Button { select(item.id) } label: { WorkflowChip(title: item.title, state: item.state) }
            .buttonStyle(.plain)
            .help(item.node.id)
    }

    @ViewBuilder private func attempts(_ item: WorkflowNodeItem) -> some View {
        let own = workflow.currentRevisionAttempts.filter { $0.nodeId == item.id }
        if !own.isEmpty {
            HubLabel("Attempts").padding(.top, 14)
            VStack(spacing: 6) {
                ForEach(own) { attempt in
                    AttemptCard(attempt: attempt) { openTrace(attempt) }
                }
            }
        }
    }

    // MARK: Criteria

    @ViewBuilder private var criteriaTab: some View {
        if criteria.isEmpty {
            Text("This workflow has no acceptance criteria.")
                .font(.system(size: 12.5)).foregroundStyle(Theme.textSubtle).padding(.top, 8)
        }
        ForEach(criteria) { criterion in
            HStack(alignment: .top, spacing: 10) {
                criterion.icon.padding(.top, 2)
                VStack(alignment: .leading, spacing: 0) {
                    Text(criterion.title)
                        .font(.system(size: 13, weight: .medium))
                        .fixedSize(horizontal: false, vertical: true)
                    if let detail = criterion.detail {
                        Text(detail)
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.textSubtle)
                            .padding(.top, 2)
                    }
                    if !criterion.nodes.isEmpty {
                        FlowRow { ForEach(criterion.nodes) { nodeChip($0) } }.padding(.top, 7)
                    }
                }
            }
            .padding(.vertical, 9)
        }
        if let method = workflow.verificationMethod {
            Text(verificationLabel(method))
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
                .padding(.top, 8)
        }
    }

    private func verificationLabel(_ method: String) -> String {
        if method == "model_assessed_with_source_quotes" {
            return "Completion verification: model assessment with source quotes"
        }
        return "Completion verification: \(method.replacingOccurrences(of: "_", with: " "))"
    }
}

/// One criterion of the workflow: an outcome written for it, or a criterion of a Spec its nodes cover.
struct WorkflowCriterion: Identifiable {
    enum Standing { case met, progress, pending }

    let id: String
    let title: String
    let reference: String?
    let detail: String?
    let state: Standing
    let nodes: [WorkflowNodeItem]

    var isSpec: Bool { reference != nil }

    @ViewBuilder var icon: some View {
        switch state {
        case .met: WorkflowStateIcon(state: .done)
        case .progress: WorkflowStateIcon(state: .running)
        case .pending: WorkflowStateIcon(state: .pending)
        }
    }

    static func all(workflow: WorkflowDetail, model: WorkflowGraphModel) -> [WorkflowCriterion] {
        let overall: Standing = workflow.state.lowercased() == "completed" ? .met
            : model.items.contains { $0.state != .pending } ? .progress : .pending
        var result = workflow.graph.criteria.enumerated().map { index, text in
            WorkflowCriterion(id: "outcome-\(index)", title: text, reference: nil, detail: nil, state: overall, nodes: [])
        }
        var references: [String] = []
        for item in model.items {
            for reference in item.node.covers where !references.contains(reference) { references.append(reference) }
        }
        for reference in references {
            let nodes = model.items.filter { $0.node.covers.contains(reference) }
            let done = nodes.filter { $0.state == .done }.count
            let state: Standing = done == nodes.count ? .met : nodes.contains { $0.state != .pending } ? .progress : .pending
            result.append(WorkflowCriterion(
                id: reference,
                title: specCriterionName(reference),
                reference: reference,
                detail: "\(done) of \(nodes.count) \(nodes.count == 1 ? "step" : "steps") done",
                state: state,
                nodes: nodes
            ))
        }
        return result
    }
}

private struct HubTab: View {
    let title: String
    let count: String?
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Text(title)
                if let count { Text(count).fontWeight(.regular).foregroundStyle(Theme.textSubtle) }
            }
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(selected || hovering ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(selected ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct WorkflowRow: View {
    let workflow: WorkflowSummary
    let selected: Bool
    let progress: String?
    let killSwitchEngaged: Bool
    let commandPending: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var dot: Color {
        switch workflow.state.lowercased() {
        case "running", "executing": Theme.accent
        case "waiting_for_input", "awaiting_approval": Theme.attentionFill
        case "failed", "blocked", "cancelled": Theme.danger
        case "completed", "succeeded", "verified": Tone.success.mark
        default: Theme.borderStrong
        }
    }

    private var resumable: Bool {
        workflow.state == "waiting_for_input" && workflow.reason != PauseReason.paused && PauseReason.label(workflow.reason) != nil
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Button(action: open) {
                HStack(alignment: .top, spacing: 10) {
                    Circle().fill(dot).frame(width: 7, height: 7).padding(.top, 5)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(workflow.objective)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(Theme.text)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                        Text([stateLabel, progress].compactMap { $0 }.joined(separator: " · "))
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.textSubtle)
                    }
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if resumable {
                if killSwitchEngaged && workflow.reason == PauseReason.killSwitch {
                    Text("Master switch off").font(.system(size: 11)).foregroundStyle(Theme.textSubtle)
                } else {
                    Button("Resume", action: resume)
                        .controlSize(.mini)
                        .disabled(commandPending || killSwitchEngaged)
                        .help(killSwitchEngaged ? "Turn the master switch on first" : "Resume this workflow")
                }
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 9)
        .background(selected ? Theme.selection : hovering ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: 10))
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var stateLabel: String {
        if let label = PauseReason.label(workflow.reason), workflow.state == "waiting_for_input" { return label }
        let words = workflow.state.replacingOccurrences(of: "_", with: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }
}

private struct AttemptCard: View {
    let attempt: WorkflowAttempt
    let openTrace: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                WorkflowStatePill(state: WorkflowNodeState(attemptStatus: attempt.status))
                Spacer()
                if let startedAt = attempt.startedAt { Meta(text: shortTime(startedAt)) }
                if attempt.traceId != nil {
                    Button(action: openTrace) {
                        Image(systemName: "point.3.connected.trianglepath.dotted").font(.system(size: 11, weight: .medium))
                    }
                    .buttonStyle(.icon)
                    .controlSize(.mini)
                    .hoverHint("Open trace")
                }
            }
            if let error = attempt.error, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let input = attempt.input {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Input")
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.textSubtle)
                    Text(input.pretty)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if let output = attempt.output, !output.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Output")
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.textSubtle)
                    Text(output)
                        .font(.system(size: Theme.micro))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
    }
}

private struct HubLabel: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textSubtle)
            .padding(.bottom, 5)
    }
}

/// Small status-coloured chip naming a node or a criterion.
struct WorkflowChip: View {
    let title: String
    let state: WorkflowNodeState?

    var body: some View {
        HStack(spacing: 6) {
            if let state { WorkflowStateDot(state: state) }
            Text(title).lineLimit(1).truncationMode(.tail)
        }
        .font(.system(size: 11.5))
        .foregroundStyle(Theme.textMuted)
        .padding(.horizontal, 8)
        .frame(height: 22)
        .background(Theme.fill, in: Capsule())
    }
}

struct WorkflowStateDot: View {
    let state: WorkflowNodeState

    var body: some View {
        switch state {
        case .done: Circle().fill(Tone.success.mark).frame(width: 7, height: 7)
        case .running: Circle().fill(Theme.accent).frame(width: 7, height: 7)
        case .waiting: Circle().fill(Theme.attentionFill).frame(width: 7, height: 7)
        case .failed: Circle().fill(Theme.danger).frame(width: 7, height: 7)
        case .pending: Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 7, height: 7)
        }
    }
}

struct WorkflowStatePill: View {
    let state: WorkflowNodeState

    var body: some View {
        Text(state.label)
            .font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(foreground)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(state == .done ? .clear : background, in: Capsule())
            .overlay {
                if state == .done { Capsule().strokeBorder(Theme.success.opacity(0.45)) }
            }
    }

    private var foreground: Color {
        switch state {
        case .done: Theme.success
        case .pending: Theme.textMuted
        case .failed: Theme.danger
        case .running: Theme.accentText
        case .waiting: Theme.attention
        }
    }

    private var background: Color {
        switch state {
        case .done: Tone.success.mark.opacity(0.1)
        case .pending: Theme.fill
        case .failed: Theme.dangerSurface
        case .running: Theme.accentSurface
        case .waiting: Theme.attentionSurface
        }
    }
}

/// Left-to-right wrapping row.
struct FlowRow<Content: View>: View {
    var spacing: CGFloat = 6
    @ViewBuilder var content: Content

    var body: some View { FlowLayout(spacing: spacing) { content } }
}

extension View {
    /// Floating popup: a `surface` card with a hairline and a soft shadow.
    func popupSurface(radius: CGFloat) -> some View {
        modifier(PopupSurface(radius: radius))
    }
}

private struct PopupSurface: ViewModifier {
    let radius: CGFloat
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        content
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).strokeBorder(Theme.border))
            .clipShape(RoundedRectangle(cornerRadius: radius))
            .shadow(color: colorScheme == .light ? Theme.text.opacity(0.07) : .clear, radius: 16, y: 4)
    }
}
