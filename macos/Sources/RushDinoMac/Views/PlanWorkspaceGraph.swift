import RushDinoCore
import SwiftUI

enum PlanHubTab: String, CaseIterable, Identifiable {
    case plans
    case node
    case criteria

    var id: String { rawValue }
    var title: String { rawValue.capitalized }
}

struct PlanListRow: View {
    let plan: PlanSummary
    let source: String
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(plan.objective)
                .font(.system(size: Theme.secondary, weight: .medium))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                PlanStatus(state: plan.state)
                if let label = PauseReason.label(plan.reason) {
                    StatusBadge(text: label, tone: plan.reason == PauseReason.paused ? .neutral : .danger)
                }
                Meta(text: "· \(source.capitalized)").lineLimit(1)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.fill : .clear)
        .contentShape(Rectangle())
    }
}

struct PlanDetailView: View {
    let plan: PlanDetail
    @Binding var selectedNodeID: String?
    let commandPending: Bool
    let plans: [PlanSummary]
    let availableSources: [String]
    @Binding var selectedSource: String
    let sourceFor: (PlanSummary) -> String
    let sourceLabel: String
    let openSource: (String) -> Void
    let openTrace: (PlanAttempt) -> Void
    let action: (String) -> Void
    let openPlan: (String) -> Void
    let resumePlan: (PlanSummary) -> AnyView
    @Binding var hubTab: PlanHubTab
    @Binding var hubOpen: Bool
    @State private var zoom: CGFloat = 1

    private var selectedNode: PlanNode? {
        if let selectedNodeID, let node = plan.graph.nodes.first(where: { $0.id == selectedNodeID }) {
            return node
        }
        return plan.graph.nodes.first
    }

    var body: some View {
        GeometryReader { geometry in
            let layout = PlanDependencyLayout(nodes: plan.graph.nodes)
            ZStack(alignment: .topLeading) {
                if plan.graph.nodes.isEmpty {
                    AppUnavailableView("No nodes in this revision", icon: .plans)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView([.horizontal, .vertical]) {
                        dependencyGraph(layout)
                            .scaleEffect(zoom, anchor: .topLeading)
                            .frame(width: layout.width * zoom, height: layout.height * zoom, alignment: .topLeading)
                    }
                    .background(Theme.canvas)
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(plan.graph.objective)
                        .font(.system(size: Theme.micro, weight: .medium))
                        .lineLimit(2)
                    context
                }
                .padding(10)
                .frame(maxWidth: min(390, geometry.size.width * 0.48), alignment: .leading)
                .card(fill: Theme.surface.opacity(0.94))
                .padding(14)

                toolbar
                    .frame(maxWidth: .infinity, alignment: .topTrailing)
                    .padding(14)

                hub
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
                    .padding(.top, 70)
                    .padding(14)

                footer(layout: layout, viewport: geometry.size)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                    .padding(14)
            }
            .onAppear { zoom = fitZoom(layout: layout, viewport: geometry.size) }
            .onChange(of: plan.planId) { _, _ in
                zoom = fitZoom(layout: layout, viewport: geometry.size)
                selectedNodeID = plan.graph.nodes.first?.id
            }
        }
    }

