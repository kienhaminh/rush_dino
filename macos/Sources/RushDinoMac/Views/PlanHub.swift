import RushDinoCore
import SwiftUI

enum PlanHubTab: String, CaseIterable {
    case plans = "Plans"
    case node = "Node"
    case criteria = "Criteria"
}

/// Opens the popup on a given tab; used by the pages smoke to render each one.
struct PlanHubPreview {
    let tab: PlanHubTab
    let open: Bool
}

extension EnvironmentValues {
    @Entry var planHubPreview: PlanHubPreview?
}

/// The popup at the bottom left of the plan canvas: every plan, the selected node, and the plan's criteria.
struct PlanHub: View {
    @Bindable var store: AppStore
    let plan: PlanDetail
    let model: PlanGraphModel
    let selected: PlanNodeItem?
    let agentName: (PlanNode) -> String
    let sourceLabel: String
    @Binding var tab: PlanHubTab
    @Binding var open: Bool
    let select: (String) -> Void
    let openSource: (String) -> Void
    let openTrace: (PlanAttempt) -> Void
    let resume: (PlanSummary) -> Void

    private var criteria: [PlanCriterion] { PlanCriterion.all(plan: plan, model: model) }

    private var metBadge: String {
        let specs = criteria.filter(\.isSpec)
        if specs.isEmpty { return "\(criteria.count)" }
        return "\(specs.filter { $0.state == .met }.count)/\(specs.count)"
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 2) {
                ForEach(PlanHubTab.allCases, id: \.self) { item in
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
                        case .plans: plansTab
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
        .popupSurface(radius: open ? 18 : 23)
    }

    private func count(_ item: PlanHubTab) -> String? {
        switch item {
        case .plans: "\(store.plans.count)"
        case .node: nil
        case .criteria: metBadge
        }
    }

    // MARK: Plans

    private var plansTab: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(store.plans) { item in
                PlanRow(
                    plan: item,
                    selected: item.planId == plan.planId,
                    progress: item.planId == plan.planId ? "\(model.count(.done)) of \(model.items.count) done" : nil,
                    killSwitchEngaged: store.killSwitchEngaged,
                    commandPending: store.planCommandPending,
                    open: { store.openPlan(item.planId) },
                    resume: { resume(item) }
                )
            }
            if let id = plan.conversationId {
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
            let downstream = model.items.filter { $0.node.dependsOn.contains(item.id) }
            HStack(spacing: 8) {
                PlanStateIcon(state: item.state)
                Text(item.title).font(.system(size: 13.5, weight: .bold)).help(item.node.id)
                PlanStatePill(state: item.state)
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
                    Text("This step is waiting for a decision from you.").font(.system(size: 12.5))
                    Spacer(minLength: 6)
                    Button("Open Decisions") {
                        store.openMainChat()
                        store.decisionsVisible = true
                    }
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
                        PlanChip(title: coverTitle(reference), state: nil)
                            .help(specCriterionName(reference))
                    }
                }
            }
            exchange(item, downstream: downstream)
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

