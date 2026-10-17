import RushDinoCore
import SwiftUI

@MainActor
struct SystemLearningView: View {
    @Bindable var store: AppStore
    var preview: LearningPreview?

    @State private var selectedReviewID: String?
    @State private var pendingApproval: PendingLessonApproval?
    @State private var lessonToRevoke: LearningLesson?
    @State private var showsLessons: Bool

    init(store: AppStore, preview: LearningPreview? = nil) {
        self.store = store
        self.preview = preview
        _showsLessons = State(initialValue: preview?.showsLessons ?? false)
    }

    private var state: LearningReviewState {
        store.learningReviewState(for: .system)
    }

    private var selectedReview: LearningReview? {
        state.reviews.first { $0.id == selectedReviewID } ?? state.reviews.first
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                reviewSection
                sharedLessonsSection
            }
            .pagePadding()
            .frame(maxWidth: Theme.column, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Theme.canvas)
        .task {
            async let reviews: Void = store.loadSystemLearningReviews()
            async let lessons: Void = store.loadLearningLessons()
            _ = await (reviews, lessons)
        }
        .sheet(item: $pendingApproval) { approval in
            LearningLessonApprovalSheet(store: store, approval: approval)
                .hintHost()
                .frame(minWidth: 760, minHeight: 680)
        }
        .confirmationDialog(
            "Revoke this shared lesson?",
            isPresented: Binding(
                get: { lessonToRevoke != nil },
                set: { if !$0 { lessonToRevoke = nil } }
            ),
            titleVisibility: .visible,
            presenting: lessonToRevoke
        ) { lesson in
            Button("Revoke Lesson", role: .destructive) {
                lessonToRevoke = nil
                Task { await store.revokeLearningLesson(id: lesson.id) }
            }
        } message: { _ in
            Text("New turns stop receiving this lesson. Active work keeps the guidance it started with.")
        }
    }

    private var reviewSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                SectionTitle(text: "Findings", count: selectedReview.map { $0.findings.count })
                Spacer()
                LearningReviewMenu(
                    reviews: state.reviews,
                    selectedReviewID: $selectedReviewID,
                    refresh: {
                        Task {
                            async let reviews: Void = store.loadSystemLearningReviews(forceRefresh: true)
                            async let lessons: Void = store.loadLearningLessons(forceRefresh: true)
                            _ = await (reviews, lessons)
                        }
                    },
                    refreshDisabled: store.api == nil || state.isLoading || state.isAnalyzing || store.learningLessonsLoading
                )
                analyzeButton
            }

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
                LearningReportView(
                    review: selectedReview,
                    openTrace: { traceID in store.openToolTrace(traceID, spanID: nil) },
                    approveLesson: { finding in
                        pendingApproval = PendingLessonApproval(reviewID: selectedReview.id, finding: finding)
                    },
                    preview: preview
                )
            } else if state.isLoading {
                ProgressView().controlSize(.small).padding(.vertical, 8)
            } else if store.api == nil {
                Text("Findings appear when the server is connected.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
            } else if state.error == nil && state.hasLoaded {
                Text("Analyze recent work to see where Main and the team keep tripping up.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var analyzeButton: some View {
        Button {
            Task {
                await store.analyzeSystemLearning()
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
        .buttonStyle(.primary)
        .controlSize(.small)
        .help("Review recent Main, project and failed-tool work with the configured model. Evidence links each finding to its trace.")
        .accessibilityIdentifier("system-learning-analyze")
        .disabled(store.api == nil || state.isLoading || state.isAnalyzing)
    }

    private var sharedLessonsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                if store.activeLearningLessons.isEmpty {
                    Text(lessonsTitle)
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(Theme.textSubtle)
                } else {
                    LabDisclosure(title: lessonsTitle, isOpen: $showsLessons)
                }
                Image(systemName: "info.circle")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.icon)
                    .help(Self.lessonPolicy)
                    .accessibilityLabel(Self.lessonPolicy)
                if store.learningLessonsLoading {
                    ProgressView().controlSize(.mini)
                }
            }

            if let error = store.learningLessonsError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if showsLessons, !store.activeLearningLessons.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(store.activeLearningLessons.enumerated()), id: \.element.id) { index, lesson in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        SharedLessonRow(
                            lesson: lesson,
                            isPending: store.learningLessonPendingID == lesson.id,
                            revoke: { lessonToRevoke = lesson }
                        )
                    }
                }
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
            }
        }
    }

    private var lessonsTitle: String {
        let count = store.activeLearningLessons.count
        if count == 0 { return "No shared lessons yet" }
        return count == 1 ? "1 shared lesson" : "\(count) shared lessons"
    }

    private static let lessonPolicy = "Approve a finding marked with a seal to share it as a lesson. Main-instruction lessons reach Main only; skill, knowledge and tool-usage lessons reach Main and the team. New turns pick up changes; active work keeps its guidance. Up to 12 lessons and 6,000 characters are shared."
}

private struct SharedLessonRow: View {
    let lesson: LearningLesson
    let isPending: Bool
    let revoke: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(lesson.instruction)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Text("\(lesson.targetTitle), approved \(lesson.formattedCreatedAt)")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 8)
            if isPending {
                ProgressView().controlSize(.small)
            } else {
                Button("Revoke", action: revoke)
                    .buttonStyle(.labLinkDestructive)
                    .controlSize(.small)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}

private extension LearningLesson {
    var targetTitle: String {
        guard let targetName, !targetName.isEmpty else { return target.displayTitle }
        return "\(target.displayTitle): \(targetName)"
    }

    var formattedCreatedAt: String {
        ServerDate.parse(createdAt).map(ServerDate.dateTime) ?? createdAt
    }
}
