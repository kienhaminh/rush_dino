import RushDinoCore
import SwiftUI

struct PendingLessonApproval: Identifiable {
    let reviewID: String
    let finding: LearningFinding

    var id: String { finding.id }
}

@MainActor
struct LearningLessonApprovalSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Bindable var store: AppStore
    let approval: PendingLessonApproval
    @State private var instruction: String

    init(store: AppStore, approval: PendingLessonApproval) {
        self.store = store
        self.approval = approval
        _instruction = State(initialValue: approval.finding.suggestion)
    }

    private var trimmedInstruction: String {
        instruction.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var isPending: Bool {
        store.learningLessonPendingID == "finding:\(approval.finding.id)"
    }

    private var audience: String {
        approval.finding.target == .mainInstructions ? "Main only" : "Main and the team"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 5) {
                Text("Approve shared lesson")
                    .font(.system(size: Theme.headline, weight: .semibold))
                    .foregroundStyle(Theme.text)
                Text(approval.finding.targetTitle)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.accentText)
            }

            Text("This instruction applies to \(audience). New turns receive it; active work keeps current guidance.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    SectionTitle(text: "Editable instruction", size: .panel)
                    Spacer()
                    Text("\(instruction.count)/1,600")
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(instruction.count > 1600 ? Theme.danger : Theme.textMuted)
                }
                TextEditor(text: $instruction)
                    .font(.system(size: Theme.secondary))
                    .frame(minHeight: 90, maxHeight: 150)
                    .scrollContentBackground(.hidden)
                    .padding(7)
                    .fieldBox()
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    SectionTitle(text: "Source evidence", size: .panel, count: approval.finding.evidence.count)
                    if let first = approval.finding.evidence.first {
                        LearningEvidenceView(evidence: first, showsSource: true) { traceID in
                            store.openToolTrace(traceID, spanID: first.spanId)
                        }
                    }
                    if approval.finding.evidence.count > 1 {
                        DisclosureGroup("Additional evidence") {
                            VStack(spacing: 8) {
                                ForEach(Array(approval.finding.evidence.dropFirst().enumerated()), id: \.offset) { _, evidence in
                                    LearningEvidenceView(evidence: evidence) { traceID in
                                        store.openToolTrace(traceID, spanID: evidence.spanId)
                                    }
                                }
                            }
                            .padding(.top, 8)
                        }
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.accentText)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: .infinity)

            if let error = store.learningLessonsError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack {
                Button("Cancel", role: .cancel) { dismiss() }
                    .buttonStyle(.secondary)
                Spacer()
                Button {
                    Task {
                        let approved = await store.approveLearningLesson(
                            reviewID: approval.reviewID,
                            findingID: approval.finding.id,
                            instruction: trimmedInstruction
                        )
                        if approved { dismiss() }
                    }
                } label: {
                    if isPending {
                        HStack(spacing: 7) {
                            ProgressView().controlSize(.small)
                            Text("Approving…")
                        }
                    } else {
                        Label("Approve lesson", systemImage: "checkmark.seal")
                    }
                }
                .buttonStyle(.primary)
                .disabled(
                    store.api == nil || isPending || store.learningLessonPendingID != nil
                        || trimmedInstruction.isEmpty || instruction.count > 1600
                )
                .accessibilityIdentifier("system-learning-approve-lesson-\(approval.finding.id)")
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Theme.canvas)
        .tint(Theme.accent)
    }
}
