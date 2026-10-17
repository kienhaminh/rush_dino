import RushDinoCore
import SwiftUI

@MainActor
struct ProjectLearningSection: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var selectedReviewID: String?

    private var state: ProjectLearningReviewState {
        store.learningReviewState(for: .project(projectID))
    }

    private var selectedReview: LearningReview? {
        state.reviews.first { $0.id == selectedReviewID } ?? state.reviews.first
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            if let error = state.error {
                Label(state.reviews.isEmpty ? error : "\(error) Showing the last saved review.",
                      systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let selectedReview {
                if selectedReview.id != state.reviews.first?.id {
                    LearningOlderReviewBar(review: selectedReview) { selectedReviewID = nil }
                }
                LearningReportView(review: selectedReview) { traceID in
                    store.openToolTrace(traceID, spanID: nil)
                }
            } else if state.isLoading {
                ProgressView().controlSize(.small).padding(.vertical, 8)
            } else if store.api == nil {
                Text("Findings appear when the server is connected.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
            } else if state.error == nil && state.hasLoaded {
                Text("Analyze recent work to see what keeps going wrong in this project.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .task(id: projectID) {
            selectedReviewID = nil
            await store.loadProjectLearningReviews(projectID)
        }
    }

    private var header: some View {
        PageSectionHeader("Learning") {
            LearningReviewMenu(
                reviews: state.reviews,
                selectedReviewID: $selectedReviewID,
                refresh: { Task { await store.loadProjectLearningReviews(projectID, forceRefresh: true) } },
                refreshDisabled: store.api == nil || state.isLoading || state.isAnalyzing
            )
            .controlSize(.small)

            Button {
                Task {
                    await store.analyzeProjectLearning(projectID)
                    selectedReviewID = nil
                }
            } label: {
                if state.isAnalyzing {
                    HStack(spacing: 7) {
                        ProgressView().controlSize(.small)
                        Text("Analyzing…")
                    }
                } else {
                    Label("Analyze", systemImage: "sparkles")
                }
            }
            .controlSize(.small)
            .help("Analyze recent work with the configured model. Findings are advisory and never change project instructions.")
            .accessibilityIdentifier("project-learning-analyze-\(projectID)")
            .disabled(store.api == nil || state.isLoading || state.isAnalyzing)
        }
    }
}
