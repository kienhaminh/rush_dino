import RushDinoCore
import SwiftUI

/// One finding: a scannable row that opens to its reasoning, the lesson action and the evidence.
struct LearningFindingRow: View {
    let finding: LearningFinding
    let openTrace: (String) -> Void
    var approveLesson: ((LearningFinding) -> Void)?
    @State private var expanded: Bool
    @State private var showsEvidence: Bool
    @State private var hovering = false

    init(
        finding: LearningFinding,
        openTrace: @escaping (String) -> Void,
        approveLesson: ((LearningFinding) -> Void)? = nil,
        expanded: Bool = false,
        showsEvidence: Bool = false
    ) {
        self.finding = finding
        self.openTrace = openTrace
        self.approveLesson = approveLesson
        _expanded = State(initialValue: expanded)
        _showsEvidence = State(initialValue: showsEvidence)
    }

    private var canApprove: Bool {
        finding.eligible && finding.target.supportsSharedLesson && approveLesson != nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeOut(duration: 0.12)) { expanded.toggle() }
            } label: {
                summary
            }
            .buttonStyle(.plain)
            .onHover { hovering = $0 }
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")

            if expanded {
                details
                    .padding(.leading, 52)
                    .padding(.trailing, 16)
                    .padding(.bottom, 14)
            }
        }
        .background(hovering && !expanded ? Theme.hover : .clear)
    }

    private var summary: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            Text("\(finding.occurrences)×")
                .font(.system(size: 15, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .foregroundStyle(finding.occurrences > 1 ? Theme.attention : Theme.textSubtle)
                .frame(width: 52, alignment: .center)
                .help(finding.occurrences > 1 ? "Recurring: seen in \(finding.occurrences) episodes" : "Seen once")
            VStack(alignment: .leading, spacing: 2) {
                Text(finding.title)
                    .font(.system(size: Theme.secondary, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .fixedSize(horizontal: false, vertical: true)
                Text(finding.targetTitle)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 12)
            if canApprove {
                Image(systemName: "checkmark.seal")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.accentText)
                    .hoverHint("Can become a lesson")
                    .accessibilityLabel("Can become a shared lesson")
            }
            Image(systemName: "chevron.right")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(Theme.icon)
                .rotationEffect(.degrees(expanded ? 90 : 0))
                .frame(width: 30)
        }
        .padding(.vertical, 11)
        .contentShape(Rectangle())
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(finding.explanation)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Text(finding.suggestion)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
                .padding(.leading, 10)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Theme.accent.opacity(0.6)).frame(width: 2)
                }
                .accessibilityLabel("Suggested improvement: \(finding.suggestion)")
            Text(finding.category.displayTitle)
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
            HStack(spacing: 14) {
                if canApprove, let approveLesson {
                    Button {
                        approveLesson(finding)
                    } label: {
                        Label("Approve as shared lesson", systemImage: "checkmark.seal")
                    }
                    .buttonStyle(.secondary)
                    .controlSize(.small)
                    .help("Review and edit this instruction before adding it to shared guidance.")
                }
                if !finding.evidence.isEmpty {
                    LabDisclosure(title: "Evidence (\(finding.evidence.count))", isOpen: $showsEvidence)
                        .accessibilityIdentifier("project-learning-evidence-\(finding.id)")
                }
            }
            .padding(.top, 2)
            if showsEvidence {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(finding.evidence.enumerated()), id: \.offset) { _, evidence in
                        LearningEvidenceView(evidence: evidence, openTrace: openTrace)
                    }
                }
            }
        }
    }
}

extension LearningFinding {
    var targetTitle: String {
        guard let targetName, !targetName.isEmpty else { return target.displayTitle }
        return "\(target.displayTitle): \(targetName)"
    }
}

/// A quoted excerpt with its trace link; the provenance stays one click deeper.
struct LearningEvidenceView: View {
    let evidence: LearningEvidence
    let openTrace: (String) -> Void
    @State private var showsSource: Bool

    init(evidence: LearningEvidence, showsSource: Bool = false, openTrace: @escaping (String) -> Void) {
        self.evidence = evidence
        self.openTrace = openTrace
        _showsSource = State(initialValue: showsSource)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("“\(evidence.quote)”")
                .font(.system(size: Theme.secondary))
                .italic()
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            HStack(spacing: 14) {
                Text(evidence.sourceKind.sourceKindDisplayTitle)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                LabDisclosure(title: "Source", isOpen: $showsSource)
                Spacer(minLength: 0)
                if let traceID = evidence.traceId, !traceID.isEmpty {
                    Button("Open trace") { openTrace(traceID) }
                        .buttonStyle(.labLink)
                        .controlSize(.small)
                        .help("Open the trace for this evidence")
                }
            }
            if showsSource { source }
        }
        .padding(EdgeInsets(top: 10, leading: 12, bottom: 6, trailing: 6))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
    }

    private var source: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(evidence.sourceText)
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            if evidence.sourceTruncated {
                Label("Source excerpt truncated", systemImage: "text.alignleft")
                    .font(.system(size: Theme.micro, weight: .medium))
                    .foregroundStyle(Theme.attention)
            }
            Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 2) {
                ForEach(provenance, id: \.0) { label, value in
                    GridRow {
                        Text(label).foregroundStyle(Theme.textSubtle)
                        Text(value).foregroundStyle(Theme.textMuted).lineLimit(1).truncationMode(.middle)
                    }
                }
            }
            .font(.system(size: Theme.micro, design: .monospaced))
            .textSelection(.enabled)
        }
        .padding(.bottom, 6)
        .padding(.trailing, 6)
    }

    private var provenance: [(String, String)] {
        var rows = [("Source", evidence.sourceId), ("Run", evidence.runId), ("Conversation", evidence.conversationId)]
        if let projectID = evidence.projectId { rows.append(("Project", projectID)) }
        if let agentID = evidence.agentId { rows.append(("Agent", agentID)) }
        if let spanID = evidence.spanId { rows.append(("Span", spanID)) }
        rows.append(("Epoch", evidence.epochId))
        rows.append(("SHA-256", evidence.sourceHash))
        return rows
    }
}

private extension String {
    var sourceKindDisplayTitle: String {
        replacingOccurrences(of: "_", with: " ").capitalized
    }

    var displayTitle: String {
        switch self {
        case "missing_guidance": "Missing guidance"
        case "non_compliance": "Non-compliance"
        case "harmful_guidance": "Harmful guidance"
        case "failed_skill_trigger": "Failed skill trigger"
        case "runtime_defect": "Runtime defect"
        default: replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}
