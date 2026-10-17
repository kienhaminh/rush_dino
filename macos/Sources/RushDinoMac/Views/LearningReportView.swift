import RushDinoCore
import SwiftUI

/// What a review needs for a headless render: which layers start open.
struct LearningPreview {
    var showsCoverage = false
    var expandedFindingID: String?
    var showsEvidence = false
    var showsLessons = false
}

/// A saved review: one summary sentence, coverage on request, then its findings as rows.
struct LearningReportView: View {
    let review: LearningReview
    let openTrace: (String) -> Void
    var approveLesson: ((LearningFinding) -> Void)?
    var preview: LearningPreview?
    @State private var showsCoverage = false

    init(
        review: LearningReview,
        openTrace: @escaping (String) -> Void,
        approveLesson: ((LearningFinding) -> Void)? = nil,
        preview: LearningPreview? = nil
    ) {
        self.review = review
        self.openTrace = openTrace
        self.approveLesson = approveLesson
        self.preview = preview
        _showsCoverage = State(initialValue: preview?.showsCoverage ?? false)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(review.summarySentence)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                    LabDisclosure(title: "Coverage", isOpen: $showsCoverage)
                }
                if showsCoverage { coverage }
            }

            if review.findings.isEmpty {
                Text(emptyFindingsMessage)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(review.findings.enumerated()), id: \.element.id) { index, finding in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        LearningFindingRow(
                            finding: finding,
                            openTrace: openTrace,
                            approveLesson: approveLesson,
                            expanded: preview?.expandedFindingID == finding.id,
                            showsEvidence: preview?.expandedFindingID == finding.id && preview?.showsEvidence == true
                        )
                    }
                }
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
            }
        }
    }

    private var coverage: some View {
        Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 4) {
            coverageRow("Episodes analyzed", "\(review.analyzedEpisodes)")
            coverageRow("Episodes skipped", "\(review.skippedEpisodes)")
                .help("Recent completed chats and failed-tool episodes excluded from this sample.")
            coverageRow("Candidates rejected", "\(review.rejectedFindings)")
            if review.scope == .system {
                coverageRow("Projects represented", "\(review.coveredProjectCount)")
                coverageRow("Trace links", "\(review.traceEvidenceCount)")
            }
            if let model = review.model, !model.isEmpty {
                coverageRow("Model", model)
            }
            coverageRow("Saved", review.formattedCreatedAt)
        }
        .font(.system(size: 12))
        .padding(.leading, 12)
        .overlay(alignment: .leading) { Rectangle().fill(Theme.border).frame(width: 2) }
    }

    private func coverageRow(_ label: String, _ value: String) -> some View {
        GridRow {
            Text(label).foregroundStyle(Theme.textSubtle)
            Text(value).foregroundStyle(Theme.text).monospacedDigit().textSelection(.enabled)
        }
    }

    private var emptyFindingsMessage: String {
        if review.analyzedEpisodes == 0 {
            return "There was no finished work to analyze yet. Run some chats, then analyze again."
        }
        if review.rejectedFindings > 0 {
            return "No findings passed evidence checks. \(review.rejectedFindings) candidate(s) were rejected."
        }
        return "Nothing stood out in this review."
    }
}

extension LearningReview {
    var coveredProjectCount: Int {
        Set(findings.flatMap(\.evidence).compactMap(\.projectId)).count
    }

    var traceEvidenceCount: Int {
        findings.flatMap(\.evidence).filter { $0.traceId != nil }.count
    }

    var formattedCreatedAt: String {
        ServerDate.parse(createdAt).map(ServerDate.dateTime) ?? createdAt
    }

    var summarySentence: String {
        let findingsText = findings.count == 1 ? "1 finding" : "\(findings.count) findings"
        let episodes = analyzedEpisodes == 1 ? "1 episode" : "\(analyzedEpisodes) episodes"
        return "\(findingsText) from \(episodes), \(formattedCreatedAt)"
    }
}

/// Earlier reviews and refresh, kept out of the way in one menu.
struct LearningReviewMenu: View {
    let reviews: [LearningReview]
    @Binding var selectedReviewID: String?
    let refresh: () -> Void
    var refreshDisabled = false

    var body: some View {
        LabMoreMenu(hint: "Review options") {
            Button("Refresh", action: refresh)
                .disabled(refreshDisabled)
            if reviews.count > 1 {
                Section("Earlier reviews") {
                    ForEach(reviews.dropFirst()) { review in
                        Button {
                            selectedReviewID = review.id
                        } label: {
                            if selectedReviewID == review.id {
                                Label(review.historyTitle, systemImage: "checkmark")
                            } else {
                                Text(review.historyTitle)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Shown above an older review so the way back to the latest stays obvious.
struct LearningOlderReviewBar: View {
    let review: LearningReview
    let showLatest: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "clock.arrow.circlepath")
                .foregroundStyle(Theme.icon)
            Text("Viewing an earlier review")
                .foregroundStyle(Theme.textMuted)
            Spacer()
            Button("Show latest", action: showLatest)
                .buttonStyle(.labLink)
                .controlSize(.small)
        }
        .font(.system(size: 12))
        .padding(.leading, 10)
        .padding(.vertical, 2)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
    }
}

private extension LearningReview {
    var historyTitle: String {
        "\(formattedCreatedAt): \(findings.count) \(findings.count == 1 ? "finding" : "findings")"
    }
}