    private var toolbar: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 7) {
                planMetadata
                if let conversationID = plan.conversationId {
                    Button { openSource(conversationID) } label: {
                        AppIcon(.chat, size: 16)
                    }
                    .buttonStyle(.icon)
                    .hoverHint(sourceLabel)
                    .accessibilityLabel("Open source conversation")
                }
                actionButtons
            }
            HStack(spacing: 7) {
                planMetadata
                compactActionMenu
            }
        }
        .padding(8)
        .card(fill: Theme.surface.opacity(0.96))
    }

    private var planMetadata: some View {
        HStack(spacing: 8) {
            PlanStatus(state: plan.state)
            Meta(text: "v\(plan.planVersion)")
            if let revisionID = plan.revisionId { Meta(text: "revision \(revisionID)") }
        }
    }

    @ViewBuilder private var context: some View {
        if let reason = plan.reason, !reason.isEmpty {
            Label { Text(PauseReason.explanation(reason) ?? reason) } icon: { AppIcon(.info, size: Theme.micro) }
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.attention)
        }
        if let verificationMethod = plan.verificationMethod {
            Label { Text(verificationLabel(verificationMethod)) } icon: { AppIcon(.check, size: Theme.micro) }
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
        }
    }

    private func verificationLabel(_ method: String) -> String {
        if method == "model_assessed_with_source_quotes" {
            return "Verified with source quotes"
        }
        return "Verification: \(method.replacingOccurrences(of: "_", with: " "))"
    }

    private var actionButtons: some View {
        HStack(spacing: 6) {
            ForEach(plan.availableActions.filter(Self.supportedActions.contains), id: \.self) { actionName in
                Button { action(actionName) } label: {
                    if commandPending {
                        ProgressView().controlSize(.small)
                    } else {
                        Label(Self.title(for: actionName), icon: Self.icon(for: actionName))
                    }
                }
                .controlSize(.small)
                .disabled(commandPending)
            }
        }
    }

    private var compactActionMenu: some View {
        Menu {
            if let conversationID = plan.conversationId {
                Button("Open source conversation", icon: .chat) { openSource(conversationID) }
                Divider()
            }
            ForEach(plan.availableActions.filter(Self.supportedActions.contains), id: \.self) { actionName in
                Button { action(actionName) } label: {
                    Label(Self.title(for: actionName), icon: Self.icon(for: actionName))
                }
                .disabled(commandPending)
            }
        } label: {
            Label(commandPending ? "Working…" : "Plan actions", icon: .dots)
        }
        .disabled(plan.conversationId == nil && (commandPending || plan.availableActions.filter(Self.supportedActions.contains).isEmpty))
        .menuStyle(.button)
    }

    private var hub: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                ForEach(PlanHubTab.allCases) { tab in
                    Button {
                        hubTab = tab
                        hubOpen = true
                    } label: {
                        HStack(spacing: 5) {
                            Text(tab.title)
                            if tab == .plans {
                                Text("\(plans.count)")
                                    .foregroundStyle(Theme.textMuted)
                            } else if tab == .node, selectedNode != nil {
                                Text("1").foregroundStyle(Theme.textMuted)
                            } else if tab == .criteria {
                                Text("\(plan.graph.criteria.count)").foregroundStyle(Theme.textMuted)
                            }
                        }
                        .font(.system(size: Theme.micro, weight: hubOpen && hubTab == tab ? .semibold : .medium))
                        .foregroundStyle(hubOpen && hubTab == tab ? Theme.text : Theme.textMuted)
                        .padding(.horizontal, 9)
                        .frame(height: 30)
                        .background(hubOpen && hubTab == tab ? Theme.fill : .clear, in: Capsule())
                    }
                    .buttonStyle(.plain)
                }
                Spacer(minLength: 4)
                Button { hubOpen.toggle() } label: {
                    AppIcon(hubOpen ? .chevD : .chevU, size: 16)
                }
                .buttonStyle(.icon)
                .controlSize(.small)
                .accessibilityLabel(hubOpen ? "Collapse plan panel" : "Expand plan panel")
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)

            if hubOpen {
                Rectangle().fill(Theme.border).frame(height: 1)
                ScrollView {
                    hubContent
                        .padding(12)
                }
                .frame(height: 278)
            }
        }
        .frame(width: 372, alignment: .leading)
        .background(Theme.surface)
        .clipShape(RoundedRectangle(cornerRadius: 15))
        .overlay(RoundedRectangle(cornerRadius: 15).stroke(Theme.border))
        .shadow(color: .black.opacity(0.12), radius: 18, x: 0, y: 8)
    }

    @ViewBuilder private var hubContent: some View {
        switch hubTab {
        case .plans:
            planPicker
        case .node:
            if let selectedNode {
                PlanNodeInspector(
                    node: selectedNode,
                    attempts: plan.currentRevisionAttempts,
                    openTrace: openTrace,
                    scrollable: false
                )
            } else {
                AppUnavailableView("Select a node", icon: .plans)
            }
        case .criteria:
            criteriaList
        }
    }

    private var planPicker: some View {
        PlanSelectionList(plans: plans, selectedPlanID: plan.planId,
                          availableSources: availableSources, selectedSource: $selectedSource,
                          sourceFor: sourceFor, openPlan: { id in
            openPlan(id)
            hubTab = .plans
            hubOpen = true
        }, resumePlan: resumePlan)
    }

    private var criteriaList: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "Completion criteria", count: plan.graph.criteria.count)
            if plan.graph.criteria.isEmpty {
                Text("This plan has no completion criteria.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            } else {
                ForEach(Array(plan.graph.criteria.enumerated()), id: \.offset) { index, criterion in
                    HStack(alignment: .top, spacing: 9) {
                        AppIcon(.checkCircle, size: 16)
                            .foregroundStyle(Theme.textMuted)
                        VStack(alignment: .leading, spacing: 5) {
                            Text(criterion)
                                .font(.system(size: Theme.secondary, weight: .medium))
                                .fixedSize(horizontal: false, vertical: true)
                            Meta(text: "Criterion \(index + 1)")
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .card(fill: Theme.surface)
                }
            }
        }
    }

    private func footer(layout: PlanDependencyLayout, viewport: CGSize) -> some View {
        HStack(spacing: 8) {
            Meta(text: "\(plan.graph.nodes.count) steps · concurrency \(plan.graph.maxConcurrency)")
            Rectangle().fill(Theme.border).frame(width: 1, height: 18)
            Button { zoom = max(0.01, zoom * 0.8) } label: { AppIcon(.minus, size: 16) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .accessibilityLabel("Zoom out")
            Text("\(Int((zoom * 100).rounded()))%")
                .font(.system(size: Theme.micro, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .frame(minWidth: 38)
            Button { zoom = min(1.75, zoom * 1.25) } label: { AppIcon(.plus, size: 16) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .accessibilityLabel("Zoom in")
            Button { zoom = fitZoom(layout: layout, viewport: viewport) } label: { AppIcon(.expand, size: 16) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .accessibilityLabel("Fit graph to view")
        }
        .padding(8)
        .card(fill: Theme.surface.opacity(0.96))
    }

    private func fitZoom(layout: PlanDependencyLayout, viewport: CGSize) -> CGFloat {
        let availableWidth = max(1, viewport.width - 48)
        let availableHeight = max(1, viewport.height - 170)
        return max(0.01, min(1, min(availableWidth / layout.width, availableHeight / layout.height)))
    }

    private func dependencyGraph(_ layout: PlanDependencyLayout) -> some View {
        ZStack(alignment: .topLeading) {
            Canvas { context, size in
                for x in stride(from: CGFloat(8), through: size.width, by: 24) {
                    for y in stride(from: CGFloat(8), through: size.height, by: 24) {
                        let dot = CGRect(x: x, y: y, width: 1.5, height: 1.5)
                        context.fill(Path(ellipseIn: dot), with: .color(Theme.border.opacity(0.72)))
                    }
                }
                for node in plan.graph.nodes {
                    guard let endOrigin = layout.positions[node.id] else { continue }
                    for dependencyID in node.dependsOn {
                        guard let startOrigin = layout.positions[dependencyID] else { continue }
                        let start = CGPoint(x: startOrigin.x + layout.nodeWidth, y: startOrigin.y + layout.nodeHeight / 2)
                        let end = CGPoint(x: endOrigin.x, y: endOrigin.y + layout.nodeHeight / 2)
                        let bend = max(24, (end.x - start.x) * 0.45)
                        var edge = Path()
                        edge.move(to: start)
                        edge.addCurve(
                            to: end,
                            control1: CGPoint(x: start.x + bend, y: start.y),
                            control2: CGPoint(x: end.x - bend, y: end.y)
                        )
                        context.stroke(edge, with: .color(Theme.border), lineWidth: 1.25)
                        var arrow = Path()
                        arrow.move(to: CGPoint(x: end.x - 6, y: end.y - 4))
                        arrow.addLine(to: end)
                        arrow.addLine(to: CGPoint(x: end.x - 6, y: end.y + 4))
                        context.stroke(arrow, with: .color(Theme.textMuted), lineWidth: 1.25)
                    }
                }
            }
            ForEach(plan.graph.nodes) { node in
                if let origin = layout.positions[node.id] {
                    Button {
                        selectedNodeID = node.id
                        hubTab = .node
                        hubOpen = true
                    } label: {
                        PlanNodeRow(
                            node: node,
                            attempt: plan.currentRevisionAttempts.last(where: { $0.nodeId == node.id }),
                            selected: selectedNode?.id == node.id
                        )
                    }
                    .buttonStyle(.plain)
                    .frame(width: layout.nodeWidth, height: layout.nodeHeight)
                    .position(x: origin.x + layout.nodeWidth / 2, y: origin.y + layout.nodeHeight / 2)
                }
            }
        }
        .frame(width: layout.width, height: layout.height)
    }

    private static let supportedActions: Set<String> = ["start", "pause", "resume", "cancel", "retry", "revise", "reconcile"]

    private static func title(for action: String) -> String {
        switch action {
        case "start": "Start"
        case "pause": "Pause"
        case "resume": "Resume"
        case "cancel": "Cancel"
        case "retry": "Retry"
        case "revise": "Revise"
        case "reconcile": "Discard lost result"
        default: action.capitalized
        }
    }

    private static func icon(for action: String) -> AppIcon.Name {
        switch action {
        case "start": .play
        case "pause": .pause
        case "resume": .play
        case "cancel": .stop
        case "retry": .refresh
        case "revise": .pen
        case "reconcile": .trash
        default: .dots
        }
    }
}

private struct PlanNodeRow: View {
    let node: PlanNode
    let attempt: PlanAttempt?
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                PlanStatus(state: attempt?.status ?? "pending")
                Spacer()
                Meta(text: "Step \(node.id)")
            }
            Text(title)
                .font(.system(size: Theme.secondary, weight: .medium))
                .foregroundStyle(Theme.text)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            if !node.dependsOn.isEmpty {
                Meta(text: "After \(node.dependsOn.count) \(node.dependsOn.count == 1 ? "step" : "steps")")
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.fill : Theme.surface)
    }

    private var title: String {
        let firstLine = node.instructions.split(whereSeparator: \.isNewline).first.map(String.init) ?? node.id
        let firstSentence = firstLine.split(whereSeparator: { ".!?".contains($0) }).first.map(String.init) ?? firstLine
        return firstSentence.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

private struct PlanDependencyLayout {
    let nodeWidth: CGFloat = 232
    let nodeHeight: CGFloat = 112
    let width: CGFloat
    let height: CGFloat
    let positions: [String: CGPoint]

    init(nodes: [PlanNode]) {
        let ids = Set(nodes.map(\.id))
        var unresolved = ids
        var levels: [String: Int] = [:]

        while !unresolved.isEmpty {
            let ready = nodes.filter { node in
                unresolved.contains(node.id)
                    && node.dependsOn.allSatisfy { !unresolved.contains($0) }
            }
            if ready.isEmpty {
                let fallbackLevel = (levels.values.max() ?? -1) + 1
                for node in nodes where unresolved.contains(node.id) {
                    levels[node.id] = fallbackLevel
                    unresolved.remove(node.id)
                }
                break
            }
            for node in ready {
                let parentLevel = node.dependsOn.compactMap { levels[$0] }.max() ?? -1
                levels[node.id] = parentLevel + 1
                unresolved.remove(node.id)
            }
        }

        let columns = Dictionary(grouping: nodes) { levels[$0.id] ?? 0 }
        let gapX: CGFloat = 74
        let gapY: CGFloat = 26
        let inset: CGFloat = 20
        var positions: [String: CGPoint] = [:]
        for level in columns.keys.sorted() {
            guard let column = columns[level] else { continue }
            for (row, node) in column.enumerated() {
                positions[node.id] = CGPoint(
                    x: inset + CGFloat(level) * (nodeWidth + gapX),
                    y: inset + CGFloat(row) * (nodeHeight + gapY)
                )
            }
        }

        let maxLevel = columns.keys.max() ?? 0
        let maxRows = columns.values.map(\.count).max() ?? 1
        self.width = inset * 2 + CGFloat(maxLevel + 1) * nodeWidth + CGFloat(maxLevel) * gapX
        self.height = inset * 2 + CGFloat(maxRows) * nodeHeight + CGFloat(maxRows - 1) * gapY
        self.positions = positions
    }
}

private struct PlanNodeInspector: View {
    let node: PlanNode
    let attempts: [PlanAttempt]
    let openTrace: (PlanAttempt) -> Void
    var scrollable = true

    private var nodeAttempts: [PlanAttempt] { attempts.filter { $0.nodeId == node.id } }

    var body: some View {
        Group {
            if scrollable {
                ScrollView { content }
            } else {
                content
            }
        }
        .background(Theme.surface)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 14) {
            SectionTitle(text: "Node inspector", size: .panel)
            Text(node.id).font(.system(size: Theme.title, weight: .semibold))
            Text(node.instructions)
                .font(.system(size: Theme.secondary))
                .fixedSize(horizontal: false, vertical: true)
            labeled("Capability", node.capability)
            labeled("Agent", node.agentId ?? "default")
            labeled("Dependencies", node.dependsOn.isEmpty ? "None" : node.dependsOn.joined(separator: ", "))
            labeled("Inputs", node.inputs.isEmpty ? "None" : node.inputs.joined(separator: ", "))
            labeled("Outputs", node.outputs.isEmpty ? "None" : node.outputs.joined(separator: ", "))
            labeled("Time limit", "\(node.timeoutSeconds)s · \(node.maxAttempts) attempts")

            Rectangle().fill(Theme.border).frame(height: 1).padding(.vertical, 2)
            SectionTitle(text: "Attempts", size: .panel, count: nodeAttempts.count)
            if nodeAttempts.isEmpty {
                Meta(text: "No attempts yet.")
            } else {
                ForEach(nodeAttempts) { attempt in
                    attemptCard(attempt)
                }
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func labeled(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.system(size: Theme.micro, weight: .medium)).foregroundStyle(Theme.textMuted)
            Text(value).font(.system(size: Theme.secondary)).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func attemptCard(_ attempt: PlanAttempt) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                PlanStatus(state: attempt.status)
                Spacer()
                if let startedAt = attempt.startedAt { Meta(text: shortTime(startedAt)) }
                if attempt.traceId != nil {
                    Button { openTrace(attempt) } label: {
                        AppIcon(.plans, size: 12)
                            .foregroundStyle(Theme.textMuted)
                    }
                    .buttonStyle(.plain)
                    .hoverHint("Open trace")
                    .accessibilityLabel("Open trace")
                }
            }
            if let error = attempt.error, !error.isEmpty {
                Label { Text(error) } icon: { AppIcon(.warning, size: Theme.micro) }
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let output = attempt.output, !output.isEmpty {
                Text(output)
                    .font(.system(size: Theme.micro))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.sunken)
    }

}