    private func assignment(_ item: PlanNodeItem) -> some View {
        let agent = store.agents.first { $0.id == item.node.agentId }
        return HStack(spacing: 11) {
            AgentAvatar(id: item.node.agentId ?? "", size: 34)
            VStack(alignment: .leading, spacing: 0) {
                Text(agentName(item.node)).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                Text(agent?.description.isEmpty == false ? agent!.description : "Assigned to this step")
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

    private func assignmentStatus(_ item: PlanNodeItem) -> String {
        let line = model.statusLine(item)
        switch item.state {
        case .running: return line.replacingOccurrences(of: "Running", with: "Working")
        case .done: return line.replacingOccurrences(of: "Done", with: "Completed")
        default: return line
        }
    }

    private func exchange(_ item: PlanNodeItem, downstream: [PlanNodeItem]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HubLabel("Takes in")
            if item.node.dependsOn.isEmpty {
                Text("Nothing · this step starts the plan")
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

    private func nodeChip(_ item: PlanNodeItem) -> some View {
        Button { select(item.id) } label: { PlanChip(title: item.title, state: item.state) }
            .buttonStyle(.plain)
            .help(item.node.id)
    }

    @ViewBuilder private func attempts(_ item: PlanNodeItem) -> some View {
        let own = plan.currentRevisionAttempts.filter { $0.nodeId == item.id }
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
            Text("This plan has no acceptance criteria.")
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
        if let method = plan.verificationMethod {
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

/// One criterion of the plan: an outcome written for it, or a criterion of a Spec its nodes cover.
struct PlanCriterion: Identifiable {
    enum Standing { case met, progress, pending }

    let id: String
    let title: String
    let reference: String?
    let detail: String?
    let state: Standing
    let nodes: [PlanNodeItem]

    var isSpec: Bool { reference != nil }

    @ViewBuilder var icon: some View {
        switch state {
        case .met: PlanStateIcon(state: .done)
        case .progress: PlanStateIcon(state: .running)
        case .pending: PlanStateIcon(state: .pending)
        }
    }

    static func all(plan: PlanDetail, model: PlanGraphModel) -> [PlanCriterion] {
        let overall: Standing = plan.state.lowercased() == "completed" ? .met
            : model.items.contains { $0.state != .pending } ? .progress : .pending
        var result = plan.graph.criteria.enumerated().map { index, text in
            PlanCriterion(id: "outcome-\(index)", title: text, reference: nil, detail: nil, state: overall, nodes: [])
        }
        var references: [String] = []
        for item in model.items {
            for reference in item.node.covers where !references.contains(reference) { references.append(reference) }
        }
        for reference in references {
            let nodes = model.items.filter { $0.node.covers.contains(reference) }
            let done = nodes.filter { $0.state == .done }.count
            let state: Standing = done == nodes.count ? .met : nodes.contains { $0.state != .pending } ? .progress : .pending
            result.append(PlanCriterion(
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

private struct PlanRow: View {
    let plan: PlanSummary
    let selected: Bool
    let progress: String?
    let killSwitchEngaged: Bool
    let commandPending: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var dot: Color {
        switch plan.state.lowercased() {
        case "running", "executing": Theme.accent
        case "waiting_for_input", "awaiting_approval": Theme.attentionFill
        case "failed", "blocked", "cancelled": Theme.danger
        case "completed", "succeeded", "verified": Tone.success.mark
        default: Theme.borderStrong
        }
    }

    private var resumable: Bool {
        plan.state == "waiting_for_input" && plan.reason != PauseReason.paused && PauseReason.label(plan.reason) != nil
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Button(action: open) {
                HStack(alignment: .top, spacing: 10) {
                    Circle().fill(dot).frame(width: 7, height: 7).padding(.top, 5)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(plan.objective)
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
                if killSwitchEngaged && plan.reason == PauseReason.killSwitch {
                    Text("Master switch off").font(.system(size: 11)).foregroundStyle(Theme.textSubtle)
                } else {
                    Button("Resume", action: resume)
                        .controlSize(.mini)
                        .disabled(commandPending || killSwitchEngaged)
                        .help(killSwitchEngaged ? "Turn the master switch on first" : "Resume this plan")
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
        if let label = PauseReason.label(plan.reason), plan.state == "waiting_for_input" { return label }
        let words = plan.state.replacingOccurrences(of: "_", with: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }
}

private struct AttemptCard: View {
    let attempt: PlanAttempt
    let openTrace: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                PlanStatePill(state: PlanNodeState(attemptStatus: attempt.status))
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
            if let output = attempt.output, !output.isEmpty {
                Text(output)
                    .font(.system(size: Theme.micro))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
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
struct PlanChip: View {
    let title: String
    let state: PlanNodeState?

    var body: some View {
        HStack(spacing: 6) {
            if let state { PlanStateDot(state: state) }
            Text(title).lineLimit(1).truncationMode(.tail)
        }
        .font(.system(size: 11.5))
        .foregroundStyle(Theme.textMuted)
        .padding(.horizontal, 8)
        .frame(height: 22)
        .background(Theme.fill, in: Capsule())
    }
}

struct PlanStateDot: View {
    let state: PlanNodeState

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

struct PlanStatePill: View {
    let state: PlanNodeState

    var body: some View {
        Text(state.label)
            .font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(foreground)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(background, in: Capsule())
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
        background(Theme.surface, in: RoundedRectangle(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).strokeBorder(Theme.border))
            .clipShape(RoundedRectangle(cornerRadius: radius))
            .shadow(color: .black.opacity(0.09), radius: 16, y: 6)
    }
}
