import RushDinoCore
import SwiftUI

struct ProjectLearningHistory: View {
    let reviews: [LearningReview]
    @Binding var selectedReviewID: String?

    var body: some View {
        DisclosureGroup("Review history · \(reviews.count)") {
            VStack(spacing: 0) {
                ForEach(Array(reviews.enumerated()), id: \.element.id) { index, review in
                    if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                    Button {
                        selectedReviewID = review.id
                    } label: {
                        HStack(spacing: 10) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(review.formattedCreatedAt)
                                    .font(.system(size: Theme.secondary, weight: .medium))
                                    .foregroundStyle(Theme.text)
                                Text("\(review.analyzedEpisodes) analyzed · \(review.findings.count) findings")
                                    .font(.system(size: Theme.micro))
                                    .foregroundStyle(Theme.textMuted)
                            }
                            Spacer()
                            if selectedReviewID == review.id {
                                Image(systemName: "checkmark")
                                    .foregroundStyle(Theme.accentText)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .card(fill: Theme.surface)
            .padding(.top, 6)
        }
        .font(.system(size: Theme.secondary, weight: .medium))
        .foregroundStyle(Theme.textMuted)
    }
}
