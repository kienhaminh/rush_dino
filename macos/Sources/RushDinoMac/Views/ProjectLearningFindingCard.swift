import RushDinoCore
import SwiftUI

struct ProjectLearningFindingCard: View {
    let finding: LearningFinding
    let openTrace: (String) -> Void
    var approveLesson: ((LearningFinding) -> Void)? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(finding.title)
                        .font(.system(size: Theme.secondary, weight: .semibold))
                        .foregroundStyle(Theme.text)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(finding.category.displayTitle)
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.textMuted)
                    Text(finding.targetTitle)
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.accentText)
                }
                Spacer(minLength: 8)
                StatusBadge(
                    text: finding.occurrences > 1
                        ? "Recurring · \(finding.occurrences) occurrences"
                        : "Observation · 1 occurrence",
                    tone: finding.occurrences > 1 ? .attention : .neutral
                )
            }

            LabeledFindingText(title: "Why it surfaced", text: finding.explanation)
            LabeledFindingText(title: "Suggested improvement", text: finding.suggestion)

            if finding.eligible, finding.target.supportsSharedLesson, let approveLesson {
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
                DisclosureGroup("Verified evidence · \(finding.evidence.count)") {
                    VStack(alignment: .leading, spacing: 10) {
                        ForEach(Array(finding.evidence.enumerated()), id: \.offset) { _, evidence in
                            LearningEvidenceView(evidence: evidence, openTrace: openTrace)
                        }
                    }
                    .padding(.top, 8)
                }
                .font(.system(size: Theme.micro, weight: .medium))
                .foregroundStyle(Theme.accentText)
                .accessibilityIdentifier("project-learning-evidence-\(finding.id)")
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.surface)
    }
}

extension LearningFinding {
    var targetTitle: String {
        guard let targetName, !targetName.isEmpty else { return "Target · \(target.displayTitle)" }
        return "Target · \(target.displayTitle) — \(targetName)"
    }
}

private struct LabeledFindingText: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.system(size: Theme.micro, weight: .semibold))
                .foregroundStyle(Theme.textMuted)
            Text(text)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
    }
}

struct LearningEvidenceView: View {
    let evidence: LearningEvidence
    let openTrace: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 8) {
                Meta(text: evidence.sourceKind.sourceKindDisplayTitle)
                Meta(text: evidence.sourceId)
                    .lineLimit(1)
                Spacer()
                if let traceID = evidence.traceId, !traceID.isEmpty {
                    Button("Open trace") { openTrace(traceID) }
                        .controlSize(.small)
                        .help("Open the trace for this evidence")
                }
            }
            Text("“\(evidence.quote)”")
                .font(.system(size: Theme.secondary, weight: .medium))
                .italic()
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .padding(9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Theme.accentSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                .textSelection(.enabled)
            if evidence.sourceTruncated {
                Label("Source excerpt truncated", systemImage: "text.alignleft")
                    .font(.system(size: Theme.micro, weight: .medium))
                    .foregroundStyle(Theme.attention)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Source context")
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(Theme.textMuted)
                Text(evidence.sourceText)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            HStack(spacing: 10) {
                Meta(text: "Run \(evidence.runId)")
                Meta(text: "Conversation \(evidence.conversationId)")
            }
            .lineLimit(1)
            HStack(spacing: 10) {
                if let projectID = evidence.projectId { Meta(text: "Project \(projectID)") }
                if let agentID = evidence.agentId { Meta(text: "Agent \(agentID)") }
                if let spanID = evidence.spanId { Meta(text: "Span \(spanID)") }
            }
            .lineLimit(1)
            Text("Epoch \(evidence.epochId) · SHA-256 \(evidence.sourceHash)")
                .font(.system(size: Theme.micro, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.raised)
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
