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
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                if !state.reviews.isEmpty {
                    Text("Showing the last saved review.")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.textMuted)
                }
            }

            if let selectedReview {
                if selectedReview.id != state.reviews.first?.id {
                    HStack {
                        Text("Review from \(selectedReview.formattedCreatedAt)")
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.textMuted)
                        Spacer()
                        Button("Show latest") { selectedReviewID = nil }
                            .controlSize(.small)
                    }
                }
                ProjectLearningReportView(review: selectedReview) { traceID in
                    store.openToolTrace(traceID, spanID: nil)
                }
            } else if state.isLoading {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading saved reviews…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .padding(.vertical, 8)
            } else if store.api == nil {
                Text("Learning review history appears when the server is connected.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            } else if state.error == nil && state.hasLoaded {
                Text("No learning reviews yet. Analyze recent work to surface evidence-backed observations.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if state.reviews.count > 1 {
                ProjectLearningHistory(
                    reviews: Array(state.reviews.dropFirst()),
                    selectedReviewID: $selectedReviewID
                )
            }
        }
        .task(id: projectID) {
            selectedReviewID = nil
            await store.loadProjectLearningReviews(projectID)
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                SectionTitle(text: "Learning", count: state.reviews.isEmpty ? nil : state.reviews.count)
                Spacer()
                Button {
                    Task { await store.loadProjectLearningReviews(projectID, forceRefresh: true) }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.icon)
                .help("Refresh learning review history")
                .accessibilityLabel("Refresh learning review history")
                .disabled(store.api == nil || state.isLoading || state.isAnalyzing)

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
                        Label("Analyze recent work", systemImage: "sparkles")
                    }
                }
                .buttonStyle(.primary)
                .controlSize(.small)
                .help("Analyze recent work with the configured model. This does not change project instructions.")
                .accessibilityIdentifier("project-learning-analyze-\(projectID)")
                .disabled(store.api == nil || state.isLoading || state.isAnalyzing)
            }

            Text("Uses your configured model. Findings are advisory and will not change project instructions.")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
