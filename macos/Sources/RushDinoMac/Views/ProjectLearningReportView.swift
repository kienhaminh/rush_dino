import RushDinoCore
import SwiftUI

struct ProjectLearningReportView: View {
    let review: LearningReview
    let openTrace: (String) -> Void
    private let approveLesson: ((LearningFinding) -> Void)?

    init(review: LearningReview, openTrace: @escaping (String) -> Void) {
        self.review = review
        self.openTrace = openTrace
        approveLesson = nil
    }

    init(
        review: LearningReview,
        openTrace: @escaping (String) -> Void,
        approveLesson: @escaping (LearningFinding) -> Void
    ) {
        self.review = review
        self.openTrace = openTrace
        self.approveLesson = approveLesson
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("Saved \(review.formattedCreatedAt)")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                Spacer()
                if let model = review.model, !model.isEmpty {
                    Meta(text: model)
                        .lineLimit(1)
                }
            }

            HStack(spacing: 0) {
                CoverageValue(title: "Analyzed", value: review.analyzedEpisodes)
                Rectangle().fill(Theme.border).frame(width: 1, height: 28)
                CoverageValue(title: "Skipped", value: review.skippedEpisodes)
                Rectangle().fill(Theme.border).frame(width: 1, height: 28)
                CoverageValue(title: "Rejected", value: review.rejectedFindings)
                if review.scope == .system {
                    Rectangle().fill(Theme.border).frame(width: 1, height: 28)
                    CoverageValue(title: "Projects represented", value: review.coveredProjectCount)
                    Rectangle().fill(Theme.border).frame(width: 1, height: 28)
                    CoverageValue(title: "Trace links", value: review.traceEvidenceCount)
                }
            }
            .card(fill: Theme.surface)

            if review.findings.isEmpty {
                Text(emptyFindingsMessage)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .card(fill: Theme.surface)
            } else {
                VStack(spacing: 8) {
                    ForEach(review.findings) { finding in
                        ProjectLearningFindingCard(
                            finding: finding,
                            openTrace: openTrace,
                            approveLesson: approveLesson
                        )
                    }
                }
            }
        }
    }

    private var emptyFindingsMessage: String {
        if review.analyzedEpisodes == 0 {
            return "No eligible completed chats or failed-tool episodes were available to analyze. \(review.skippedEpisodes) episode(s) were skipped."
        }
        if review.rejectedFindings > 0 {
            return "No findings passed evidence checks. \(review.rejectedFindings) candidate(s) were rejected."
        }
        return "No findings were surfaced in this review."
    }
}

private struct CoverageValue: View {
    let title: String
    let value: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value, format: .number)
                .font(.system(size: Theme.secondary, weight: .semibold, design: .monospaced))
                .foregroundStyle(Theme.text)
            Text(title)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .help(title == "Skipped" ? "Recent completed chats and failed-tool episodes excluded from this sample." : "")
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
        let formatter = ISO8601DateFormatter()
        let parsed = formatter.date(from: createdAt)
            ?? {
                formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
                return formatter.date(from: createdAt)
            }()
        return parsed?.formatted(date: .abbreviated, time: .shortened) ?? createdAt
    }
}
